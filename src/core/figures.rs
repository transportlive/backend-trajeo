//! Counts and shares as they are published: rounded, and silent on small groups.
//! A figure that is exact can describe a single person.

/// Groups under this are not published.
pub const MINIMUM: u64 = 5;

/// Shares of fewer passages are published by steps of 5 %, the others of 1 %, and
/// of 0.1 % from ten times as many.
const LARGE: u64 = 100;

/// The nearest multiple of five; `None` under five, zero included.
pub fn count(value: u64) -> Option<u64> {
    (value >= MINIMUM).then(|| (value + 2) / 5 * 5)
}

pub fn share(value: f64, sample: u64) -> f64 {
    let steps = match sample {
        0..LARGE => 20.0,
        LARGE..1_000 => 100.0,
        _ => 1_000.0,
    };
    (value * steps).round() / steps
}
