use std::time::Duration;

use super::*;

fn check_at(limiter: &Limiter, rule: Rule, key: &str, now: Instant) -> Result<(), u64> {
    limiter.take_at(rule, key, 1.0, 1.0, now)
}

#[test]
fn burst_then_refill() {
    let limiter = Limiter::new(1.0);
    let start = Instant::now();
    for _ in 0..5 {
        assert!(check_at(&limiter, Rule::Account, "a", start).is_ok());
    }
    assert_eq!(check_at(&limiter, Rule::Account, "a", start), Err(60));
    assert!(check_at(&limiter, Rule::Account, "b", start).is_ok(), "keys are independent");
    assert!(check_at(&limiter, Rule::Plan, "a", start).is_ok(), "rules too");
    let later = start + Duration::from_secs(61);
    assert!(check_at(&limiter, Rule::Account, "a", later).is_ok());
}

#[test]
fn rules_are_listed_in_order() {
    assert!(ALL.iter().enumerate().all(|(index, rule)| *rule as usize == index));
}

#[test]
fn a_refund_never_exceeds_the_burst() {
    let limiter = Limiter::new(1.0);
    for _ in 0..50 {
        limiter.refund(Rule::Account, "a");
    }
    assert_eq!((0..50).filter(|_| limiter.check(Rule::Account, "a").is_ok()).count(), 5);
    limiter.charge(Rule::Snapshot, "a", 17e6);
    assert!(limiter.ready(Rule::Snapshot, "a").is_err());
    assert!(limiter.ready(Rule::Snapshot, "b").is_ok());
}

#[test]
fn a_full_table_is_bounded_and_keeps_its_limits() {
    let limiter = Limiter::new(1.0);
    let start = Instant::now();
    while check_at(&limiter, Rule::Account, "victim", start).is_ok() {}
    for i in 0..300_000 {
        let _ = check_at(&limiter, Rule::Account, &i.to_string(), start);
    }
    assert_eq!(limiter.table(Rule::Account).len(), SETS * WAYS);
    assert!(check_at(&limiter, Rule::Account, "victim", start).is_err(), "still limited");
    // Clients who have all used most of their allowance keep their place:
    // the next ones share a budget instead of being free.
    for i in 300_000..420_000 {
        for _ in 0..4 {
            let _ = check_at(&limiter, Rule::Account, &i.to_string(), start);
        }
    }
    let accepted = (0..200_000)
        .filter(|i| check_at(&limiter, Rule::Account, &format!("late {i}"), start).is_ok())
        .count();
    assert!(accepted <= SETS + SHARED * 5 * SHARED_FACTOR as usize, "{accepted}");
    // Idle clients are forgotten.
    let mut table = limiter.table(Rule::Account);
    table.sweep(5.0, 1.0 / 60.0, start + Duration::from_secs(600));
    assert_eq!((table.len(), table.shared.len()), (0, 0));
}

#[test]
fn a_site_has_four_times_the_allowance() {
    let limiter = Limiter::new(1.0);
    let taken = (0..100).filter(|_| limiter.check_site(Rule::Zone, "s").is_ok()).count();
    assert_eq!(taken, 100);
    assert_eq!((0..100).filter(|_| limiter.check_site(Rule::Zone, "s").is_ok()).count(), 20);
    assert!(limiter.check(Rule::Zone, "s").is_ok(), "not the bucket of an address");
}

/// F12: a flood of addresses leaves room for the others.
#[test]
fn a_full_table_still_welcomes_newcomers() {
    let limiter = Limiter::new(1.0);
    let start = Instant::now();
    for i in 0..600_000 {
        let _ = check_at(&limiter, Rule::Account, &i.to_string(), start);
    }
    let refused = (0..2_000)
        .filter(|i| check_at(&limiter, Rule::Account, &format!("new {i}"), start).is_err())
        .count();
    assert_eq!(refused, 0);
}

#[test]
fn addresses() {
    let v6: IpAddr = "2a02:a03f:1234:5678:9abc::1".parse().unwrap();
    assert_eq!(network(v6), "2a02:a03f:1234:5678::");
    assert_eq!(site(v6), "2a02:a03f:1234::");
    assert_eq!(truncated(v6), "2a02:a03f:1234::");
    assert_eq!(truncated("::ffff:81.240.10.77".parse().unwrap()), "81.240.10.0");
    assert_eq!(site("81.240.10.77".parse().unwrap()), "81.240.10.77");
}

#[test]
fn socket_count() {
    let sockets = SocketCount::default();
    assert!(sockets.enter("a", 1) && !sockets.enter("a", 1));
    sockets.leave("a");
    assert!(sockets.enter("a", 1));
}
