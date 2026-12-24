//! Answers that the client may keep and ask again with their tag.

use std::collections::VecDeque;
use std::io::Write;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use axum::Json;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use flate2::Compression;
use flate2::write::GzEncoder;
use serde::Serialize;

use super::PATIENCE;
use super::error::{ApiError, ApiResult};
use crate::core::limits::slots::Slots;

/// Forms kept: everything, and what people choose most.
const KEPT: usize = 8;

/// The last compressed forms of one large answer, the same for everyone. All the
/// connections that receive one share its bytes.
#[derive(Clone, Default)]
pub struct Packed(Arc<Mutex<VecDeque<(String, Bytes)>>>);

impl Packed {
    fn known(&self, tag: &str) -> Option<Bytes> {
        let mut known = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let at = known.iter().position(|(t, _)| t == tag)?;
        let found = known.remove(at)?;
        let bytes = found.1.clone();
        known.push_front(found);
        Some(bytes)
    }

    fn get(&self, tag: &str, body: impl FnOnce() -> Vec<u8>) -> std::io::Result<Bytes> {
        if let Some(bytes) = self.known(tag) {
            return Ok(bytes);
        }
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(&body())?;
        let bytes = Bytes::from(encoder.finish()?);
        let mut known = self.0.lock().unwrap_or_else(|e| e.into_inner());
        known.retain(|(t, _)| t != tag);
        known.push_front((tag.to_owned(), bytes.clone()));
        known.truncate(KEPT);
        Ok(bytes)
    }
}

pub fn accepts_gzip(headers: &HeaderMap) -> bool {
    let accepted = headers.get(header::ACCEPT_ENCODING).and_then(|v| v.to_str().ok());
    let mut names = accepted.unwrap_or_default().split(',');
    names.any(|name| {
        let (name, weight) = name.split_once(';').unwrap_or((name, "q=1"));
        let weight = weight.trim().strip_prefix("q=").and_then(|q| q.parse::<f32>().ok());
        name.trim().eq_ignore_ascii_case("gzip") && weight.is_some_and(|weight| weight > 0.0)
    })
}

/// Like `cached`, compressed once for all, away from the threads that serve
/// everyone. `form` tells the forms of the answer apart; `body` writes its JSON.
pub async fn cached_packed(
    headers: &HeaderMap,
    (tag, form): (&str, &str),
    (packed, slots): (&Packed, &Slots),
    body: impl FnOnce() -> Vec<u8> + Send + 'static,
) -> ApiResult<Response> {
    let mut answer = cached(headers, tag, || ());
    if answer.status() == StatusCode::NOT_MODIFIED {
        return Ok(answer);
    }
    let is_packed = accepts_gzip(headers);
    let key = format!("{tag} {form}");
    let bytes = match packed.known(&key).filter(|_| is_packed) {
        Some(bytes) => bytes,
        None => {
            let packed = packed.clone();
            let work = move |_: &AtomicBool| match is_packed {
                true => packed.get(&key, body),
                false => Ok(Bytes::from(body())),
            };
            let done = slots.try_run(PATIENCE, work).await?;
            done.ok_or_else(ApiError::busy)?.map_err(ApiError::internal)?
        }
    };
    *answer.body_mut() = bytes.into();
    let set = answer.headers_mut();
    set.remove(header::CONTENT_LENGTH);
    set.insert(header::VARY, HeaderValue::from_static("accept-encoding"));
    if is_packed {
        set.insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
        if let Ok(weak) = HeaderValue::from_str(&format!("W/\"{tag}\"")) {
            set.insert(header::ETAG, weak);
        }
    }
    Ok(answer)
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
        packed.get("1", || unreachable!()).unwrap();
        for tag in 3..200 {
            packed.get(&tag.to_string(), Vec::new).unwrap();
        }
        assert_eq!(packed.0.lock().unwrap().len(), KEPT);
    }

    #[test]
    fn a_weight_does_not_change_who_compresses() {
        let accepts = |value: &str| {
            let value = HeaderValue::from_str(value).unwrap();
            accepts_gzip(&HeaderMap::from_iter([(header::ACCEPT_ENCODING, value)]))
        };
        assert!(accepts("gzip") && accepts("br, gzip;q=0.1") && accepts("GZIP; q=1"));
        assert!(!accepts("gzip;q=0") && !accepts("br") && !accepts(""));
    }
}
