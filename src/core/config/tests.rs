use super::*;

fn config(pairs: &[(&str, &str)]) -> Result<Config> {
    Config::from_lookup(&|name| {
        pairs.iter().find(|(n, _)| *n == name).map(|(_, v)| (*v).to_owned())
    })
}

#[test]
fn a_wrong_web_origin_is_refused() {
    let origins = |text| config(&[("CORS_ORIGINS", text)]).map(|c| c.cors_origins);
    assert_eq!(origins("https://a.example, http://localhost:8081").unwrap().len(), 2);
    for wrong in ["a.example", "https://", "https://a.example/", "*", "https://a\u{7f}.be"] {
        assert!(origins(wrong).is_err(), "{wrong}");
    }
}

#[test]
fn defaults_are_safe() {
    let c = config(&[]).unwrap();
    assert_eq!((c.feed_mode, c.push_mode), (FeedMode::Replay, PushMode::Log));
    assert!(!c.photos_enabled && c.cors_origins.is_empty());
    assert_eq!(c.history_film, Film::None, "recorded positions are not public");
    assert!(c.jwt_secret.0.len() >= 32);
}

#[test]
fn production_requires_a_secret_and_no_key() {
    let long = crate::core::random::random_token();
    let (key, secret) = (("BMC_PARTNER_KEY", "k"), ("JWT_SECRET", long.as_str()));
    let with = |pairs: &[(&'static str, &str)]| {
        let base = [("APP_ENV", "production"), ("TRUSTED_PROXIES", "0")];
        config(&[pairs, &base[..]].concat())
    };
    assert!(with(&[]).is_err());
    assert_eq!(with(&[secret]).unwrap().daily_requests, 95, "without a key");
    assert!(with(&[key]).is_err());
    assert!(with(&[key, ("JWT_SECRET", "short")]).is_err());
    assert!(with(&[key, secret]).is_ok());
    assert!(with(&[key, secret, ("PUSH_MODE", "expo")]).is_err());
    assert!(with(&[key, secret, ("TRUSTED_PROXIES", "1")]).is_err(), "which addresses?");
}

#[test]
fn the_pace_of_the_feeds_is_a_setting() {
    let live = |v| config(&[("LIVE_REFRESH_SECONDS", v)]).map(|c| c.refresh.live);
    assert_eq!((live("").unwrap(), live("1").unwrap(), live("20").unwrap()), (5, 1, 20));
    assert!(["0", "-1", "0.5", "301", "x"].into_iter().all(|v| live(v).is_err()));
    let feeds = |v| config(&[("FEED_REFRESH_SECONDS", v)]).map(|c| c.refresh.feeds);
    let one = |a: &str, b: &str, c| (a.to_owned(), b.to_owned(), c);
    let expected = vec![one("tec", "tripUpdates", 30), one("stib", "alerts", 600)];
    assert_eq!(feeds("tec:tripUpdates=30, stib:alerts=600").unwrap(), expected);
    assert!(["tec=3", "tec:alerts", "tec:alerts=0", "a:b=9999"].iter().all(|v| feeds(v).is_err()));
}

#[test]
fn networks() {
    let network: Network = "172.30.0.0/24".parse().unwrap();
    assert!(network.contains("172.30.0.9".parse().unwrap()));
    assert!(network.contains("::ffff:172.30.0.9".parse().unwrap()));
    assert!(!network.contains("172.30.1.9".parse().unwrap()));
    let v6: Network = "fd00::/8".parse().unwrap();
    assert!(v6.contains("fd12::1".parse().unwrap()) && !v6.contains("fe80::1".parse().unwrap()));
    assert!("10.0.0.1".parse::<Network>().unwrap().contains("10.0.0.1".parse().unwrap()));
    for bad in ["10.0.0.0/33", "0.0.0.0/0", "10.0.0/8", "proxy"] {
        assert!(bad.parse::<Network>().is_err(), "{bad}");
    }
}

#[test]
fn production_refuses_weak_or_ambiguous_settings() {
    let secret = crate::core::random::random_token();
    let good = [
        ("APP_ENV", "production"),
        ("FEED_MODE", "live"),
        ("BMC_PARTNER_KEY", "k"),
        ("JWT_SECRET", secret.as_str()),
        ("TRUSTED_PROXIES", "1"),
        ("TRUSTED_PROXY_NETWORKS", "172.30.0.0/24"),
    ];
    let with = |name: &'static str, value: &'static str| {
        let mut pairs: Vec<(&str, &str)> = good.into_iter().filter(|(n, _)| *n != name).collect();
        pairs.push((name, value));
        config(&pairs)
    };
    config(&good).unwrap();
    for (name, value) in [
        ("TRUSTED_PROXIES", ""),
        ("UPSTREAM_URL", "http://api.example.org"),
        ("PUSH_URL", "http://push.example.org"),
        ("JWT_SECRET", "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx"),
        ("JWT_SECRET", "abcdabcdabcdabcdabcdabcdabcdabcdabcd"),
    ] {
        assert!(with(name, value).is_err(), "{name}={value}");
    }
}

#[test]
fn the_key_is_optional_and_stays_hidden() {
    assert_eq!(config(&[("FEED_MODE", "live")]).unwrap().daily_requests, 95);
    let set = [("FEED_MODE", "live"), ("DAILY_REQUESTS", "40")];
    assert_eq!(config(&set).unwrap().daily_requests, 40);
    let c = config(&[("FEED_MODE", "live"), ("BMC_PARTNER_KEY", "hidden-key")]).unwrap();
    assert!(!format!("{c:?}").contains("hidden-key"));
    assert_eq!(c.daily_requests, 11_500);
    let error = config(&[("BMC_PARTNER_KEY", "hidden\nkey")]).unwrap_err();
    assert!(!format!("{error:#}").contains("hidden"));
    assert!(config(&[("FEED_MODE", "other")]).is_err());
    assert!(config(&[("HISTORY_DAYS", "abc")]).is_err());
}
