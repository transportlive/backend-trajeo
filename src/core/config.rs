//! Settings, read once from the environment.

use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::str::FromStr;

use anyhow::{Context, Result, bail, ensure};
use axum::http::HeaderValue;

use super::mail::MailSettings;
use super::site::Site;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FeedMode {
    Live,
    Replay,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PushMode {
    Log,
    Expo,
}

/// The road seen from the buses, a beta.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrafficMode {
    Off,
    /// Learns the usual speeds, and shows nothing.
    Learn,
    On,
}

/// A value that must never reach the logs.
#[derive(Clone, Default)]
pub struct Secret(pub String);

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("[secret]")
    }
}

/// A block of addresses, `172.30.0.0/24`. A single address is a block too.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Network {
    base: IpAddr,
    bits: u8,
}

impl FromStr for Network {
    type Err = anyhow::Error;

    fn from_str(text: &str) -> Result<Self> {
        let (base, bits) = text.split_once('/').map_or((text, None), |(a, b)| (a, Some(b)));
        let base: IpAddr = base.parse()?;
        let most = if base.is_ipv4() { 32 } else { 128 };
        let bits = bits.map_or(Ok(most), str::parse)?;
        ensure!((1..=most).contains(&bits), "invalid prefix length in {text}");
        Ok(Self { base, bits })
    }
}

impl Network {
    pub fn contains(&self, address: IpAddr) -> bool {
        match (self.base, address.to_canonical()) {
            (IpAddr::V4(a), IpAddr::V4(b)) => {
                (u32::from(a) ^ u32::from(b)).checked_shr(32 - u32::from(self.bits)) == Some(0)
            }
            (IpAddr::V6(a), IpAddr::V6(b)) => {
                (u128::from(a) ^ u128::from(b)).checked_shr(128 - u32::from(self.bits)) == Some(0)
            }
            _ => false,
        }
    }
}

/// Values separated by commas.
fn list(text: &str) -> Vec<String> {
    text.split(',').map(str::trim).filter(|v| !v.is_empty()).map(str::to_owned).collect()
}

#[derive(Clone, Debug)]
pub struct Config {
    pub production: bool,
    pub listen: SocketAddr,
    pub workers: usize,
    pub data_dir: PathBuf,
    pub feed_mode: FeedMode,
    /// One folder for each carrier: `gtfs.zip`, provided at installation,
    /// `replay/`, recorded samples, and `tickets.json`, to replace the list.
    pub carriers_dir: PathBuf,
    /// Ids of the carriers in service; empty = all.
    pub carriers: Vec<String>,
    /// Requests a day that the feeds of all the carriers may share.
    pub daily_requests: u32,
    pub refresh: Refresh,
    pub upstream_url: String,
    pub partner_key: Secret,
    pub jwt_secret: Secret,
    pub cors_origins: Vec<HeaderValue>,
    /// Public addresses, and the robots that may read the pages.
    pub site: Site,
    pub mail: MailSettings,
    /// Number of reverse proxies in front of the server that append to
    /// `X-Forwarded-For`. Zero = the header is ignored.
    pub trusted_proxies: usize,
    /// Addresses from which the header is believed. Empty = any, which only
    /// development accepts.
    pub proxy_networks: Vec<Network>,
    pub max_sockets: usize,
    pub max_sockets_per_ip: usize,
    pub history_days: i64,
    /// The history is served only after this delay.
    pub history_delay_minutes: i64,
    /// Address index, built apart. Without it, address search is unavailable.
    pub address_index: PathBuf,
    /// Uploads stop when less than this is free on the data disk.
    pub min_free_disk_mb: u64,
    pub photos_enabled: bool,
    pub photo_delay_hours: i64,
    pub push_mode: PushMode,
    pub push_url: String,
    /// Access token of the Expo project, sent with every request.
    pub expo_access_token: Secret,
    /// `@owner/project`: device tokens of other projects are forgotten.
    pub expo_project: Option<String>,
    /// Private key of the messages to browsers. Empty = browsers get none.
    pub web_push_key: Secret,
    /// Given to the push services of the browsers, `mailto:` or `https:`.
    pub web_push_contact: String,
    pub inactive_account_days: i64,
    pub map_style_url: Option<String>,
    pub terms_version: String,
    pub photo_license_version: String,
    pub history_film: Film,
    pub traffic: TrafficMode,
    /// What all the tokens of one account may spend, and all the accounts
    /// together. Zero a day = no access with tokens.
    pub api_units_per_minute: u32,
    pub api_units_per_day: u32,
    pub api_global_units_per_minute: u32,
    /// Multiplies every rate limit. For load tests only.
    pub rate_factor: f64,
}

/// How often the feeds are read, in seconds.
#[derive(Clone, Debug, PartialEq)]
pub struct Refresh {
    /// Shortest time between two requests for measured positions.
    pub live: u32,
    /// Carrier, kind of feed and period, for some feeds.
    pub feeds: Vec<(String, String, u32)>,
}

/// Who can watch the recorded positions. The statistics do not depend on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Film {
    /// The whole map, and a chosen zone.
    All,
    /// The whole map only.
    General,
    None,
}

impl Film {
    pub fn name(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::General => "general",
            Self::None => "none",
        }
    }
}

pub const MINIMUM_AGE: i32 = 13;

/// Shortest time between two requests for positions, unless it is set.
const LIVE_REFRESH: u32 = 5;
/// Requests a day with a free key, which allows about 12,000.
const KEY_REQUESTS: u32 = 11_500;
/// Without a key the platform accepts 100 a day.
const ANONYMOUS_REQUESTS: u32 = 95;

type Lookup<'a> = &'a dyn Fn(&str) -> Option<String>;

fn parsed<T: FromStr>(get: Lookup, name: &str, default: T) -> Result<T>
where
    T::Err: std::error::Error + Send + Sync + 'static,
{
    match get(name).filter(|v| !v.is_empty()) {
        Some(value) => value.parse().with_context(|| format!("{name} is not valid")),
        None => Ok(default),
    }
}

/// `tec:tripUpdates=30,stib:positions=5`. The names are checked by the poller, which
/// knows the feeds.
fn feed_periods(text: &str) -> Result<Vec<(String, String, u32)>> {
    let read = |item: String| {
        let (feed, seconds) = item.split_once('=')?;
        let (carrier, kind) = feed.trim().split_once(':')?;
        let seconds = seconds.trim().parse().ok().filter(|s| (1..=3_600).contains(s))?;
        Some((carrier.to_owned(), kind.to_owned(), seconds))
    };
    let form = "FEED_REFRESH_SECONDS is like tec:tripUpdates=30, from 1 to 3600 seconds";
    list(text).into_iter().map(|item| read(item).context(form)).collect()
}

/// Web sites that may call the service, exactly as a browser names them.
fn origins(text: &str) -> Result<Vec<HeaderValue>> {
    let check = |origin: String| {
        let host = origin.strip_prefix("https://").or_else(|| origin.strip_prefix("http://"));
        ensure!(
            host.is_some_and(|h| !h.is_empty() && !h.contains(['/', '*', ' ', '@'])),
            "CORS_ORIGINS: {origin} is not like https://example.org"
        );
        origin.parse().with_context(|| format!("CORS_ORIGINS: {origin}"))
    };
    list(text).into_iter().map(check).collect()
}

impl Config {
    /// The feeds are samples: whatever is computed from them is a demonstration.
    pub fn is_demo(&self) -> bool {
        self.feed_mode == FeedMode::Replay
    }

    /// Where positions and statistics are kept. Those of a replay are apart.
    pub fn recorded_dir(&self) -> PathBuf {
        if self.is_demo() { self.data_dir.join("demo") } else { self.data_dir.clone() }
    }

    pub fn from_env() -> Result<Self> {
        Self::from_lookup(&|name| std::env::var(name).ok())
    }

    pub fn from_lookup(get: Lookup) -> Result<Self> {
        let text = |name: &str, default: &str| {
            get(name).filter(|v| !v.is_empty()).unwrap_or_else(|| default.to_owned())
        };
        let data_dir = PathBuf::from(text("DATA_DIR", "data"));
        let production = match text("APP_ENV", "development").as_str() {
            "production" => true,
            "development" => false,
            other => bail!("APP_ENV must be production or development, not {other}"),
        };
        let feed_mode = match text("FEED_MODE", "replay").as_str() {
            "live" => FeedMode::Live,
            "replay" => FeedMode::Replay,
            other => bail!("FEED_MODE must be live or replay, not {other}"),
        };
        let history_film = match text("HISTORY_FILM", "none").as_str() {
            "all" => Film::All,
            "general" => Film::General,
            "none" => Film::None,
            other => bail!("HISTORY_FILM must be all, general or none, not {other}"),
        };
        let traffic = match text("TRAFFIC_ENABLED", "false").as_str() {
            "false" => TrafficMode::Off,
            "learn" => TrafficMode::Learn,
            "true" => TrafficMode::On,
            other => bail!("TRAFFIC_ENABLED must be false, learn or true, not {other}"),
        };
        let push_mode = match text("PUSH_MODE", "log").as_str() {
            "log" => PushMode::Log,
            "expo" => PushMode::Expo,
            other => bail!("PUSH_MODE must be log or expo, not {other}"),
        };
        let partner_key = text("BMC_PARTNER_KEY", "").trim().to_owned();
        // The value is not repeated: it may be a true key, badly copied.
        ensure!(
            HeaderValue::from_str(&partner_key).is_ok(),
            "BMC_PARTNER_KEY holds characters that no key has"
        );
        let has_key = !partner_key.is_empty();
        let site = Site::from_lookup(get, production && feed_mode == FeedMode::Live)?;
        let mut config = Self {
            mail: MailSettings::from_lookup(get, production, site.url.as_deref())?,
            production,
            listen: parsed(get, "LISTEN", SocketAddr::from(([0, 0, 0, 0], 8080)))?,
            workers: parsed(get, "WORKERS", 2usize)?.clamp(1, 4),
            feed_mode,
            carriers_dir: PathBuf::from(text(
                "CARRIERS_DIR",
                &data_dir.join("carriers").to_string_lossy(),
            )),
            carriers: list(&text("CARRIERS", "")),
            daily_requests: parsed(
                get,
                "DAILY_REQUESTS",
                if has_key { KEY_REQUESTS } else { ANONYMOUS_REQUESTS },
            )?,
            refresh: Refresh {
                live: parsed(get, "LIVE_REFRESH_SECONDS", LIVE_REFRESH)?,
                feeds: feed_periods(&text("FEED_REFRESH_SECONDS", ""))?,
            },
            upstream_url: text("UPSTREAM_URL", "https://api.belgianmobility.io/api"),
            partner_key: Secret(partner_key),
            jwt_secret: Secret(text("JWT_SECRET", "")),
            cors_origins: origins(&text("CORS_ORIGINS", ""))?,
            site,
            trusted_proxies: parsed(get, "TRUSTED_PROXIES", 0)?,
            proxy_networks: list(&text("TRUSTED_PROXY_NETWORKS", ""))
                .iter()
                .map(|n| n.parse().with_context(|| format!("TRUSTED_PROXY_NETWORKS: {n}")))
                .collect::<Result<_>>()?,
            max_sockets: parsed(get, "MAX_SOCKETS", 8_000)?,
            max_sockets_per_ip: parsed(get, "MAX_SOCKETS_PER_IP", 200)?,
            history_days: parsed(get, "HISTORY_DAYS", 30)?,
            history_delay_minutes: parsed(
                get,
                "HISTORY_DELAY_MINUTES",
                if feed_mode == FeedMode::Live { 15 } else { 0 },
            )?,
            address_index: PathBuf::from(text(
                "ADDRESS_INDEX",
                &data_dir.join("addresses.idx").to_string_lossy(),
            )),
            min_free_disk_mb: parsed(get, "MIN_FREE_DISK_MB", 1_024)?,
            photos_enabled: parsed(get, "PHOTOS_ENABLED", false)?,
            photo_delay_hours: parsed(get, "PHOTO_DELAY_HOURS", 24)?,
            push_mode,
            push_url: text("PUSH_URL", "https://exp.host/--/api/v2/push/send"),
            expo_access_token: Secret(text("EXPO_ACCESS_TOKEN", "")),
            expo_project: get("EXPO_PROJECT").filter(|v| !v.is_empty()),
            web_push_key: Secret(text("WEB_PUSH_PRIVATE_KEY", "")),
            web_push_contact: text("WEB_PUSH_CONTACT", ""),
            inactive_account_days: parsed(get, "INACTIVE_ACCOUNT_DAYS", 0)?,
            map_style_url: get("MAP_STYLE_URL").filter(|v| !v.is_empty()),
            terms_version: text("TERMS_VERSION", "2026-12"),
            photo_license_version: text("PHOTO_LICENSE_VERSION", "2026-12"),
            history_film,
            traffic,
            api_units_per_minute: parsed(get, "API_UNITS_PER_MINUTE", 60)?,
            api_units_per_day: parsed(get, "API_UNITS_PER_DAY", 5_000)?,
            api_global_units_per_minute: parsed(get, "API_GLOBAL_UNITS_PER_MINUTE", 600)?,
            rate_factor: parsed(get, "RATE_FACTOR", 1.0)?,
            data_dir,
        };
        config.check()?;
        if config.production {
            // Zero is a valid answer, silence is not: a wrong count either lets
            // clients choose their address or makes them share one.
            ensure!(
                get("TRUSTED_PROXIES").is_some_and(|v| !v.is_empty()),
                "TRUSTED_PROXIES must be set in production (0 = no proxy in front)"
            );
        }
        Ok(config)
    }

    pub fn is_trusted_proxy(&self, peer: IpAddr) -> bool {
        self.proxy_networks.is_empty() || self.proxy_networks.iter().any(|n| n.contains(peer))
    }

    fn check(&mut self) -> Result<()> {
        ensure!(
            (1..=300).contains(&self.refresh.live),
            "LIVE_REFRESH_SECONDS must be between 1 and 300"
        );
        if self.production {
            ensure!(!self.jwt_secret.0.is_empty(), "JWT_SECRET is required in production");
            ensure!(self.rate_factor <= 1.0, "RATE_FACTOR cannot exceed 1 in production");
            ensure!(
                self.trusted_proxies == 0 || !self.proxy_networks.is_empty(),
                "TRUSTED_PROXY_NETWORKS must list the addresses of the proxies"
            );
            // Both carry a secret or the tokens of the users.
            let style = self.map_style_url.as_deref().unwrap_or("https://");
            for (name, url) in [
                ("UPSTREAM_URL", self.upstream_url.as_str()),
                ("PUSH_URL", self.push_url.as_str()),
                ("MAP_STYLE_URL", style),
            ] {
                ensure!(url.starts_with("https://"), "{name} must use https in production");
            }
            if self.push_mode == PushMode::Expo {
                ensure!(
                    !self.expo_access_token.0.is_empty() && self.expo_project.is_some(),
                    "EXPO_ACCESS_TOKEN and EXPO_PROJECT are required when PUSH_MODE=expo"
                );
            }
        }
        let contact = &self.web_push_contact;
        ensure!(
            self.web_push_key.0.is_empty()
                || ["mailto:", "https://"].iter().any(|start| contact.starts_with(start)),
            "WEB_PUSH_CONTACT, like mailto:name@example.org, goes with WEB_PUSH_PRIVATE_KEY"
        );
        if self.jwt_secret.0.is_empty() {
            // Sessions then end with the process, which is fine in development.
            self.jwt_secret = Secret(crate::core::random::random_token());
        }
        ensure!(self.jwt_secret.0.len() >= 32, "JWT_SECRET must have at least 32 characters");
        ensure!(!is_repetitive(&self.jwt_secret.0), "JWT_SECRET must be random");
        ensure!((1..=365).contains(&self.history_days), "HISTORY_DAYS must be between 1 and 365");
        ensure!(
            (0..=1_440).contains(&self.history_delay_minutes),
            "HISTORY_DELAY_MINUTES must be between 0 and 1440"
        );
        // The dearest request costs ten units: with less, it could never be made.
        ensure!(
            (10..=100_000).contains(&self.api_units_per_minute)
                && (10..=1_000_000).contains(&self.api_global_units_per_minute),
            "API_UNITS_PER_MINUTE and API_GLOBAL_UNITS_PER_MINUTE must be at least 10"
        );
        ensure!(self.photo_delay_hours >= 0, "PHOTO_DELAY_HOURS cannot be negative");
        Ok(())
    }
}

/// Few different characters, or one motif again and again. A length check alone
/// accepts such a secret.
fn is_repetitive(secret: &str) -> bool {
    let bytes = secret.as_bytes();
    let different = bytes.iter().collect::<std::collections::HashSet<_>>().len();
    let periodic = |length: usize| bytes.iter().zip(&bytes[length..]).all(|(a, b)| a == b);
    different < 8 || (1..=bytes.len() / 2).any(periodic)
}

#[cfg(test)]
mod tests;
