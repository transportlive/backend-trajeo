//! Points, levels and badges. Only confirmed reports count, and they are
//! credited all at once the next morning, without date or place.

use std::collections::{HashMap, HashSet};

use crate::modules::reports::model::{Credit, Progress, Report};

const POINTS: i64 = 5;
const REWARDED_PER_DAY: i64 = 4;
/// Two reports agree when they are this close in time.
const AGREEMENT_SECONDS: i64 = 600;
const TRUST_GAIN: f64 = 0.05;
/// The most that a user can lose in one service day, whatever the number of
/// contradictions.
const TRUST_LOSS: f64 = -0.2;
/// Nobody can be silenced by the reports of others.
pub const TRUST_FLOOR: f64 = 0.3;
/// Settlement hour, local time.
pub const SETTLEMENT_HOUR: u32 = 6;

const LEVELS: [(&str, i64); 5] =
    [("passenger", 0), ("regular", 40), ("landmark", 150), ("connector", 400), ("lookout", 1_000)];

/// Current level and the points needed for the next one.
pub fn level(points: i64) -> (&'static str, Option<i64>) {
    let reached = LEVELS.iter().rposition(|(_, needed)| points >= *needed).unwrap_or(0);
    (LEVELS[reached].0, LEVELS.get(reached + 1).map(|l| l.1))
}

/// Badges computed by the server. Discovery badges stay on the device.
pub fn badges(progress: &Progress, photos: usize, models: usize) -> Vec<&'static str> {
    [
        ("first_help", progress.confirmed >= 1),
        ("second_voice", progress.seconded >= 10),
        ("seats_left", progress.seats >= 10),
        ("portraitist", photos >= 5),
        ("family_album", models >= 3),
    ]
    .into_iter()
    .filter_map(|(key, earned)| earned.then_some(key))
    .collect()
}

fn pair(a: &str, b: &str) -> (String, String) {
    if a < b { (a.into(), b.into()) } else { (b.into(), a.into()) }
}

/// Witnesses that are independent of each other: established accounts, where
/// those that recently confirmed each other count as one.
fn independent<'a>(
    witnesses: impl Iterator<Item = &'a Report>,
    established: &HashSet<String>,
    recent: &HashSet<(String, String)>,
) -> usize {
    let mut kept: Vec<&str> = Vec::new();
    for witness in witnesses.filter(|w| established.contains(&w.user_id)) {
        if !kept.iter().any(|k| recent.contains(&pair(k, &witness.user_id))) {
            kept.push(&witness.user_id);
        }
    }
    kept.len()
}

/// Credits for finished service days. `reports` are sorted by day, trip and
/// time. `recent` lists the pairs of accounts that confirmed each other in the
/// last week: they earn nothing together again. New accounts are not in
/// `established`: they neither lower nor raise the trust of others.
pub fn settle(
    reports: &[Report],
    recent: &[(String, String)],
    established: &HashSet<String>,
) -> (Vec<Credit>, Vec<(String, String)>) {
    let recent: HashSet<(String, String)> = recent.iter().cloned().collect();
    let mut used = recent.clone();
    let mut new_pairs = Vec::new();
    let mut credits: HashMap<String, Credit> = HashMap::new();
    let mut rewarded: HashMap<(String, i32), i64> = HashMap::new();
    let mut punished: HashSet<(String, i32)> = HashSet::new();

    for trip in reports.chunk_by(|a, b| a.day == b.day && a.trip_id == b.trip_id) {
        let mut done = vec![false; trip.len()];
        for (i, first) in trip.iter().enumerate() {
            let near = |other: &Report| {
                other.user_id != first.user_id && (other.at - first.at).abs() <= AGREEMENT_SECONDS
            };
            let witnesses = |agree: bool| {
                let found = trip.iter().filter(|r| near(r) && (r.level == first.level) == agree);
                independent(found, established, &recent)
            };
            let change = match (witnesses(true), witnesses(false)) {
                (0, 2..) if punished.insert((first.user_id.clone(), first.day)) => TRUST_LOSS,
                (1.., _) => TRUST_GAIN,
                _ => 0.0,
            };
            let mut credit = |report: &Report, gain: Progress, change: f64| {
                let entry = credits.entry(report.user_id.clone()).or_insert_with(|| Credit {
                    user_id: report.user_id.clone(),
                    gain: Progress::default(),
                    trust_change: 0.0,
                });
                entry.gain.points += gain.points;
                entry.gain.confirmed += gain.confirmed;
                entry.gain.seconded += gain.seconded;
                entry.gain.seats += gain.seats;
                entry.trust_change += change;
            };
            if change != 0.0 {
                credit(first, Progress::default(), change);
            }
            if done[i] {
                continue;
            }
            // The first later report that agrees and is not from a recent pair.
            // Two new accounts prove nothing to each other.
            let partner = (i + 1..trip.len()).find(|&j| {
                !done[j]
                    && near(&trip[j])
                    && trip[j].level == first.level
                    && [first, &trip[j]].iter().any(|r| established.contains(&r.user_id))
                    && !used.contains(&pair(&first.user_id, &trip[j].user_id))
            });
            let Some(j) = partner else { continue };
            (done[i], done[j]) = (true, true);
            let names = pair(&first.user_id, &trip[j].user_id);
            used.insert(names.clone());
            new_pairs.push(names);
            let seats = i64::from(first.level == 1);
            for (report, confirmed, seconded) in [(first, 1, 0), (&trip[j], 0, 1)] {
                let count = rewarded.entry((report.user_id.clone(), report.day)).or_default();
                *count += 1;
                let points = if *count <= REWARDED_PER_DAY { POINTS } else { 0 };
                let gain = Progress { points, confirmed, seconded, seats, ..Progress::default() };
                credit(report, gain, 0.0);
            }
        }
    }
    (credits.into_values().collect(), new_pairs)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every account is established.
    fn settle_all(
        reports: &[Report],
        recent: &[(String, String)],
    ) -> (Vec<Credit>, Vec<(String, String)>) {
        settle(reports, recent, &reports.iter().map(|r| r.user_id.clone()).collect())
    }

    fn report(user: &str, trip: &str, level: u8, at: i64) -> Report {
        Report { user_id: user.into(), trip_id: trip.into(), day: 1, level, at }
    }

    fn points(credits: &[Credit], user: &str) -> i64 {
        credits.iter().find(|c| c.user_id == user).map_or(0, |c| c.gain.points)
    }

    #[test]
    fn both_riders_earn_the_same_whatever_the_level() {
        for level in 1..=3 {
            let (credits, pairs) =
                settle_all(&[report("a", "t", level, 0), report("b", "t", level, 500)], &[]);
            assert_eq!((points(&credits, "a"), points(&credits, "b")), (5, 5));
            assert_eq!(pairs, vec![("a".to_owned(), "b".to_owned())]);
        }
    }

    #[test]
    fn nothing_without_confirmation() {
        let late = settle_all(&[report("a", "t", 1, 0), report("b", "t", 1, 700)], &[]);
        assert!(late.0.is_empty());
        let other_trip = settle_all(&[report("a", "t", 1, 0), report("b", "u", 1, 10)], &[]);
        assert!(other_trip.0.is_empty());
        let disagree = settle_all(&[report("a", "t", 1, 0), report("b", "t", 3, 10)], &[]);
        assert!(disagree.0.is_empty(), "no penalty for a single disagreement");
    }

    #[test]
    fn the_same_pair_earns_once_a_week() {
        let reports = [
            report("a", "t", 1, 0),
            report("b", "t", 1, 1),
            report("a", "u", 1, 5_000),
            report("b", "u", 1, 5_001),
        ];
        let (credits, _) = settle_all(&reports, &[]);
        assert_eq!(points(&credits, "a"), 5);
        let (credits, _) = settle_all(&reports[..2], &[("a".into(), "b".into())]);
        assert_eq!(points(&credits, "a"), 0);
    }

    #[test]
    fn four_rewards_a_day_at_most() {
        let mut reports = Vec::new();
        for i in 0..6 {
            let trip = format!("t{i}");
            reports.push(report("a", &trip, 2, i * 10_000));
            reports.push(report(&format!("b{i}"), &trip, 2, i * 10_000 + 5));
        }
        let (credits, _) = settle_all(&reports, &[]);
        assert_eq!(points(&credits, "a"), 20);
        let a = credits.iter().find(|c| c.user_id == "a").unwrap();
        assert_eq!(a.gain.confirmed, 6);
    }

    #[test]
    fn repeated_contradiction_lowers_trust() {
        let reports = [report("liar", "t", 3, 0), report("a", "t", 1, 5), report("b", "t", 1, 9)];
        let (credits, _) = settle_all(&reports, &[]);
        let liar = credits.iter().find(|c| c.user_id == "liar").unwrap();
        assert_eq!((liar.trust_change, liar.gain.points), (TRUST_LOSS, 0));
    }

    /// Two accounts contradict an honest rider on five trips of the same day.
    #[test]
    fn an_honest_rider_cannot_be_silenced() {
        let mut reports = Vec::new();
        for i in 0..5 {
            let trip = format!("t{i}");
            reports.push(report("honest", &trip, 1, i * 10_000));
            reports.push(report("fake1", &trip, 3, i * 10_000 + 5));
            reports.push(report("fake2", &trip, 3, i * 10_000 + 9));
        }
        let loss = |credits: &[Credit]| {
            credits.iter().find(|c| c.user_id == "honest").map_or(0.0, |c| c.trust_change)
        };
        assert_eq!(loss(&settle_all(&reports, &[]).0), TRUST_LOSS, "once a day");
        let accomplices = [("fake1".to_owned(), "fake2".to_owned())];
        assert_eq!(loss(&settle_all(&reports, &accomplices).0), 0.0, "one voice together");
        let (credits, pairs) = settle(&reports, &[], &HashSet::from(["honest".to_owned()]));
        assert!(credits.is_empty() && pairs.is_empty(), "new accounts change and earn nothing");
    }

    #[test]
    fn levels_and_badges() {
        assert_eq!(level(0), ("passenger", Some(40)));
        assert_eq!(level(150), ("landmark", Some(400)));
        assert_eq!(level(5_000), ("lookout", None));
        let progress = Progress { points: 0, confirmed: 1, seconded: 10, ..Progress::default() };
        assert_eq!(badges(&progress, 5, 1), ["first_help", "second_voice", "portraitist"]);
    }
}
