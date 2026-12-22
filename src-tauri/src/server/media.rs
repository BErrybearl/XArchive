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
    // 路径和实际长度由索引查询确认；Range 以磁盘字节数为准。
    let (path, mime, size) = store
        .media_file_for_entity(id)?
        .ok_or_else(|| ApiError::missing("媒体文件不存在"))?;
    let mut file = File::open(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            ApiError::missing("媒体文件不存在")
        } else {
            ApiError::internal("无法打开媒体文件")
        }
    })?;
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
    let (status, offset, length) =
        match super::security::header(request, "Range").map(|range| byte_range(range, size)) {
            Some(RangeRequest::Satisfiable(first, last)) => {
                headers.push(header(
                    "Content-Range",
                    &format!("bytes {first}-{last}/{size}"),
                ));
                (206, first, last - first + 1)
            }
            Some(RangeRequest::Unsatisfiable) => {
                return Ok(ApiError(416, "请求的媒体范围无效".into())
                    .response()
                    .with_header(header("Accept-Ranges", "bytes"))
                    .with_header(header("Content-Range", &format!("bytes */{size}"))));
            }
            // 无 Range、多区间或无法解析的写法：按完整内容响应。
            Some(RangeRequest::Ignore) | None => (200, 0, size),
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

enum RangeRequest {
    /// 无法处理或不必处理的写法：返回完整内容。
    Ignore,
    /// 起点越过文件末尾：返回 416。
    Unsatisfiable,
    Satisfiable(u64, u64),
}

fn byte_range(range: &str, size: u64) -> RangeRequest {
    let Some(spec) = range.strip_prefix("bytes=") else {
        return RangeRequest::Ignore;
    };
    // 只支持单区间；空文件（包括 bytes=0-）按完整内容返回。
    if spec.contains(',') || size == 0 {
        return RangeRequest::Ignore;
    }
    let Some((first, last)) = spec.split_once('-') else {
        return RangeRequest::Ignore;
    };
    let end = size - 1;
    if first.is_empty() {
        let Ok(suffix) = last.parse::<u64>() else {
            return RangeRequest::Ignore;
        };
        if suffix == 0 {
            return RangeRequest::Ignore;
        }
        return RangeRequest::Satisfiable(size.saturating_sub(suffix), end);
    }
    let Ok(first) = first.parse::<u64>() else {
        return RangeRequest::Ignore;
    };
    if first >= size {
        return RangeRequest::Unsatisfiable;
    }
    let last = if last.is_empty() {
        end
    } else {
        match last.parse::<u64>() {
            Ok(last) => last.min(end),
            Err(_) => return RangeRequest::Ignore,
        }
    };
    if last < first {
        return RangeRequest::Ignore;
    }
    RangeRequest::Satisfiable(first, last)
}

#[cfg(test)]
mod tests {
    use super::{RangeRequest, byte_range};

    #[test]
    fn ranges_are_clamped_ignored_or_rejected_at_the_boundary() {
        assert!(matches!(
            byte_range("bytes=0-3", 10),
            RangeRequest::Satisfiable(0, 3)
        ));
        assert!(matches!(
            byte_range("bytes=6-", 10),
            RangeRequest::Satisfiable(6, 9)
        ));
        assert!(matches!(
            byte_range("bytes=-3", 10),
            RangeRequest::Satisfiable(7, 9)
        ));
        assert!(matches!(
            byte_range("bytes=8-100", 10),
            RangeRequest::Satisfiable(8, 9)
        ));
        // 起点越过末尾才是不可满足。
        assert!(matches!(
            byte_range("bytes=10-", 10),
            RangeRequest::Unsatisfiable
        ));
        // 多区间、反向、无法解析与空文件都按完整内容响应。
        for ignored in [
            "bytes=0-1,3-4",
            "bytes=5-2",
            "bytes=-0",
            "bytes=abc-",
            "items=0-1",
            "bytes=0-3",
        ] {
            let request = byte_range(ignored, if ignored == "bytes=0-3" { 0 } else { 10 });
            assert!(
                matches!(request, RangeRequest::Ignore),
                "{ignored} 应被忽略"
            );
        }
    }
}
