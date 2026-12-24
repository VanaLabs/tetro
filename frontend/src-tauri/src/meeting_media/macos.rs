//! WebKit issues separate range requests for MP4 sample tables and audio packets.
//! Tauri's asset handler caps each at 1,024,000 bytes. WebKit treats a shortened
//! sample table as a format error, even if the rest of the file is readable.
use http_range::HttpRange;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use tauri::http::{header, Method, Request, Response, StatusCode};
use tauri::{Manager, Runtime, UriSchemeContext, UriSchemeResponder};

// Enough for over 24 hours of 48 kHz AAC sample sizes, while bounding memory
// even if WebKit asks for all remaining audio in a single open-ended range.
const MAX_READ: u64 = 16 * 1024 * 1024;

pub(crate) fn serve<R: Runtime>(
    context: UriSchemeContext<'_, R>,
    request: Request<Vec<u8>>,
    responder: UriSchemeResponder,
) {
    if context.webview_label() != "main" {
        responder.respond(empty(StatusCode::FORBIDDEN));
        return;
    }
    let scope = context.app_handle().asset_protocol_scope();
    tauri::async_runtime::spawn_blocking(move || {
        responder.respond(playback(&request, |path| scope.is_allowed(path)));
    });
}

fn empty(status: StatusCode) -> Response<Vec<u8>> {
    Response::builder().status(status).body(Vec::new()).unwrap()
}

fn playback(request: &Request<Vec<u8>>, allowed: impl FnOnce(&Path) -> bool) -> Response<Vec<u8>> {
    if request.method() != Method::GET && request.method() != Method::HEAD {
        return empty(StatusCode::METHOD_NOT_ALLOWED);
    }
    let uri = request.uri();
    let Ok(decoded) =
        percent_encoding::percent_decode_str(uri.path().trim_start_matches('/')).decode_utf8()
    else {
        return empty(StatusCode::BAD_REQUEST);
    };
    let path = Path::new(decoded.as_ref());
    // Only files explicitly granted by api_meeting_audio_path. Never accept a
    // directory, relative path, or a replacement symlink at a previously granted path.
    if uri.host() != Some("localhost")
        || !path.is_absolute()
        || path
            .components()
            .any(|part| part == std::path::Component::ParentDir)
        || path.file_stem().and_then(|s| s.to_str()) != Some("audio")
        || !path
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("mp4") || s.eq_ignore_ascii_case("m4a"))
        || !allowed(path)
        || !path.symlink_metadata().is_ok_and(|m| m.is_file())
    {
        return empty(StatusCode::FORBIDDEN);
    }
    let Ok(mut file) = File::open(path) else {
        return empty(StatusCode::NOT_FOUND);
    };
    let Ok(metadata) = file.metadata() else {
        return empty(StatusCode::INTERNAL_SERVER_ERROR);
    };
    let len = metadata.len();
    let mut response = Response::builder()
        .header(header::CONTENT_TYPE, "audio/mp4")
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CACHE_CONTROL, "no-store");
    if request.method() == Method::HEAD {
        return response
            .header(header::CONTENT_LENGTH, len)
            .body(Vec::new())
            .unwrap();
    }
    let (start, count) = match request.headers().get(header::RANGE) {
        Some(value) => {
            let ranges = HttpRange::parse_bytes(value.as_bytes(), len).unwrap_or_default();
            match ranges.as_slice() {
                [range] if range.length > 0 => (range.start, range.length.min(MAX_READ)),
                _ => {
                    return response
                        .status(StatusCode::RANGE_NOT_SATISFIABLE)
                        .header(header::CONTENT_RANGE, format!("bytes */{len}"))
                        .body(Vec::new())
                        .unwrap()
                }
            }
        }
        None => (0, len.min(MAX_READ)),
    };
    if request.headers().contains_key(header::RANGE) || count < len {
        let end = start + count - 1;
        response = response
            .status(StatusCode::PARTIAL_CONTENT)
            .header(header::CONTENT_RANGE, format!("bytes {start}-{end}/{len}"));
    }
    let mut bytes = vec![0; count as usize];
    if file
        .seek(SeekFrom::Start(start))
        .and_then(|_| file.read_exact(&mut bytes))
        .is_err()
    {
        return empty(StatusCode::INTERNAL_SERVER_ERROR);
    }
    response
        .header(header::CONTENT_LENGTH, count)
        .body(bytes)
        .unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn request(path: &Path, range: &str) -> Request<Vec<u8>> {
        let encoded = percent_encoding::utf8_percent_encode(
            path.to_str().unwrap(),
            percent_encoding::NON_ALPHANUMERIC,
        );
        Request::get(format!("tetro-audio://localhost/{encoded}"))
            .header(header::RANGE, range)
            .body(vec![])
            .unwrap()
    }

    #[test]
    fn serves_the_entire_large_sample_table_at_a_nonzero_offset() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("Meeting ժամը 14 #1");
        std::fs::create_dir(&folder).unwrap();
        let path = folder.join("audio.mp4");
        let mut file = File::create(&path).unwrap();
        file.seek(SeekFrom::Start(93_933_180)).unwrap();
        let table = vec![42; 1_368_348];
        file.write_all(&table).unwrap();
        file.set_len(95_302_055).unwrap();
        let req = request(&path, "bytes=93933180-95301527");
        let result = playback(&req, |p| p == path);
        assert_eq!(result.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(
            result.headers()[header::CONTENT_RANGE],
            "bytes 93933180-95301527/95302055"
        );
        assert_eq!(result.headers()[header::CONTENT_LENGTH], "1368348");
        assert_eq!(result.body(), &table);
        let open = playback(&request(&path, "bytes=10-"), |p| p == path);
        assert_eq!(open.body().len() as u64, MAX_READ);
        assert_eq!(
            open.headers()[header::CONTENT_RANGE],
            format!("bytes 10-{}/95302055", MAX_READ + 9)
        );
    }

    #[test]
    fn supports_probes_and_seeks_and_rejects_invalid_ranges() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("audio.m4a");
        std::fs::write(&path, b"abcdefgh").unwrap();
        let read = |range| playback(&request(&path, range), |p| p == path);
        assert_eq!(read("bytes=0-1").body(), b"ab");
        assert_eq!(read("bytes=-3").body(), b"fgh");
        assert_eq!(read("bytes=5-20").body(), b"fgh");
        for range in ["bytes=8-", "bytes=4-1", "bytes=-0", "bytes=0-1,3-4", "bad"] {
            let result = read(range);
            assert_eq!(result.status(), StatusCode::RANGE_NOT_SATISFIABLE);
            assert_eq!(result.headers()[header::CONTENT_RANGE], "bytes */8");
        }
        let mut head = request(&path, "bytes=0-1");
        *head.method_mut() = Method::HEAD;
        let result = playback(&head, |p| p == path);
        assert_eq!(result.headers()[header::CONTENT_LENGTH], "8");
        assert!(result.body().is_empty());
    }

    #[test]
    fn only_serves_granted_regular_audio_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("audio.mp4");
        let other = dir.path().join("other.mp4");
        std::fs::write(&path, b"123").unwrap();
        std::fs::write(&other, b"456").unwrap();
        let mut req = request(&path, "bytes=0-1");
        assert_eq!(playback(&req, |_| false).status(), StatusCode::FORBIDDEN);
        assert_eq!(
            playback(&request(&other, "bytes=0-1"), |_| true).status(),
            StatusCode::FORBIDDEN
        );
        std::fs::remove_file(&path).unwrap();
        std::os::unix::fs::symlink(&other, &path).unwrap();
        assert_eq!(playback(&req, |_| true).status(), StatusCode::FORBIDDEN);
        *req.method_mut() = Method::POST;
        assert_eq!(
            playback(&req, |_| true).status(),
            StatusCode::METHOD_NOT_ALLOWED
        );
    }
}
