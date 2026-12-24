//! Who looks at a carrier, and how often its feeds are read. Shared by the poller,
//! which goes faster for eyes, and by the answers, which say the pace.

use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, Ordering::Relaxed};

use tokio::sync::Notify;

use super::Registry;
use super::model::FeedKind;
use super::selection::Selection;

/// Somebody still looks this many seconds after the last sign. A socket gives one
/// with each frame, at most 18 seconds apart.
const WATCHED_SECONDS: i64 = 60;

pub struct Beat {
    carrier: &'static str,
    seen: AtomicI64,
    /// Wakes the poller: the first look must not wait for a slow turn.
    pub(super) woken: Notify,
    /// Seconds between two readings, by kind of feed. Zero = not read at
    /// present, `MAX` = nothing decided yet.
    periods: [AtomicU32; 4],
}

impl Beat {
    pub fn is_watched(&self, now: i64) -> bool {
        (0..WATCHED_SECONDS).contains(&(now - self.seen.load(Relaxed)))
    }

    fn see(&self, now: i64) {
        let was_watched = self.is_watched(now);
        self.seen.store(now, Relaxed);
        if !was_watched {
            self.woken.notify_one();
        }
    }

    /// Tells whether it is another one than before.
    pub(super) fn set_period(&self, kind: FeedKind, seconds: Option<f64>) -> bool {
        let seconds = seconds.map_or(0, |s| s.round().max(1.0) as u32);
        self.periods[kind as usize].swap(seconds, Relaxed) != seconds
    }

    pub fn period(&self, kind: FeedKind) -> Option<u32> {
        Some(self.periods[kind as usize].load(Relaxed)).filter(|s| (1..u32::MAX).contains(s))
    }
}

pub struct Pulse {
    beats: Vec<Beat>,
    /// The allowance is too small to read the feeds when nobody looks.
    on_demand: AtomicBool,
}

impl Pulse {
    pub fn new(carriers: &Registry) -> Self {
        let beat = |carrier| Beat {
            carrier,
            seen: AtomicI64::new(i64::MIN / 2),
            woken: Notify::new(),
            periods: [const { AtomicU32::new(u32::MAX) }; 4],
        };
        let beats = carriers.iter().map(|c| beat(c.profile().id)).collect();
        Self { beats, on_demand: AtomicBool::new(false) }
    }

    pub fn of(&self, carrier: &str) -> Option<&Beat> {
        self.beats.iter().find(|b| b.carrier == carrier)
    }

    /// Somebody looks at these carriers now.
    pub fn look(&self, selection: &Selection, now: i64) {
        let looked = self.beats.iter().filter(|b| selection.has_carrier(b.carrier));
        looked.for_each(|b| b.see(now));
    }

    /// Somebody looks at this one.
    pub fn look_at(&self, carrier: &str, now: i64) {
        if let Some(beat) = self.of(carrier) {
            beat.see(now);
        }
    }

    pub(super) fn set_on_demand(&self, on_demand: bool) {
        self.on_demand.store(on_demand, Relaxed);
    }

    pub fn is_on_demand(&self) -> bool {
        self.on_demand.load(Relaxed)
    }
}
