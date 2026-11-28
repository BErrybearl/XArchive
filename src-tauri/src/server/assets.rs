use super::{Response, bytes, security};
use std::{env, fs, path::Path};
use tiny_http::{Method, Request};

const FALLBACK: &str = "<!doctype html><html lang=\"zh-CN\"><meta charset=\"utf-8\">\
<title>XArchive</title><h1>XArchive 本地服务已启动</h1><p>当前构建未包含 WebUI 资源。</p></html>";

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
    let (name, mime) = match path {
        "/" | "/index.html" => ("index.html", "text/html; charset=utf-8"),
        "/app.css" => ("app.css", "text/css; charset=utf-8"),
        "/app.js" => ("app.js", "text/javascript; charset=utf-8"),
        _ => return None,
    };
    let adjacent = env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("webui").join(name)));
    let body = fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("webui")
            .join(name),
    )
    .ok()
    .or_else(|| adjacent.and_then(|path| fs::read(path).ok()))
    .or_else(|| (name == "index.html").then(|| FALLBACK.as_bytes().to_vec()))?;
    Some(bytes(200, mime, body))
}
