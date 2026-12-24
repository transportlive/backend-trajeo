//! Requests to the operators' platform.

use std::time::Duration;

use anyhow::{Result, bail, ensure};
use bytes::{Bytes, BytesMut};
use reqwest::header::{ETAG, IF_NONE_MATCH, RETRY_AFTER};
use reqwest::{Client, Response, StatusCode};

/// Decompressed size limit of a realtime feed; the largest one is about 7 MB.
const MAX_FEED_BYTES: usize = 32 * 1024 * 1024;

/// Longest wait that the operator may ask for.
const MAX_RETRY_AFTER: Duration = Duration::from_secs(600);

pub enum Fetched {
    Unchanged,
    /// The server asked to wait.
    Limited(Duration),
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
    pub(super) key: String,
}

impl Upstream {
    pub(super) async fn get(&self, url: &str, etag: Option<&str>) -> Result<Response> {
        let mut request = self.client.get(url).header("bmc-partner-key", &self.key);
        if let Some(etag) = etag {
            request = request.header(IF_NONE_MATCH, etag);
        }
        // The URL is dropped from errors; it is not secret but adds nothing.
        Ok(request.send().await.map_err(reqwest::Error::without_url)?)
    }

    pub(super) async fn fetch(&self, url: &str, etag: Option<&str>) -> Result<Fetched> {
        let mut response = self.get(url, etag).await?;
        match response.status() {
            StatusCode::NOT_MODIFIED => return Ok(Fetched::Unchanged),
            StatusCode::TOO_MANY_REQUESTS => return Ok(Fetched::Limited(retry_after(&response))),
            StatusCode::OK => {}
            status => bail!("upstream answered {status}"),
        }
        let etag = header(&response, ETAG);
        let mut bytes = BytesMut::new();
        while let Some(chunk) = response.chunk().await.map_err(reqwest::Error::without_url)? {
            ensure!(bytes.len() + chunk.len() <= MAX_FEED_BYTES, "feed too large");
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

/// Doubles with each failure, plus up to 20 % so that retries spread out.
pub(super) fn backoff(period: Duration, failures: u32, max: Duration) -> Duration {
    let wait = period.saturating_mul(1 << failures.min(6)).min(max).max(period);
    wait + wait.mul_f64(f64::from(crate::core::random::random_u32()) / f64::from(u32::MAX) * 0.2)
}
