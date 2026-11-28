use crate::storage;
use tiny_http::{Method, Request};

pub(super) fn new_token() -> Result<String, String> {
    let mut random = [0_u8; 32];
    getrandom::fill(&mut random).map_err(|_| "无法生成本机会话令牌")?;
    Ok(storage::hex_digest(&random))
}

pub(super) fn header<'a>(request: &'a Request, name: &str) -> Option<&'a str> {
    request
        .headers()
        .iter()
        .find(|h| h.field.as_str().as_str().eq_ignore_ascii_case(name))
        .map(|h| h.value.as_str())
}

pub(super) fn loopback_host(request: &Request, port: u16) -> Option<&str> {
    header(request, "Host").filter(|host| {
        *host == format!("127.0.0.1:{port}")
            || host.eq_ignore_ascii_case(&format!("localhost:{port}"))
    })
}

pub(super) fn matches_token(candidate: &str, expected: &str) -> bool {
    candidate.len() == expected.len()
        && candidate
            .bytes()
            .zip(expected.bytes())
            .fold(0, |diff, (a, b)| diff | (a ^ b))
            == 0
}

pub(super) fn authorized(request: &Request, port: u16, token: &str) -> bool {
    let Some(host) = loopback_host(request, port) else {
        return false;
    };
    let token_matches = header(request, "X-XArchive-Token")
        .is_some_and(|t| matches_token(t, token))
        || request
            .headers()
            .iter()
            .filter(|h| h.field.equiv("Cookie"))
            .flat_map(|h| h.value.as_str().split(';'))
            .filter_map(|part| part.trim().split_once('='))
            .any(|(key, value)| key == "xarchive_token" && matches_token(value, token));
    token_matches
        && (matches!(request.method(), Method::Get | Method::Head)
            || (header(request, "Sec-Fetch-Site").is_none_or(|value| value == "same-origin")
                && header(request, "Origin")
                    .is_none_or(|origin| origin.eq_ignore_ascii_case(&format!("http://{host}")))))
}
