//! Runs around every request: client address, general limit, log, headers.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Instant;

use axum::extract::{ConnectInfo, MatchedPath, Request, State};
use axum::http::{HeaderMap, HeaderValue, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use tracing::{info, warn};

use super::error::ApiError;
use super::extract::Client;
use crate::core::clock::real_now;
use crate::core::config::Config;
use crate::core::context::Core;
use crate::core::limits::rate::{Rule, network, site, truncated};

/// Address of the client, and what is wrong with the proxy settings if they do
/// not match the request.
fn client_address(
    peer: IpAddr,
    headers: &HeaderMap,
    config: &Config,
) -> (IpAddr, Option<&'static str>) {
    let mut chain = headers
        .get_all(FORWARDED)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .map(str::trim)
        .peekable();
    if config.trusted_proxies == 0 || !config.is_trusted_proxy(peer) {
        let unexpected = chain.peek().is_some();
        return (peer, unexpected.then_some("X-Forwarded-For ignored: not from a trusted proxy"));
    }
    // Each trusted proxy appends the address it saw, so only the last ones can
    // be believed; anything before them is written by the client.
    let chain: Vec<&str> = chain.collect();
    let written = chain.len().checked_sub(config.trusted_proxies).map(|i| chain[i]);
    match written.and_then(parse_address) {
        Some(address) => (address, None),
        None => (peer, Some("no usable X-Forwarded-For from the proxy: its clients share limits")),
    }
}

const FORWARDED: &str = "x-forwarded-for";

/// `address`, `address:port`, `[address]` or `[address]:port`.
fn parse_address(text: &str) -> Option<IpAddr> {
    let bare = text.strip_prefix('[').and_then(|t| t.strip_suffix(']')).unwrap_or(text);
    bare.parse().ok().or_else(|| text.parse::<SocketAddr>().ok().map(|a| a.ip()))
}

/// At most one warning a minute: any client can cause them.
fn warn_about_proxy(problem: &'static str) {
    static LAST: AtomicI64 = AtomicI64::new(0);
    let (now, last) = (real_now(), LAST.load(Ordering::Relaxed));
    if now - last >= 60
        && LAST.compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed).is_ok()
    {
        warn!(problem, "check TRUSTED_PROXIES and TRUSTED_PROXY_NETWORKS");
    }
}

fn check_limits(core: &Core, client: &Client, route: &str) -> Result<(), ApiError> {
    let rule = match route {
        route if route.starts_with("/pages/preview/") => Rule::Previews,
        route if route.starts_with("/pages/") => Rule::Pages,
        _ => Rule::General,
    };
    // The site has a rule of its own here, much wider.
    core.limiter.check(rule, &client.network).map_err(ApiError::rate_limited)?;
    if client.site == client.network {
        return Ok(());
    }
    core.limiter.check(Rule::Site, &client.site).map_err(ApiError::rate_limited)
}

pub async fn guard(State(core): State<Arc<Core>>, mut request: Request, next: Next) -> Response {
    let started = Instant::now();
    let peer = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED), |info| info.0.ip());
    let (address, problem) = client_address(peer, request.headers(), &core.config);
    if let Some(problem) = problem {
        warn_about_proxy(problem);
    }
    let client = Client { network: network(address), site: site(address) };
    // The route pattern, never the path or the query: they can hold positions.
    let route =
        request.extensions().get::<MatchedPath>().map_or("unmatched", |p| p.as_str()).to_owned();
    let method = request.method().clone();
    let private = route.starts_with("/v1/me")
        || route.starts_with("/v1/auth")
        || route.starts_with("/v1/moderation")
        || route.starts_with("/v1/admin")
        || route.starts_with("/v1/display")
        || route.starts_with("/v1/televisions");

    let mut response = match check_limits(&core, &client, &route) {
        Ok(()) => {
            request.extensions_mut().insert(client);
            next.run(request).await
        }
        Err(error) => error.into_response(),
    };

    core.usage.add(response.status().is_server_error());
    let headers = response.headers_mut();
    headers.insert(super::SERVICE_TIME, HeaderValue::from(core.clock.now()));
    let fixed = [
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::X_FRAME_OPTIONS, "DENY"),
        (header::REFERRER_POLICY, "no-referrer"),
    ];
    for (name, value) in fixed {
        headers.insert(name, HeaderValue::from_static(value));
    }
    // A page of `pages` brings the policy that its style needs.
    headers
        .entry(header::CONTENT_SECURITY_POLICY)
        .or_insert(HeaderValue::from_static("default-src 'none'; frame-ancestors 'none'"));
    if core.config.production {
        let value = HeaderValue::from_static("max-age=31536000; includeSubDomains");
        headers.insert(header::STRICT_TRANSPORT_SECURITY, value);
    }
    if private {
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    } else {
        headers.entry(header::CACHE_CONTROL).or_insert(HeaderValue::from_static("no-cache"));
    }
    info!(
        %method,
        route,
        status = response.status().as_u16(),
        ms = started.elapsed().as_millis() as u64,
        client = truncated(address),
        "request"
    );
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(proxies: &str, networks: &str) -> Config {
        Config::from_lookup(&|name| match name {
            "TRUSTED_PROXIES" => Some(proxies.to_owned()),
            "TRUSTED_PROXY_NETWORKS" => Some(networks.to_owned()),
            _ => None,
        })
        .unwrap()
    }

    #[test]
    fn forwarded_addresses_are_believed_only_from_proxies() {
        let peer: IpAddr = "10.0.0.1".parse().unwrap();
        let mut headers = HeaderMap::new();
        headers.insert(FORWARDED, "1.1.1.1, 81.240.1.2".parse().unwrap());
        let address = |headers: &HeaderMap, proxies: &str, networks: &str| {
            let (address, problem) = client_address(peer, headers, &config(proxies, networks));
            (address.to_string(), problem.is_some())
        };
        let own = |problem| ("10.0.0.1".to_owned(), problem);
        assert_eq!(address(&headers, "0", ""), own(true), "a proxy that nobody declared");
        assert_eq!(address(&headers, "1", ""), ("81.240.1.2".to_owned(), false));
        assert_eq!(address(&headers, "1", "10.0.0.0/24"), ("81.240.1.2".to_owned(), false));
        assert_eq!(address(&headers, "1", "172.30.0.0/24"), own(true), "not the proxy");
        assert_eq!(address(&headers, "2", "10.0.0.1"), ("1.1.1.1".to_owned(), false));
        assert_eq!(address(&headers, "3", ""), own(true));
        assert_eq!(address(&HeaderMap::new(), "1", ""), own(true));
        assert_eq!(address(&HeaderMap::new(), "0", ""), own(false));
    }

    #[test]
    fn addresses_with_a_port() {
        for (text, expected) in [
            ("81.240.1.2:5000", Some("81.240.1.2")),
            ("[2a02::7]:41000", Some("2a02::7")),
            ("[2a02::7]", Some("2a02::7")),
            ("2a02::7", Some("2a02::7")),
            ("unknown", None),
        ] {
            assert_eq!(parse_address(text).map(|a| a.to_string()).as_deref(), expected, "{text}");
        }
    }
}
