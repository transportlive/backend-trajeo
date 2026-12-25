//! Token buckets per client address and per account, in memory.
//!
//! Each rule has its own bounded table, so that a flood on one rule never
//! touches the others. A full table never forgets a client who is being limited:
//! newcomers then share a few common buckets until there is room again.

use std::collections::HashMap;
use std::hash::{BuildHasher, RandomState};
use std::net::IpAddr;
use std::sync::{Mutex, MutexGuard};
use std::time::Instant;

/// What is limited: `burst` requests at once, then `per_minute`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rule {
    /// Any request.
    General,
    /// Any request from one IPv6 site (/48), which holds 65 536 networks.
    Site,
    /// Any request for a page of the site: the web server asks for all its visitors,
    /// from one address. The proxy in front limits each of them.
    Pages,
    Search,
    /// Next departures: a screen asks again for each of its stops.
    Departures,
    /// Address search, one request per typed letter.
    Geocode,
    Plan,
    History,
    /// Statistics of a zone, asked for alone or by a dashboard, per address.
    Zone,
    /// Statistics of the network and of its lines.
    Statistics,
    /// Dashboards, per account, then per address.
    Dashboard,
    DashboardNetwork,
    /// Sign-in and sign-up, per address.
    Credentials,
    /// Sign-in attempts on one account from one site.
    Account,
    /// Failed sign-ins on one account, from anywhere. Beyond, new devices wait.
    AccountTotal,
    /// Sign-in attempts on one account from a device that knows it.
    KnownDevice,
    /// Password checks of a signed-in user.
    Password,
    /// The same from anywhere.
    PasswordTotal,
    /// Attempts to use an email that already has an account, per address.
    TakenEmail,
    Refresh,
    /// Reports by one rider, then by everyone behind one address.
    Report,
    ReportNetwork,
    Photo,
    PhotoNetwork,
    Notice,
    /// Requests to take part in the project, per address, then for everybody.
    Contribution,
    /// The same for a block of neighbours, see `truncated`.
    ContributionBlock,
    ContributionTotal,
    /// Requests of an administration, per account, then per address.
    AdministrationRequest,
    AdministrationRequestNetwork,
    /// Changes and previews of boards, per account.
    Boards,
    /// Screens with the same link: behind one address, then everywhere.
    Display,
    DisplayTotal,
    Download,
    /// Bytes of socket snapshots sent to one address.
    Snapshot,
}

const RULES: usize = Rule::Snapshot as usize + 1;

impl Rule {
    fn limits(self) -> (f64, f64) {
        match self {
            Self::General => (120.0, 300.0),
            Self::Site => (3_000.0, 9_000.0),
            Self::Pages => (600.0, 1_800.0),
            Self::Search | Self::Geocode => (30.0, 120.0),
            Self::Departures => (60.0, 150.0),
            Self::Plan => (10.0, 30.0),
            Self::Zone => (30.0, 40.0),
            Self::Statistics => (60.0, 120.0),
            Self::Dashboard => (10.0, 20.0),
            Self::DashboardNetwork => (60.0, 120.0),
            Self::History => (20.0, 60.0),
            Self::Credentials => (20.0, 10.0),
            Self::Account | Self::Password => (5.0, 1.0),
            Self::AccountTotal => (100.0, 1.0),
            Self::PasswordTotal => (20.0, 0.2),
            Self::KnownDevice => (10.0, 2.0),
            Self::TakenEmail => (5.0, 0.1),
            Self::Refresh => (60.0, 60.0),
            Self::Report => (6.0, 1.0),
            Self::ReportNetwork => (60.0, 60.0),
            Self::Photo => (5.0, 0.5),
            Self::PhotoNetwork => (20.0, 5.0),
            Self::Notice => (5.0, 0.5),
            Self::Contribution => (3.0, 0.05),
            Self::ContributionBlock => (4.0, 4.0 / 60.0),
            Self::ContributionTotal => (30.0, 0.5),
            Self::AdministrationRequest => (3.0, 0.02),
            Self::AdministrationRequestNetwork => (5.0, 0.05),
            Self::Boards => (30.0, 30.0),
            Self::Display => (60.0, 120.0),
            Self::DisplayTotal => (1_200.0, 2_400.0),
            Self::Download => (10.0, 5.0),
            Self::Snapshot => (16e6, 60e6),
        }
    }
}

#[derive(Clone, Copy)]
struct Bucket {
    tokens: f64,
    at: Instant,
}

/// A site (/48) has the limits of this many networks (/64). Families and small
/// offices use one or two of them; whoever uses many holds the whole site.
const SITE_FACTOR: f64 = 4.0;

/// Clients followed one by one, for each rule: sets of a few entries, so that a
/// full table costs no more to use than an empty one. An entry takes 32 bytes.
const SETS: usize = 4_096;
const WAYS: usize = 16;
/// Buckets shared by the clients that found no room, each this much larger.
const SHARED: usize = 1_024;
const SHARED_FACTOR: f64 = 8.0;

#[derive(Default)]
struct Table {
    /// Empty until the first request.
    sets: Vec<Vec<(u64, Bucket)>>,
    shared: Vec<Option<Bucket>>,
}

impl Table {
    /// Bucket of a client, with its size and speed. In a full set, a newcomer
    /// takes the place of the client who has used least, but never of one who
    /// has used more than half of his allowance: a flood of addresses neither
    /// frees who is being limited nor shuts the door to the others.
    fn bucket(&mut self, key: u64, burst: f64, rate: f64, now: Instant) -> (&mut Bucket, f64, f64) {
        self.sets.resize_with(SETS, Vec::new);
        let left = |b: &Bucket| b.tokens + now.saturating_duration_since(b.at).as_secs_f64() * rate;
        let new = Bucket { tokens: burst, at: now };
        let set = &mut self.sets[(key >> 32) as usize % SETS];
        let place = match set.iter().position(|(k, _)| *k == key) {
            Some(place) => Some(place),
            None if set.len() < WAYS => {
                set.push((key, new));
                Some(set.len() - 1)
            }
            None => {
                let least = (0..WAYS).max_by(|a, b| left(&set[*a].1).total_cmp(&left(&set[*b].1)));
                let least = least.filter(|at| left(&set[*at].1) >= burst / 2.0);
                if let Some(at) = least {
                    set[at] = (key, new);
                }
                least
            }
        };
        let (bucket, burst, rate) = match place {
            Some(place) => (&mut set[place].1, burst, rate),
            None => {
                self.shared.resize(SHARED, None);
                let (burst, rate) = (burst * SHARED_FACTOR, rate * SHARED_FACTOR);
                let slot = &mut self.shared[key as usize % SHARED];
                (slot.get_or_insert(Bucket { tokens: burst, at: now }), burst, rate)
            }
        };
        let elapsed = now.saturating_duration_since(bucket.at).as_secs_f64();
        bucket.tokens = (bucket.tokens + elapsed * rate).min(burst);
        bucket.at = now;
        (bucket, burst, rate)
    }

    /// Forgets the clients whose bucket is full again: it says nothing more.
    fn sweep(&mut self, burst: f64, rate: f64, now: Instant) {
        for set in &mut self.sets {
            set.retain(|(_, b)| {
                b.tokens + now.saturating_duration_since(b.at).as_secs_f64() * rate < burst
            });
            set.shrink_to_fit();
        }
        if self.len() == 0 {
            *self = Self::default();
        } else if self.sets.iter().all(|set| set.len() < WAYS) {
            self.shared = Vec::new();
        }
    }

    fn len(&self) -> usize {
        self.sets.iter().map(Vec::len).sum()
    }
}

pub struct Limiter {
    /// Keys are hashed with a random seed: addresses are not kept in clear.
    seed: RandomState,
    tables: [Mutex<Table>; RULES],
    factor: f64,
}

impl Limiter {
    pub fn new(factor: f64) -> Self {
        Self { seed: RandomState::new(), tables: std::array::from_fn(|_| Mutex::default()), factor }
    }

    fn limits(&self, rule: Rule) -> (f64, f64) {
        let (burst, per_minute) = rule.limits();
        (burst * self.factor, per_minute * self.factor / 60.0)
    }

    fn table(&self, rule: Rule) -> MutexGuard<'_, Table> {
        self.tables[rule as usize].lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Takes one token. `Err` holds the seconds to wait.
    pub fn check(&self, rule: Rule, key: &str) -> Result<(), u64> {
        self.take_at(rule, key, 1.0, 1.0, Instant::now())
    }

    /// Is something left? Takes nothing.
    pub fn ready(&self, rule: Rule, key: &str) -> Result<(), u64> {
        self.take_at(rule, key, 1.0, 0.0, Instant::now())
    }

    /// Takes tokens after the fact; the bucket may go below zero.
    pub fn charge(&self, rule: Rule, key: &str, cost: f64) {
        let _ = self.take_at(rule, key, f64::NEG_INFINITY, cost, Instant::now());
    }

    /// The same for a whole site, which has a wider allowance: a request there
    /// takes less of the same bucket.
    pub fn check_site(&self, rule: Rule, site: &str) -> Result<(), u64> {
        self.take_at(rule, &site_key(site), 1.0 / SITE_FACTOR, 1.0 / SITE_FACTOR, Instant::now())
    }

    pub fn ready_site(&self, rule: Rule, site: &str) -> Result<(), u64> {
        self.take_at(rule, &site_key(site), 1.0 / SITE_FACTOR, 0.0, Instant::now())
    }

    pub fn charge_site(&self, rule: Rule, site: &str, cost: f64) {
        self.charge(rule, &site_key(site), cost / SITE_FACTOR);
    }

    /// Gives one token back.
    pub fn refund(&self, rule: Rule, key: &str) {
        self.charge(rule, key, -1.0);
    }

    fn take_at(
        &self,
        rule: Rule,
        key: &str,
        needed: f64,
        cost: f64,
        now: Instant,
    ) -> Result<(), u64> {
        let (burst, rate) = self.limits(rule);
        let key = self.seed.hash_one(key);
        let mut table = self.table(rule);
        let (bucket, burst, rate) = table.bucket(key, burst, rate, now);
        if bucket.tokens >= needed {
            bucket.tokens = (bucket.tokens - cost).min(burst);
            Ok(())
        } else {
            Err(((needed - bucket.tokens) / rate).ceil() as u64)
        }
    }

    /// Forgets idle clients.
    pub fn purge(&self) {
        let now = Instant::now();
        for (index, table) in self.tables.iter().enumerate() {
            let mut table = table.lock().unwrap_or_else(|e| e.into_inner());
            let Some(rule) = ALL.get(index) else { continue };
            let (burst, rate) = self.limits(*rule);
            table.sweep(burst, rate, now);
        }
    }
}

fn site_key(site: &str) -> String {
    format!("site {site}")
}

/// Every rule, in the order of the declaration.
const ALL: [Rule; RULES] = [
    Rule::General,
    Rule::Site,
    Rule::Pages,
    Rule::Search,
    Rule::Departures,
    Rule::Geocode,
    Rule::Plan,
    Rule::History,
    Rule::Zone,
    Rule::Statistics,
    Rule::Dashboard,
    Rule::DashboardNetwork,
    Rule::Credentials,
    Rule::Account,
    Rule::AccountTotal,
    Rule::KnownDevice,
    Rule::Password,
    Rule::PasswordTotal,
    Rule::TakenEmail,
    Rule::Refresh,
    Rule::Report,
    Rule::ReportNetwork,
    Rule::Photo,
    Rule::PhotoNetwork,
    Rule::Notice,
    Rule::Contribution,
    Rule::ContributionBlock,
    Rule::ContributionTotal,
    Rule::AdministrationRequest,
    Rule::AdministrationRequestNetwork,
    Rule::Boards,
    Rule::Display,
    Rule::DisplayTotal,
    Rule::Download,
    Rule::Snapshot,
];

/// Address used as a key: an IPv6 customer holds a whole /64.
pub fn network(address: IpAddr) -> String {
    match address.to_canonical() {
        IpAddr::V4(v4) => v4.to_string(),
        IpAddr::V6(v6) => {
            let s = v6.segments();
            format!("{:x}:{:x}:{:x}:{:x}::", s[0], s[1], s[2], s[3])
        }
    }
}

/// The IPv6 /48 of an address, the most that one customer usually gets. An
/// IPv4 address stands for itself.
pub fn site(address: IpAddr) -> String {
    match address.to_canonical() {
        IpAddr::V4(v4) => v4.to_string(),
        IpAddr::V6(v6) => {
            let s = v6.segments();
            format!("{:x}:{:x}:{:x}::", s[0], s[1], s[2])
        }
    }
}

/// Block of neighbours: /24 or /48. Also the shortened address of the logs.
pub fn truncated(address: IpAddr) -> String {
    match address.to_canonical() {
        IpAddr::V4(v4) => {
            let [a, b, c, _] = v4.octets();
            format!("{a}.{b}.{c}.0")
        }
        v6 @ IpAddr::V6(_) => site(v6),
    }
}

/// Open connections or sockets per address.
#[derive(Default)]
pub struct SocketCount(Mutex<HashMap<String, usize>>);

impl SocketCount {
    pub fn enter(&self, key: &str, limit: usize) -> bool {
        let mut counts = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if counts.get(key).is_some_and(|count| *count >= limit) || limit == 0 {
            return false;
        }
        *counts.entry(key.to_owned()).or_default() += 1;
        true
    }

    pub fn leave(&self, key: &str) {
        let mut counts = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(count) = counts.get_mut(key) {
            *count -= 1;
            if *count == 0 {
                counts.remove(key);
            }
        }
    }
}

#[cfg(test)]
mod tests {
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
}
