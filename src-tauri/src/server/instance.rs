use super::security;
use crate::storage::{self, StorageError};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

pub(super) struct ConsoleInterrupt {
    #[cfg(windows)]
    installed: bool,
}

#[cfg(windows)]
static INTERRUPTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(windows)]
unsafe extern "system" fn console_event(event: u32) -> i32 {
    use windows_sys::Win32::System::Console::{CTRL_BREAK_EVENT, CTRL_C_EVENT};
    if matches!(event, CTRL_C_EVENT | CTRL_BREAK_EVENT) {
        INTERRUPTED.store(true, std::sync::atomic::Ordering::Release);
        return 1;
    }
    0
}

impl ConsoleInterrupt {
    pub(super) fn install() -> Self {
        #[cfg(windows)]
        {
            use windows_sys::Win32::System::Console::SetConsoleCtrlHandler;
            INTERRUPTED.store(false, std::sync::atomic::Ordering::Relaxed);
            Self {
                installed: unsafe { SetConsoleCtrlHandler(Some(console_event), 1) } != 0,
            }
        }
        #[cfg(not(windows))]
        Self {}
    }

    pub(super) fn requested() -> bool {
        #[cfg(windows)]
        return INTERRUPTED.load(std::sync::atomic::Ordering::Acquire);
        #[cfg(not(windows))]
        false
    }
}

#[cfg(windows)]
impl Drop for ConsoleInterrupt {
    fn drop(&mut self) {
        if self.installed {
            use windows_sys::Win32::System::Console::SetConsoleCtrlHandler;
            unsafe { SetConsoleCtrlHandler(Some(console_event), 0) };
        }
    }
}

#[derive(Deserialize, Serialize)]
pub(super) struct Instance {
    pid: u32,
    pub(super) port: u16,
    token: String,
    pub(super) url: String,
}

#[derive(Deserialize, Serialize)]
pub(super) struct Ping {
    pub(super) ok: bool,
    pub(super) data_dir: String,
}

impl Instance {
    pub(super) fn new(port: u16, token: &str) -> Self {
        Self {
            pid: std::process::id(),
            port,
            token: token.into(),
            url: browser_url(port, token),
        }
    }

    pub(super) fn probe(root: &Path) -> Option<Self> {
        let path = marker_path(root);
        storage::check_path(&path).ok()?;
        let marker: Self = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
        if marker.port == 0
            || marker.token.len() != 64
            || !marker.token.bytes().all(|b| b.is_ascii_hexdigit())
            || marker.url != browser_url(marker.port, &marker.token)
        {
            return None;
        }
        let client = local_client(Duration::from_millis(300)).ok()?;
        let response = client
            .get(format!("http://127.0.0.1:{}/api/ping", marker.port))
            .send()
            .ok()?;
        if response.status() != reqwest::StatusCode::OK
            || !response
                .headers()
                .get("X-XArchive-Instance")
                .and_then(|h| h.to_str().ok())
                .is_some_and(|proof| security::matches_token(proof, &proof_for(&marker.token)))
        {
            return None;
        }
        let ping: Ping = serde_json::from_reader(std::io::Read::take(response, 8192)).ok()?;
        (ping.ok && Path::new(&ping.data_dir).canonicalize().ok()? == root.canonicalize().ok()?)
            .then_some(marker)
    }
}

pub(super) fn local_client(timeout: Duration) -> Result<reqwest::blocking::Client, reqwest::Error> {
    // Reqwest 初始化 HTTP 客户端时也会检查 rustls 提供者。
    let _ = rustls::crypto::ring::default_provider().install_default();
    reqwest::blocking::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(timeout)
        .build()
}

pub(super) fn proof_for(token: &str) -> String {
    use sha2::{Digest, Sha256};
    storage::hex_digest(&Sha256::digest(token))
}

fn browser_url(port: u16, token: &str) -> String {
    format!("http://127.0.0.1:{port}/?token={token}")
}

fn marker_path(root: &Path) -> PathBuf {
    root.join("web-instance.json")
}

pub(super) struct Marker(PathBuf);

impl Marker {
    pub(super) fn write(root: &Path, instance: &Instance) -> storage::Result<Self> {
        let path = marker_path(root);
        storage::check_path(&path)?;
        let mut temp = tempfile::NamedTempFile::new_in(root)?;
        serde_json::to_writer(&mut temp, instance)
            .map_err(|_| StorageError::Invalid("无法写入本地服务信息".into()))?;
        temp.as_file().sync_all()?;
        temp.persist(&path).map_err(|e| e.error)?;
        Ok(Self(path))
    }
}

impl Drop for Marker {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

pub(super) fn open_browser(url: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;
        use std::ptr;

        #[link(name = "shell32")]
        unsafe extern "system" {
            fn ShellExecuteW(
                hwnd: *mut core::ffi::c_void,
                lp_operation: *const u16,
                lp_file: *const u16,
                lp_parameters: *const u16,
                lp_directory: *const u16,
                n_show_cmd: i32,
            ) -> isize;
        }

        const SW_SHOWNORMAL: i32 = 1;
        let to_wide = |s: &str| {
            OsStr::new(s)
                .encode_wide()
                .chain(std::iter::once(0))
                .collect::<Vec<u16>>()
        };
        let op = to_wide("open");
        let target = to_wide(url);
        let result = unsafe {
            ShellExecuteW(
                ptr::null_mut(),
                op.as_ptr(),
                target.as_ptr(),
                ptr::null(),
                ptr::null(),
                SW_SHOWNORMAL,
            )
        };
        if result > 32 {
            Ok(())
        } else {
            Err("无法打开默认浏览器".into())
        }
    }
    #[cfg(not(windows))]
    {
        let mut command = std::process::Command::new(if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        });
        command.arg(url);
        command
            .spawn()
            .map(|_| ())
            .map_err(|_| "无法打开默认浏览器".into())
    }
}
