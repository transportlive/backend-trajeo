//! Where a browser receives its messages. The address comes from the client: only the
//! known push services are called, or the server could be sent to any address, its own
//! network included.

use base64::Engine;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use reqwest::Url;

use super::encryption::{AUTH_BYTES, PUBLIC_KEY_BYTES, encrypt};

/// Chrome, Edge on some systems, Brave, Opera, Samsung; Firefox; Safari; Edge.
const HOSTS: [&str; 2] = ["fcm.googleapis.com", "updates.push.services.mozilla.com"];
const HOST_ENDINGS: [&str; 3] =
    [".push.services.mozilla.com", ".push.apple.com", ".notify.windows.com"];

const MOST_ADDRESS: usize = 1_024;

pub struct Subscription {
    pub endpoint: Url,
    pub key: Vec<u8>,
    pub auth: Vec<u8>,
}

fn endpoint(text: &str) -> Option<Url> {
    let url = Url::parse(text).ok().filter(|_| text.len() <= MOST_ADDRESS)?;
    let host = url.host_str()?;
    let is_known = HOSTS.contains(&host) || HOST_ENDINGS.iter().any(|end| host.ends_with(end));
    let is_plain = url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none();
    (is_known && is_plain).then_some(url)
}

/// Some browsers fill base64 up with `=`.
fn decode(text: &str, length: usize) -> Option<Vec<u8>> {
    let bytes = BASE64_URL_SAFE_NO_PAD.decode(text.trim_end_matches('=')).ok()?;
    (bytes.len() == length).then_some(bytes)
}

impl Subscription {
    /// `None` when it cannot be used.
    pub fn new(address: &str, key: &str, auth: &str) -> Option<Self> {
        let found = Self {
            endpoint: endpoint(address)?,
            key: decode(key, PUBLIC_KEY_BYTES)?,
            auth: decode(auth, AUTH_BYTES)?,
        };
        encrypt(b"", &found.key, &found.auth).is_ok().then_some(found)
    }

    /// One line, kept where a phone has its token.
    pub fn to_token(&self) -> String {
        let [key, auth] = [&self.key, &self.auth].map(|b| BASE64_URL_SAFE_NO_PAD.encode(b));
        format!("{}#{key}.{auth}", self.endpoint)
    }

    /// Checked again: a push service may leave the list.
    pub fn from_token(token: &str) -> Option<Self> {
        let (address, keys) = token.split_once('#')?;
        let (key, auth) = keys.split_once('.')?;
        Some(Self {
            endpoint: endpoint(address)?,
            key: decode(key, PUBLIC_KEY_BYTES)?,
            auth: decode(auth, AUTH_BYTES)?,
        })
    }
}

/// Tells the browsers from the phones.
pub fn is_web(token: &str) -> bool {
    token.starts_with("https://")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_known_push_services_are_called() {
        for good in [
            "https://fcm.googleapis.com/fcm/send/abc:def",
            "https://updates.push.services.mozilla.com/wpush/v2/abc",
            "https://web.push.apple.com/abc",
            "https://wns2-by3p.notify.windows.com/w/?token=abc",
        ] {
            assert!(endpoint(good).is_some(), "{good}");
        }
        let long = format!("https://fcm.googleapis.com/{}", "a".repeat(MOST_ADDRESS));
        for bad in [
            "http://fcm.googleapis.com/x",
            "https://fcm.googleapis.com:8443/x",
            "https://user@fcm.googleapis.com/x",
            "https://user:pass@fcm.googleapis.com/x",
            "https://fcm.googleapis.com/x#y",
            "https://fcm.googleapis.com@127.0.0.1/x",
            "https://fcm.googleapis.com.example.org/x",
            "https://fcm.googleapis.com./x",
            "https://evilpush.apple.com.example.org/x",
            "https://notpush.apple.com/x",
            "https://push.apple.com/x",
            "https://127.0.0.1/x",
            "https://[::1]/x",
            "https://2130706433/x",
            "https://localhost/x",
            "https://bus-backend:8080/x",
            "https://169.254.169.254/latest/meta-data",
            "file:///etc/passwd",
            "",
            &long,
        ] {
            assert!(endpoint(bad).is_none(), "{bad}");
        }
    }
}
