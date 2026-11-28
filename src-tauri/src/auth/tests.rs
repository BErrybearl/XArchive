use super::*;
use crate::platform::client::{RateLimit, Response, Transport};
use reqwest::header::HeaderMap;
use std::{collections::VecDeque, time::Duration};

fn fixture() -> tempfile::TempDir {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join(".runtime/auth-tests");
    fs::create_dir_all(&root).unwrap();
    let directory = tempfile::tempdir_in(root).unwrap();
    storage::Store::open(directory.path()).unwrap();
    directory
}
fn sample() -> SavedLogin {
    SavedLogin {
        version: 1,
        credentials: Credentials {
            auth_token: "synthetic_auth_not_real".into(),
            ct0: "synthetic_csrf_not_real".into(),
        },
        account: Account {
            user_id: "20000000000000000001".into(),
            screen_name: "sample_user".into(),
            display_name: "合成账号".into(),
        },
        verified_at: 1234,
    }
}

struct FakeTransport {
    responses: VecDeque<Response>,
}
impl Transport for FakeTransport {
    fn get(
        &mut self,
        url: Url,
        headers: HeaderMap,
    ) -> std::result::Result<Response, platform::PlatformError> {
        assert_eq!(url.scheme(), "https");
        match url.host_str() {
            Some("abs.twimg.com") => {
                for name in ["cookie", "authorization", "x-csrf-token"] {
                    assert!(!headers.contains_key(name));
                }
            }
            Some("x.com") => {
                assert_eq!(
                    headers["cookie"],
                    "auth_token=synthetic_auth_not_real; ct0=synthetic_csrf_not_real"
                );
                if url.path().ends_with("/Viewer") {
                    assert_eq!(headers["x-csrf-token"], "synthetic_csrf_not_real");
                }
            }
            _ => panic!("unexpected synthetic request host"),
        }
        Ok(self
            .responses
            .pop_front()
            .expect("unexpected synthetic request"))
    }
}
fn response(status: u16, body: &str) -> Response {
    Response {
        status,
        body: body.as_bytes().to_vec(),
        rate: RateLimit::default(),
    }
}
fn verify_with(root: &Path, status: u16, credentials: Credentials) -> Result<SavedLogin> {
    verify_candidate(credentials, |credentials| {
        let login = PlatformLogin {
            auth_token: Zeroizing::new(credentials.auth_token.clone()),
            ct0: Zeroizing::new(credentials.ct0.clone()),
            account: sample().account,
            proxy: String::new(),
        };
        let transport = FakeTransport {
            responses: vec![
                response(200, include_str!("../platform/fixtures/public-page.html")),
                response(
                    200,
                    &format!(
                        "{} \"AAAAA{}\"",
                        include_str!("../platform/fixtures/public-script.js"),
                        "0".repeat(45)
                    ),
                ),
                response(
                    status,
                    if status == 200 {
                        include_str!("../platform/fixtures/viewer.json")
                    } else {
                        "synthetic_auth_not_real synthetic_csrf_not_real private upstream body"
                    },
                ),
            ]
            .into(),
        };
        platform::verify_login_with(
            root,
            &mut platform::Session::default(),
            &login,
            transport,
            Duration::ZERO,
        )
        .map_err(platform_error)
    })
}

#[test]
fn automatic_login_requests_explain_manual_login_without_changing_state() {
    let directory = fixture();
    let root = directory.path();
    let mut manager = LoginManager::default();
    let mut session = platform::Session::default();
    let proxy = "http://proxy.example:8080";
    save_proxy(root, proxy).unwrap();

    for result in [
        manager.begin(root, "invalid proxy"),
        manager.confirm(root, &mut session),
    ] {
        let error = result.err().unwrap();
        assert!(matches!(error, AuthError::BrowserStart));
        let message = error.to_string();
        for text in ["已移除自动浏览器登录", "auth_token", "ct0"] {
            assert!(message.contains(text));
        }
    }

    let old_temporary_profile = root.join("temporary/xarchive-login-synthetic");
    fs::create_dir_all(&old_temporary_profile).unwrap();
    manager.retry_cleanup(root);
    let status = manager.cancel(root).unwrap();
    assert_eq!(status.proxy, proxy);
    assert!(!status.pending && !status.saved && !manager.is_pending());
    assert!(status.cleanup_warning.is_none());
    assert!(old_temporary_profile.is_dir());
    assert!(!root.join(LOGIN_PROFILE).exists());
    assert!(!root.join("private").join(AUTH_FILE).exists());
}

#[test]
fn login_window_configuration_is_main_only() {
    use serde_json::{Value, json};

    let capabilities: Value =
        serde_json::from_str(include_str!("../../capabilities/default.json")).unwrap();
    assert_eq!(capabilities["windows"], json!(["main"]));
    assert!(capabilities.get("remote").is_none());
    assert_eq!(
        capabilities["permissions"],
        json!(["core:event:allow-listen", "core:event:allow-unlisten"])
    );
    let config: Value = serde_json::from_str(include_str!("../../tauri.conf.json")).unwrap();
    assert_eq!(config["app"]["windows"].as_array().unwrap().len(), 1);
    assert_eq!(config["app"]["windows"][0]["label"], "main");
}

#[test]
fn manual_credentials_validate_before_verification_and_do_not_echo() {
    let directory = fixture();
    let mut manager = LoginManager::default();
    for raw in [
        "",
        "bad;header",
        "token\n",
        " token",
        "with space",
        "凭据",
        &"a".repeat(4097),
    ] {
        for (token, csrf) in [(raw, "valid"), ("valid", raw)] {
            let error = manager
                .manual_with(
                    directory.path(),
                    "",
                    Zeroizing::new(token.into()),
                    Zeroizing::new(csrf.into()),
                    |_| panic!("invalid input must not reach verification"),
                )
                .err()
                .unwrap();
            assert!(matches!(error, AuthError::CredentialsFormat));
            assert!(!format!("{error:?} {error}").contains("bad;header"));
        }
    }
    assert!(
        manual_credentials(
            Zeroizing::new("ABCdef_012-%".into()),
            Zeroizing::new("csrf_123".into())
        )
        .is_ok()
    );
    let status = serde_json::to_string(&manager.status(directory.path()).unwrap()).unwrap();
    assert!(!status.contains("auth_token") && !status.contains("ct0"));
    assert!(!directory.path().join("private").join(AUTH_FILE).exists());
}

#[test]
fn manual_verification_failures_preserve_old_state_and_protect_diagnostics() {
    let directory = fixture();
    let root = directory.path();
    let file = root.join("private").join(AUTH_FILE);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    let original = b"synthetic previous encrypted state";
    fs::write(&file, original).unwrap();
    let proxy = "http://proxy.example:8080";
    save_proxy(root, proxy).unwrap();
    let mut manager = LoginManager::default();

    for (code, expected) in [
        (401, "Authentication"),
        (403, "Authentication"),
        (404, "Interface"),
        (429, "RateLimit"),
        (503, "Network"),
    ] {
        let error = manager
            .manual_with(
                root,
                "socks5://proxy.example:1080",
                Zeroizing::new("synthetic_auth_not_real".into()),
                Zeroizing::new("synthetic_csrf_not_real".into()),
                |credentials| verify_with(root, code, credentials),
            )
            .err()
            .unwrap();
        let category = match &error {
            AuthError::Network(_) => "Network".to_owned(),
            _ => format!("{error:?}"),
        };
        assert_eq!(category, expected);
        assert_eq!(fs::read(&file).unwrap(), original);
        assert_eq!(platform_proxy(root).unwrap(), proxy);
        for secret in [
            "synthetic_auth_not_real",
            "synthetic_csrf_not_real",
            "AAAAA",
            "private upstream body",
        ] {
            assert!(!format!("{error:?} {error}").contains(secret));
        }
    }
}

#[test]
fn manual_login_verifies_synthetic_account_before_saving() {
    let directory = fixture();
    let saved = verify_with(directory.path(), 200, sample().credentials).unwrap();
    assert_eq!(saved.account.user_id, "90000");
    assert_eq!(saved.account.screen_name, "probe_sample");
    assert!(!directory.path().join("private").join(AUTH_FILE).exists());
}

#[test]
#[cfg(windows)]
fn manual_login_saves_verified_account_and_protected_credentials() {
    let directory = fixture();
    let root = directory.path();
    let mut manager = LoginManager::default();
    let proxy = "http://proxy.example:8080";
    let status = manager
        .manual_with(
            root,
            proxy,
            Zeroizing::new("synthetic_auth_not_real".into()),
            Zeroizing::new("synthetic_csrf_not_real".into()),
            |credentials| verify_with(root, 200, credentials),
        )
        .unwrap();
    assert!(status.saved && !status.pending);
    assert_eq!(status.account.as_ref().unwrap().screen_name, "probe_sample");
    assert!(status.verified_at.is_some());
    assert_eq!(status.proxy, proxy);

    let login = platform_login(root).unwrap();
    assert_eq!(status.account, Some(login.account));
    assert_eq!(login.proxy, proxy);
    assert_eq!(login.auth_token.as_str(), "synthetic_auth_not_real");
    assert_eq!(login.ct0.as_str(), "synthetic_csrf_not_real");
    let status = serde_json::to_string(&status).unwrap();
    for field in [
        "synthetic_auth_not_real",
        "synthetic_csrf_not_real",
        "auth_token",
        "ct0",
    ] {
        assert!(!status.contains(field));
    }
}

#[test]
#[cfg(windows)]
fn encrypted_roundtrip_and_corrupt_state() {
    let directory = fixture();
    let value = sample();
    save(directory.path(), &value).unwrap();
    let file = directory.path().join("private").join(AUTH_FILE);
    let mut bytes = fs::read(&file).unwrap();
    for secret in [&value.credentials.auth_token, &value.credentials.ct0] {
        assert!(
            !bytes
                .windows(secret.len())
                .any(|part| part == secret.as_bytes())
        );
    }
    let loaded = load(directory.path()).unwrap().unwrap();
    assert_eq!(loaded.account, value.account);
    assert_eq!(loaded.credentials.ct0, value.credentials.ct0);
    let status =
        serde_json::to_string(&LoginManager::default().status(directory.path()).unwrap()).unwrap();
    assert!(
        !status.contains(&value.credentials.auth_token) && !status.contains(&value.credentials.ct0)
    );
    let last = bytes.len() - 1;
    bytes[last] ^= 0xff;
    fs::write(&file, bytes).unwrap();
    assert!(matches!(load(directory.path()), Err(AuthError::Protection)));
    let mut newer = sample();
    newer.version = 999;
    save(directory.path(), &newer).unwrap();
    assert!(matches!(
        load(directory.path()),
        Err(AuthError::InvalidState)
    ));
}

#[test]
fn proxy_save_roundtrips_and_rejects_invalid_addresses() {
    let directory = fixture();
    let root = directory.path();
    let mut manager = LoginManager::default();
    assert!(platform_proxy(root).unwrap().is_empty());

    let proxy = "socks5://proxy.example:1080";
    save_proxy(root, &format!(" {proxy}/ ")).unwrap();
    assert_eq!(platform_proxy(root).unwrap(), proxy);
    assert_eq!(manager.status(root).unwrap().proxy, proxy);
    for invalid in [
        "http://user:pass@proxy.example:8080",
        "http://proxy.example:0",
        "http://proxy.example:8080/path",
        "http://proxy.example:8080?mode=test",
        "http://proxy.example:8080#fragment",
        "socks5://proxy.example",
    ] {
        assert!(matches!(save_proxy(root, invalid), Err(AuthError::Proxy)));
        assert_eq!(platform_proxy(root).unwrap(), proxy);
    }

    save_proxy(root, "").unwrap();
    assert!(platform_proxy(root).unwrap().is_empty());
}

#[test]
fn login_network_diagnostics_preserve_cause_and_safe_proxy_source() {
    let mut error = platform::PlatformError::new(platform::Category::ProxyNetwork);
    error.message = "TLS 连接失败，请检查证书和代理的 HTTPS 连接";
    error.network_route = Some("本次使用：系统代理（proxy.example:8080）".into());
    let error = platform_error(error);
    assert!(matches!(&error, AuthError::Network(_)));
    let message = error.to_string();
    assert!(message.contains("TLS 连接失败"));
    assert!(message.contains("系统代理（proxy.example:8080）"));
    assert!(message.contains("此次状态尚未保存"));
}

#[test]
fn clear_profile_removes_only_the_old_profile_and_is_idempotent() {
    let directory = fixture();
    let root = directory.path();
    let mut manager = LoginManager::default();
    let profile = root.join(LOGIN_PROFILE);
    fs::create_dir_all(profile.join("nested")).unwrap();
    fs::write(profile.join("nested/cache-sample"), b"synthetic cache").unwrap();
    let untouched = [
        root.join("private").join(AUTH_FILE),
        root.join("private/other-state"),
        root.join("private/login-browser-other/keep"),
        root.join("temporary/other-job/keep"),
        root.join("media/keep"),
        root.join("settings.json"),
    ];
    for path in &untouched {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, b"synthetic retained bytes").unwrap();
    }

    manager.clear_profile(root).unwrap();
    assert!(!profile.exists());
    for path in &untouched {
        assert_eq!(fs::read(path).unwrap(), b"synthetic retained bytes");
    }
    manager.clear_browser_profile(root).unwrap();
}

#[test]
#[cfg(windows)]
fn clear_profile_rejects_junctions_at_the_profile_and_inside_it() {
    let directory = fixture();
    let root = directory.path();
    let target = root.join("untouched");
    fs::create_dir_all(&target).unwrap();
    fs::write(target.join("keep"), b"synthetic retained bytes").unwrap();
    let profile = root.join(LOGIN_PROFILE);
    fs::create_dir_all(profile.parent().unwrap()).unwrap();
    let mut manager = LoginManager::default();

    for link in [&profile, &profile.join("nested")] {
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        crate::test_support::junction(link, &target).unwrap();
        let result = manager.clear_profile(root);
        fs::remove_dir(link).unwrap();
        assert!(matches!(result, Err(AuthError::Data)));
        assert_eq!(
            fs::read(target.join("keep")).unwrap(),
            b"synthetic retained bytes"
        );
    }
}
