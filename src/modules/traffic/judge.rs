//! From the passages of the last minutes to a state for each section.

use super::model::{Pass, Reference, State, Verdict};
use super::references::References;

/// Passages older than this say nothing of now.
pub const WINDOW_SECONDS: i64 = 1_200;
/// Different trips that must agree.
pub const LEAST_TRIPS: usize = 3;
/// Among the last ones: on a busy section, they tell sooner that it changed.
const LAST_TRIPS: usize = 4;
/// Times slower than normal from which a trip counts as slowed, then as jammed.
pub const SLOW: f32 = 1.5;
pub const JAMMED: f32 = 2.2;
/// The planned time holds the stops and some margin; ours does not. Median of the
/// recordings of 2026-12-24.
pub const PLAN_FACTOR: f32 = 0.83;

/// The last passage of each trip on each section, the most recent first.
fn latest(passes: &mut Vec<Pass>) {
    passes.sort_unstable_by_key(|p| (p.section, p.trip, std::cmp::Reverse(p.time)));
    passes.dedup_by_key(|p| (p.section, p.trip));
    passes.sort_unstable_by_key(|p| (p.section, std::cmp::Reverse(p.time)));
}

fn verdict(passes: &[Pass], usual: Option<f64>, now: i64) -> Option<Verdict> {
    let passes = &passes[..passes.len().min(LAST_TRIPS)];
    let normal = |p: &Pass| usual.map_or(p.planned * PLAN_FACTOR, |u| u as f32);
    let mut ratios: Vec<f32> = passes.iter().map(|p| p.pace / normal(p).max(0.01)).collect();
    ratios.sort_unstable_by(f32::total_cmp);
    let from = |least: f32| ratios.iter().filter(|r| **r >= least).count();
    let all = ratios.len();
    let (slow, jammed) = (from(SLOW), from(JAMMED));
    let state = if jammed >= LEAST_TRIPS {
        State::Jammed
    } else if slow >= LEAST_TRIPS {
        State::Slow
    } else if all - slow >= LEAST_TRIPS {
        State::Free
    } else {
        return None;
    };
    let oldest = passes.iter().map(|p| now - p.time).max().unwrap_or(0);
    // An eighth of a vehicle more or less has no meaning: halves are enough.
    let median = ratios[all / 2];
    Some(Verdict {
        section: passes[0].section,
        state,
        trips: all as u8,
        halves: (median * 2.0).round().clamp(2.0, 8.0) as u8,
        minutes: (oldest as f64 / 60.0).ceil() as u8,
        reference: if usual.is_some() { Reference::Usual } else { Reference::Timetable },
    })
}

/// `recent`: the sections that were left; `waiting`: those that are not yet.
pub fn judge(
    recent: impl Iterator<Item = Pass>,
    waiting: &[Pass],
    references: &References,
    hour: usize,
    now: i64,
) -> Vec<Verdict> {
    let usual = |section| references.usual(section, hour);
    // A bus on its way took at least this long: that tells a queue, never a free road.
    let slowed = waiting.iter().filter(|p| {
        let normal = usual(p.section).map_or(p.planned * PLAN_FACTOR, |u| u as f32);
        p.pace >= normal * SLOW
    });
    let is_recent = |p: &Pass| (0..=WINDOW_SECONDS).contains(&(now - p.time));
    let mut passes: Vec<Pass> = recent.chain(slowed.copied()).filter(is_recent).collect();
    latest(&mut passes);
    let groups = passes.chunk_by(|a, b| a.section == b.section);
    groups
        .filter(|passes| passes.len() >= LEAST_TRIPS)
        .filter_map(|passes| verdict(passes, usual(passes[0].section), now))
        .collect()
}
