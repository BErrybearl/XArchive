use super::*;
use reqwest::{
    Method as HttpMethod, StatusCode,
    blocking::{Client, RequestBuilder, Response},
};
use serde_json::{Value, json};
use std::{fs, time::Instant};

struct Fixture {
    root: PathBuf,
    state: Arc<AppState>,
    server: Option<thread::JoinHandle<Result<(), String>>>,
    client: Client,
    url: String,
    dir: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let base = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join(".runtime/web-server-tests");
        fs::create_dir_all(&base).unwrap();
        let dir = tempfile::tempdir_in(base).unwrap();
        let root = dir.path().join("测试 数据");
        let directory = storage::DirectoryLock::acquire(&root).unwrap();
        let server = bind(Some(0)).unwrap();
        let port = server.server_addr().to_ip().unwrap().port();
        let state = Arc::new(AppState::new(root, directory, port, true).unwrap());
        let root = state.root().unwrap();
        let (ready, started) = std::sync::mpsc::sync_channel(1);
        let server = {
            let state = Arc::clone(&state);
            thread::spawn(move || {
                serve_bound(server, state, || {
                    ready.send(()).unwrap();
                    Ok(())
                })
            })
        };
        started.recv().unwrap();
        let client = instance::local_client(Duration::from_secs(5)).unwrap();
        Self {
            dir,
            root,
            state,
            server: Some(server),
            client,
            url: format!("http://127.0.0.1:{port}"),
        }
    }

    fn call(&self, method: HttpMethod, path: &str) -> RequestBuilder {
        self.client.request(method, format!("{}{path}", self.url))
    }

    fn auth(&self, method: HttpMethod, path: &str) -> RequestBuilder {
        self.call(method, path)
            .header("X-XArchive-Token", &self.state.token)
    }

    fn get(&self, path: &str) -> Value {
        read_json(self.auth(HttpMethod::GET, path).send().unwrap())
    }

    fn send(&self, method: HttpMethod, path: &str, value: &Value) -> Value {
        read_json(send_json(self.auth(method, path), value))
    }

    fn post(&self, path: &str, value: &Value) -> Value {
        self.send(HttpMethod::POST, path, value)
    }

    fn wait_for(&self, path: &str, ready: impl Fn(&Value) -> bool) -> Value {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let value = self.get(path);
            if ready(&value) {
                return value;
            }
            assert!(Instant::now() < deadline, "接口 {path} 未完成");
            thread::sleep(TICK);
        }
    }

    fn finish(&mut self) {
        if let Some(server) = self.server.take() {
            server.join().unwrap().unwrap();
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.state.shutdown();
        if let Some(server) = self.server.take() {
            let _ = server.join();
        }
    }
}

fn send_json(request: RequestBuilder, value: &Value) -> Response {
    request
        .header("Content-Type", "application/json")
        .body(value.to_string())
        .send()
        .unwrap()
}

fn read_json(response: Response) -> Value {
    let status = response.status();
    let value: Value = serde_json::from_reader(response).unwrap();
    assert_eq!(status, StatusCode::OK, "{value}");
    value
}

fn seed_media(root: &Path) -> (i64, i64) {
    let mut store = storage::Store::open(root).unwrap();
    let mut save = |tweet_id, date, key, payload: &[u8]| {
        let user = || storage::User {
            id: "19",
            screen_name: "sample",
            display_name: None,
        };
        store
            .save_media(
                &storage::MediaSource {
                    sequence: None,
                    target: user(),
                    author: user(),
                    tweet_id,
                    text: Some("样本记录"),
                    published_at: Some(date),
                    media_key: key,
                    original_filename: "clip.mp4",
                    original_url: "https://video.twimg.com/fixture/clip.mp4",
                    media_type: "video",
                    mime_type: "video/mp4",
                },
                payload,
            )
            .unwrap()
            .entity_id
    };
    let first = save("100", "2026-01-01", "one", b"0123456789");
    let second = save("101", "2026-01-02", "two", b"abcdefgh");
    store
        .connection()
        .execute_batch(
            "INSERT INTO archive_retries VALUES
          ('19','100','one','video','{}',1,'合成待重试','pending'),
          ('19','101','two','video','{}',3,'合成失败','failed');",
        )
        .unwrap();
    (first, second)
}

#[test]
fn handshake_guards_local_origin_and_preferences_are_persisted() {
    let mut f = Fixture::new();
    let denied = f.call(HttpMethod::GET, "/api/program").send().unwrap();
    assert_eq!(denied.status(), StatusCode::FORBIDDEN);
    assert!(serde_json::from_reader::<_, Value>(denied).unwrap()["error"].is_string());
    let blocked_host = f
        .auth(HttpMethod::GET, "/api/program")
        .header("Host", "remote.example")
        .send()
        .unwrap();
    assert_eq!(blocked_host.status(), StatusCode::FORBIDDEN);
    let denied_token = f.call(HttpMethod::GET, "/?token=invalid").send().unwrap();
    assert_eq!(denied_token.status(), StatusCode::FORBIDDEN);

    let handshake = f
        .call(HttpMethod::GET, &format!("/?token={}", f.state.token))
        .send()
        .unwrap();
    assert_eq!(handshake.status(), StatusCode::FOUND);
    assert_eq!(handshake.headers()["location"], "/");
    let cookie = handshake.headers()["set-cookie"].to_str().unwrap();
    assert!(cookie.contains("; HttpOnly; SameSite=Strict; Path=/"));
    let cookie = cookie.split(';').next().unwrap();
    let home = f
        .call(HttpMethod::GET, "/")
        .header("Cookie", cookie)
        .send()
        .unwrap();
    assert_eq!(home.status(), StatusCode::OK);
    assert_eq!(home.headers()["content-type"], "text/html; charset=utf-8");
    let get = |path| {
        read_json(
            f.call(HttpMethod::GET, path)
                .header("Cookie", cookie)
                .send()
                .unwrap(),
        )
    };

    let ping = read_json(f.call(HttpMethod::GET, "/api/ping").send().unwrap());
    assert_eq!(ping, json!({"ok": true, "data_dir": f.root}));
    assert_eq!(get("/api/program")["port"], f.state.port);
    assert_eq!(get("/api/program")["data_initialized"], false);
    assert_eq!(get("/api/storage")["initialized"], false);
    assert_eq!(
        get("/api/preferences"),
        json!({
            "theme": "system", "page_size": 50, "gallery_page_size": 48, "selected_account": "",
        })
    );
    let licenses = get("/api/licenses?section=0");
    assert_eq!(licenses["section"], 0);
    assert!(
        licenses["titles"]
            .as_array()
            .is_some_and(|titles| !titles.is_empty())
    );
    assert!(
        licenses["text"]
            .as_str()
            .is_some_and(|text| !text.is_empty())
    );

    let conflict = send_json(
        f.call(HttpMethod::POST, "/api/storage/init")
            .header("Cookie", cookie)
            .header("Origin", "http://localhost:1")
            .header("Sec-Fetch-Site", "same-site"),
        &json!({}),
    );
    assert_eq!(conflict.status(), StatusCode::FORBIDDEN);
    assert_eq!(f.post("/api/storage/init", &json!({}))["initialized"], true);

    for (key, value) in [
        ("theme", json!("dark")),
        ("page_size", json!(25)),
        ("gallery_page_size", json!("24")),
        ("selected_account", json!("sample")),
    ] {
        let response = send_json(
            f.call(HttpMethod::PUT, "/api/preferences")
                .header("Cookie", cookie)
                .header("Origin", &f.url)
                .header("Sec-Fetch-Site", "same-origin"),
            &json!({ "key": key, "value": value }),
        );
        assert_eq!(read_json(response), json!({ "ok": true }));
    }
    assert_eq!(
        get("/api/preferences"),
        json!({
            "theme": "dark", "page_size": 25, "gallery_page_size": 24, "selected_account": "sample",
        })
    );
    let invalid = send_json(
        f.auth(HttpMethod::PUT, "/api/preferences"),
        &json!({"key": "page_size", "value": -1}),
    );
    assert_eq!(invalid.status(), StatusCode::BAD_REQUEST);
    assert_eq!(f.post("/api/shutdown", &json!({})), json!({"ok": true}));
    f.finish();

    let store = storage::Store::open_readonly(&f.root).unwrap();
    assert_eq!(store.get_ui_preferences().unwrap()["theme"], "dark");
    assert_eq!(store.get_ui_preferences().unwrap()["page_size"], "25");
}

#[test]
fn account_failure_media_and_history_queries_are_paginated_and_files_stream() {
    let f = Fixture::new();
    let (first, second) = seed_media(&f.root);
    let store = storage::Store::open(&f.root).unwrap();
    for mode in ["incremental", "full"] {
        let mut run = jobs::new_history("archive", mode, 10);
        run.target_user_id = Some("19".into());
        run.screen_name = "sample".into();
        run.outcome = "completed".into();
        store.record_run_history(&run).unwrap();
    }
    drop(store);

    assert_eq!(f.get("/api/accounts")[0]["screen_name"], "sample");
    let invalid_account = f
        .auth(HttpMethod::GET, "/api/accounts/sample&other/settings")
        .send()
        .unwrap();
    assert_eq!(invalid_account.status(), StatusCode::BAD_REQUEST);
    let failures = f.get("/api/accounts/%40sample/failures?status=all&page=2&page_size=1");
    assert_eq!(failures["total"], 2);
    assert_eq!(failures["page"], 2);
    assert_eq!(failures["items"][0]["terminal"], true);
    assert_eq!(
        f.get("/api/accounts/sample/failures?status=pending")["total"],
        1
    );

    let media = f.get("/api/media?account=sample&media_type=video&q=clip&date_start=2026-01-01&date_end=2026-01-02&sort=oldest&page=2&page_size=1");
    assert_eq!(media["total"], 2);
    assert_eq!(media["items"][0]["entity_id"], second);
    assert_eq!(
        f.get("/api/media?account=sample&date_start=2026-01-02")["total"],
        1
    );

    let history = f.get("/api/history?account=sample&kind=archive&page=2&page_size=1");
    assert_eq!(history["total"], 2);
    assert_eq!(history["page_size"], 1);
    assert_eq!(history["items"][0]["mode"], "incremental");

    let path = format!("/media-file/{first}");
    assert_eq!(
        f.call(HttpMethod::GET, &path).send().unwrap().status(),
        StatusCode::FORBIDDEN
    );
    let full = f.auth(HttpMethod::GET, &path).send().unwrap();
    assert_eq!(full.status(), StatusCode::OK);
    assert_eq!(full.headers()["content-type"], "video/mp4");
    assert_eq!(full.headers()["accept-ranges"], "bytes");
    assert_eq!(&full.bytes().unwrap()[..], b"0123456789");
    let part = f
        .auth(HttpMethod::GET, &path)
        .header("Range", "bytes=0-3")
        .send()
        .unwrap();
    assert_eq!(part.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(part.headers()["content-type"], "video/mp4");
    assert_eq!(part.headers()["accept-ranges"], "bytes");
    assert_eq!(part.headers()["content-range"], "bytes 0-3/10");
    assert_eq!(part.headers()["content-length"], "4");
    assert_eq!(&part.bytes().unwrap()[..], b"0123");

    let suffix = f
        .auth(HttpMethod::GET, &path)
        .header("Range", "bytes=-3")
        .send()
        .unwrap();
    assert_eq!(suffix.headers()["content-range"], "bytes 7-9/10");
    assert_eq!(&suffix.bytes().unwrap()[..], b"789");
    let head = f
        .auth(HttpMethod::HEAD, &path)
        .header("Range", "bytes=6-")
        .send()
        .unwrap();
    assert_eq!(head.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(head.headers()["content-length"], "4");
    assert!(head.bytes().unwrap().is_empty());
    let bad = f
        .auth(HttpMethod::GET, &path)
        .header("Range", "bytes=10-11")
        .send()
        .unwrap();
    assert_eq!(bad.status(), StatusCode::RANGE_NOT_SATISFIABLE);
    assert_eq!(bad.headers()["content-range"], "bytes */10");
    let (file, _, _) = storage::Store::open(&f.root)
        .unwrap()
        .media_file_for_entity(first)
        .unwrap()
        .unwrap();
    fs::write(file, b"abc").unwrap();
    let changed = f.auth(HttpMethod::GET, &path).send().unwrap();
    assert_eq!(changed.status(), StatusCode::OK);
    assert_eq!(changed.headers()["content-length"], "3");
    assert_eq!(&changed.bytes().unwrap()[..], b"abc");
    let changed_part = f
        .auth(HttpMethod::GET, &path)
        .header("Range", "bytes=0-9")
        .send()
        .unwrap();
    assert_eq!(changed_part.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(changed_part.headers()["content-range"], "bytes 0-2/3");
    assert_eq!(changed_part.headers()["content-length"], "3");
    assert_eq!(&changed_part.bytes().unwrap()[..], b"abc");
    assert_eq!(
        f.auth(HttpMethod::GET, "/media-file/99999")
            .send()
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
}

#[test]
fn queue_waits_for_idle_and_records_background_runs_without_network() {
    let f = Fixture::new();
    seed_media(&f.root);
    f.post("/api/queue/pause", &json!({}));
    let added = f.post(
        "/api/queue/enqueue",
        &json!({"accounts": ["@sample", "SAMPLE", "second"], "mode": "incremental"}),
    );
    assert_eq!(added.as_array().unwrap().len(), 2);
    assert_eq!(f.get("/api/queue")["paused"], true);
    assert_eq!(f.get("/api/queue")["items"][0]["status"], "queued");
    let id = added[1]["id"].as_u64().unwrap();
    assert_eq!(
        f.send(
            HttpMethod::DELETE,
            &format!("/api/queue/items/{id}"),
            &json!({})
        ),
        json!({"ok": true})
    );
    assert_eq!(f.get("/api/queue")["items"][1]["status"], "cancelled");
    f.post("/api/queue/clear", &json!({}));
    assert_eq!(f.get("/api/queue")["items"], json!([]));

    f.post("/api/accounts", &json!({"account": "profile_only"}));
    let added = f.post("/api/queue/enqueue-all-incremental", &json!({}));
    assert_eq!(added.as_array().unwrap().len(), 1);
    assert_eq!(added[0]["screen_name"], "sample");
    let guard = f.state.acquire_storage().unwrap();
    f.post("/api/queue/resume", &json!({}));
    thread::sleep(TICK * 2);
    assert_eq!(f.get("/api/queue")["items"][0]["status"], "queued");
    drop(guard);
    // 合成目录没有凭据，任务应在发起平台网络请求前停止。
    let final_queue = f.wait_for("/api/queue", |value| {
        value["items"][0]["status"] == "failed"
    });
    assert_eq!(final_queue["running"], false);
    let history = f.get("/api/history?account=sample&kind=archive");
    assert_eq!(history["total"], 1);
    assert_eq!(history["items"][0]["mode"], "incremental");
    assert_eq!(history["items"][0]["outcome"], "authentication");
}

#[test]
fn directory_switch_moves_instance_marker_and_reuses_existing_service() {
    let mut f = Fixture::new();
    let old = f.root.clone();
    let new = f.dir.path().join("另一个 数据目录");
    fs::create_dir(&new).unwrap();
    let occupied = storage::DirectoryLock::acquire(&new).unwrap();
    let response = send_json(
        f.auth(HttpMethod::POST, "/api/storage/choose"),
        &json!({"path": new}),
    );
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert!(Instance::probe(&old).is_some());
    drop(occupied);

    let changed = f.post("/api/storage/choose", &json!({"path": new}));
    let new_root = canonical_root(&new).unwrap();
    assert_eq!(changed["path"], json!(new_root));
    assert!(!old.join("web-instance.json").exists());
    assert!(storage::DirectoryLock::acquire(&old).is_ok());
    assert!(storage::DirectoryLock::acquire(&new).is_err());
    let second = serve(Options {
        port: Some(0),
        no_open: true,
        data: Some(new.clone()),
    });
    assert!(second.is_ok());
    assert_eq!(Instance::probe(&new).unwrap().port, f.state.port);
    f.post("/api/shutdown", &json!({}));
    f.finish();
    assert!(!new.join("web-instance.json").exists());
}

#[test]
fn manual_archive_export_layout_and_legacy_import_record_history() {
    let f = Fixture::new();
    seed_media(&f.root);
    assert_eq!(
        f.post(
            "/api/archive/start",
            &json!({"target": "@sample", "mode": "full"})
        )["running"],
        true
    );
    let archive = f.wait_for("/api/archive/status", |p| p["running"] == false);
    assert_eq!(archive["outcome"], "authentication");
    assert_eq!(f.get("/api/history?kind=archive")["total"], 1);

    let output = f.dir.path().join("导出");
    fs::create_dir(&output).unwrap();
    assert_eq!(
        f.post("/api/export/choose-directory", &json!({"path": output})),
        json!({"directory": canonical_root(&output).unwrap()})
    );
    assert_eq!(
        f.post(
            "/api/export/start",
            &json!({"mode": "full", "account": "19"})
        )["running"],
        true
    );
    let export = f.wait_for("/api/export/status", |p| p["running"] == false);
    assert_eq!(export["outcome"], "completed");
    assert_eq!(
        f.get("/api/history?account=sample&kind=export")["items"][0]["added"],
        2
    );

    assert_eq!(
        f.post(
            "/api/layout/organize",
            &json!({"layout": "A", "directory": f.root})
        )["running"],
        true
    );
    let layout = f.wait_for("/api/layout/status", |p| p["running"] == false);
    assert_eq!(layout["error"], Value::Null);
    assert_eq!(
        f.get("/api/history?kind=layout")["items"][0]["outcome"],
        "completed"
    );

    let source = f.dir.path().join("invalid.db");
    fs::write(&source, b"synthetic invalid source").unwrap();
    let selection = f.post("/api/legacy/choose", &json!({"path": source}));
    assert_eq!(
        f.post("/api/legacy/import", &selection)["progress"]["running"],
        true
    );
    let report = f.wait_for("/api/legacy/status", |p| p["progress"]["running"] == false);
    assert!(report["report"]["error"].is_string());
    assert_eq!(
        f.get("/api/history?kind=import")["items"][0]["outcome"],
        "incomplete"
    );
}
