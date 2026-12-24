//! Requests to the operators' platform.

use std::time::Duration;

use anyhow::{Result, bail, ensure};
use bytes::{Bytes, BytesMut};
use reqwest::header::{ETAG, HeaderValue, IF_NONE_MATCH, RETRY_AFTER};
use reqwest::{Client, Response, StatusCode};

/// Longest wait that the operator may ask for.
const MAX_RETRY_AFTER: Duration = Duration::from_secs(3_600);

pub enum Fetched {
    Unchanged,
    /// The server asked to wait.
    Limited(Duration),
    /// The key is not accepted, or one is needed.
    Refused,
    Body {
        bytes: Bytes,
        etag: Option<String>,
    },
}

pub fn client() -> Result<Client> {
    Ok(Client::builder()
        .user_agent(concat!("bus-backend/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(10))
        .read_timeout(Duration::from_secs(20))
        .redirect(reqwest::redirect::Policy::none())
        .build()?)
}

pub(super) struct Upstream {
    pub(super) client: Client,
    /// Empty = none: the platform accepts a few requests without it.
    pub(super) key: String,
}

impl Upstream {
    pub(super) async fn get(&self, url: &str, etag: Option<&str>) -> Result<Response> {
        let mut request = self.client.get(url);
        if !self.key.is_empty() {
            // Marked, so that nothing prints it.
            let mut key = HeaderValue::from_str(&self.key)?;
            key.set_sensitive(true);
            request = request.header("bmc-partner-key", key);
        }
        if let Some(etag) = etag {
            request = request.header(IF_NONE_MATCH, etag);
        }
        // The URL is dropped from errors; it is not secret but adds nothing.
        Ok(request.send().await.map_err(reqwest::Error::without_url)?)
    }

    /// `most` is the size accepted, decompressed.
    pub(super) async fn fetch(
        &self,
        url: &str,
        etag: Option<&str>,
        most: usize,
    ) -> Result<Fetched> {
        let mut response = self.get(url, etag).await?;
        match response.status() {
            StatusCode::NOT_MODIFIED => return Ok(Fetched::Unchanged),
            StatusCode::TOO_MANY_REQUESTS => return Ok(Fetched::Limited(retry_after(&response))),
            // The platform answers 403 when the quota of the day is spent, and says
            // when it comes back. Without that, it is about the key.
            StatusCode::FORBIDDEN if header(&response, RETRY_AFTER).is_some() => {
                return Ok(Fetched::Limited(retry_after(&response)));
            }
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => return Ok(Fetched::Refused),
            StatusCode::OK => {}
            status => bail!("upstream answered {status}"),
        }
        let etag = header(&response, ETAG);
        let mut bytes = BytesMut::new();
        while let Some(chunk) = response.chunk().await.map_err(reqwest::Error::without_url)? {
            ensure!(bytes.len() + chunk.len() <= most, "feed too large");
            bytes.extend_from_slice(&chunk);
        }
        Ok(Fetched::Body { bytes: bytes.freeze(), etag })
    }
}

pub(super) fn header(response: &Response, name: reqwest::header::HeaderName) -> Option<String> {
    Some(response.headers().get(name)?.to_str().ok()?.to_owned())
}

fn retry_after(response: &Response) -> Duration {
    let seconds = header(response, RETRY_AFTER).and_then(|v| v.parse().ok()).unwrap_or(60);
    Duration::from_secs(seconds).min(MAX_RETRY_AFTER)
}

/// Longest wait after errors, in seconds, unless the feed is read less often. Short:
/// the map is empty meanwhile, and the allowance is respected anyway.
const MAX_BACKOFF: f64 = 120.0;

/// Seconds to wait: doubles with each failure, plus up to 20 % so that retries
/// spread out.
pub(super) fn backoff(period: f64, failures: u32) -> f64 {
    let wait = (period * f64::from(1 << failures.min(6))).min(MAX_BACKOFF).max(period);
    wait * (1.0 + f64::from(crate::core::random::random_u32()) / f64::from(u32::MAX) * 0.2)
}
