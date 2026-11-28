use super::{
    AppState, Response,
    api::{ApiError, ApiResult},
    header,
};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
};
use tiny_http::{Request, StatusCode};

pub(super) fn serve(state: &AppState, request: &Request, id: &str) -> ApiResult<Response> {
    let id: i64 = id
        .parse()
        .ok()
        .filter(|id| *id > 0)
        .ok_or_else(|| ApiError::bad("媒体编号无效"))?;
    let store = state.read_store()?;
    let (path, mime, _) = store
        .media_file_for_entity(id)?
        .ok_or_else(|| ApiError::missing("媒体文件不存在"))?;
    let mut file = File::open(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            ApiError::missing("媒体文件不存在")
        } else {
            ApiError::internal("无法打开媒体文件")
        }
    })?;
    let size = file
        .metadata()
        .map_err(|_| ApiError::internal("无法读取媒体文件信息"))?
        .len();
    let mime = match mime.as_str() {
        "image/jpeg" | "image/png" | "image/gif" | "image/webp" | "image/avif" | "image/bmp"
        | "image/tiff" | "image/x-icon" | "video/mp4" | "video/webm" | "video/quicktime" => {
            mime.as_str()
        }
        _ => "application/octet-stream",
    };
    let mut headers = vec![
        header("Content-Type", mime),
        header("Accept-Ranges", "bytes"),
    ];
    let (status, offset, length) = if let Some(range) = super::security::header(request, "Range") {
        let Some((first, last)) = byte_range(range, size) else {
            return Ok(ApiError(416, "请求的媒体范围无效".into())
                .response()
                .with_header(header("Accept-Ranges", "bytes"))
                .with_header(header("Content-Range", &format!("bytes */{size}"))));
        };
        headers.push(header(
            "Content-Range",
            &format!("bytes {first}-{last}/{size}"),
        ));
        (206, first, last - first + 1)
    } else {
        (200, 0, size)
    };
    file.seek(SeekFrom::Start(offset))
        .map_err(|_| ApiError::internal("无法定位媒体文件中的读取位置"))?;
    let length_usize = usize::try_from(length)
        .map_err(|_| ApiError::internal("媒体文件大小超出当前程序的读取范围"))?;
    Ok(tiny_http::Response::new(
        StatusCode(status),
        headers,
        file.take(length),
        Some(length_usize),
        None,
    )
    .with_chunked_threshold(usize::MAX)
    .boxed())
}

fn byte_range(range: &str, size: u64) -> Option<(u64, u64)> {
    let (first, last) = range.strip_prefix("bytes=")?.split_once('-')?;
    let end = size.checked_sub(1)?;
    if first.is_empty() {
        let suffix = last.parse::<u64>().ok()?;
        return (suffix > 0).then_some((size.saturating_sub(suffix), end));
    }
    let first = first.parse::<u64>().ok()?;
    let last = if last.is_empty() {
        end
    } else {
        last.parse::<u64>().ok()?.min(end)
    };
    (first <= last).then_some((first, last))
}
