use super::{Response, bytes, security};
use std::{env, fs, path::Path};
use tiny_http::{Method, Request};

const EMBEDDED_HTML: &str = include_str!("../../webui/index.html");
const EMBEDDED_CSS: &str = include_str!("../../webui/app.css");
const EMBEDDED_JS: &str = include_str!("../../webui/app.js");

pub(super) fn serve(
    request: &Request,
    path: &str,
    query: &str,
    port: u16,
    token: &str,
) -> Option<Response> {
    if !matches!(request.method(), Method::Get | Method::Head) {
        return None;
    }
    if path == "/"
        && request.method() == &Method::Get
        && let Some((_, supplied)) =
            url::form_urlencoded::parse(query.as_bytes()).find(|(key, _)| key == "token")
    {
        if security::loopback_host(request, port).is_none()
            || !security::matches_token(&supplied, token)
        {
            return Some(super::api::ApiError::forbidden().response());
        }
        return Some(
            bytes(302, "text/html; charset=utf-8", Vec::new())
                .with_header(super::header("Location", "/"))
                .with_header(super::header(
                    "Set-Cookie",
                    &format!("xarchive_token={token}; HttpOnly; SameSite=Strict; Path=/"),
                )),
        );
    }
    let (name, mime, embedded) = match path {
        "/" | "/index.html" => (
            "index.html",
            "text/html; charset=utf-8",
            EMBEDDED_HTML.as_bytes(),
        ),
        "/app.css" => (
            "app.css",
            "text/css; charset=utf-8",
            EMBEDDED_CSS.as_bytes(),
        ),
        "/app.js" => (
            "app.js",
            "text/javascript; charset=utf-8",
            EMBEDDED_JS.as_bytes(),
        ),
        _ => return None,
    };
    if cfg!(debug_assertions) {
        // 开发期优先读取磁盘上的 WebUI，改动无需重新编译。
        let adjacent = env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|dir| dir.join("webui").join(name)));
        let on_disk = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("webui")
                .join(name),
        )
        .ok()
        .or_else(|| adjacent.and_then(|path| fs::read(path).ok()));
        if let Some(body) = on_disk {
            return Some(bytes(200, mime, body));
        }
    }
    Some(super::static_bytes(200, mime, embedded))
}
