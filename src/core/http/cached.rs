//! Answers that the client may keep and ask again with their tag.

use std::io::Write;
use std::sync::Mutex;

use axum::Json;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use flate2::Compression;
use flate2::write::GzEncoder;
use serde::Serialize;

use super::error::ApiError;

/// The last compressed form of one large answer, the same for everyone. All the
/// connections that receive it share its bytes.
#[derive(Default)]
pub struct Packed(Mutex<Option<(String, Bytes)>>);

impl Packed {
    fn get(&self, tag: &str, body: impl FnOnce() -> Vec<u8>) -> std::io::Result<Bytes> {
        // The others wait: they want the same bytes.
        let mut last = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, bytes)) = last.as_ref().filter(|(known, _)| known == tag) {
            return Ok(bytes.clone());
        }
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(&body())?;
        let bytes = Bytes::from(encoder.finish()?);
        *last = Some((tag.to_owned(), bytes.clone()));
        Ok(bytes)
    }
}

fn accepts_gzip(headers: &HeaderMap) -> bool {
    let accepted = headers.get(header::ACCEPT_ENCODING).and_then(|v| v.to_str().ok());
    let names = accepted.unwrap_or_default().split(',');
    // With parameters (`gzip;q=0`), the usual way decides.
    names.map(str::trim).any(|name| name == "gzip")
}

/// Like `cached`, compressed once for all.
pub fn cached_packed<T: Serialize>(
    headers: &HeaderMap,
    tag: &str,
    packed: &Packed,
    body: impl FnOnce() -> T,
) -> Response {
    let mut answer = cached(headers, tag, || ());
    if answer.status() == StatusCode::NOT_MODIFIED {
        return answer;
    }
    if !accepts_gzip(headers) {
        return cached(headers, tag, body);
    }
    match packed.get(tag, || serde_json::to_vec(&body()).unwrap_or_default()) {
        Ok(bytes) => {
            *answer.body_mut() = bytes.into();
            let set = answer.headers_mut();
            set.remove(header::CONTENT_LENGTH);
            set.insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
            set.insert(header::VARY, HeaderValue::from_static("accept-encoding"));
            if let Ok(weak) = HeaderValue::from_str(&format!("W/\"{tag}\"")) {
                set.insert(header::ETAG, weak);
            }
            answer
        }
        Err(error) => ApiError::internal(error).into_response(),
    }
}

/// The body, unless the client already has this version of it. `tag` is given
/// without quotes.
pub fn cached<T: Serialize>(headers: &HeaderMap, tag: &str, body: impl FnOnce() -> T) -> Response {
    let etag = format!("\"{tag}\"");
    let known = headers.get(header::IF_NONE_MATCH).and_then(|v| v.to_str().ok());
    // Compression marks the tag as weak on the way out: compare without the mark.
    let matches = |tags: &str| {
        let plain = |tag: &str| tag.trim().trim_start_matches("W/").to_owned();
        tags.split(',').map(plain).any(|tag| tag == "*" || tag == etag)
    };
    let validators =
        [(header::ETAG, etag.clone()), (header::CACHE_CONTROL, "public, max-age=300".to_owned())];
    if known.is_some_and(matches) {
        return (StatusCode::NOT_MODIFIED, validators).into_response();
    }
    (validators, Json(body())).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_is_compressed_once_for_each_version() {
        let packed = Packed::default();
        let first = packed.get("1", || b"one".to_vec()).unwrap();
        let again = packed.get("1", || unreachable!()).unwrap();
        assert_eq!(first.as_ptr(), again.as_ptr());
        assert_ne!(packed.get("2", || b"two".to_vec()).unwrap(), first);
    }
}
