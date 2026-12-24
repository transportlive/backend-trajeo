//! How far the vehicles of each line are from their timetable at the moment.
//!
//! The first bus to catch may be one that is hours late, so the search has to look
//! back that far. Most lines have no such bus: knowing it spares most of the trips
//! that a search looks at, and changes no result.

use crate::modules::vehicles::model::LiveState;

/// A vehicle further away than this from its timetable is not proposed.
const MAX_LATE: i32 = 10_800;
const MAX_EARLY: i32 = 1_800;

/// Largest delay and largest advance of each pattern, in seconds.
pub struct Margins(Vec<(u16, u16)>);

impl Margins {
    pub fn of_state(state: &LiveState) -> Self {
        let t = &state.timetable;
        let mut margins = vec![(0u16, 0u16); t.patterns.len()];
        let mut add = |trip: u32, delay: i32| {
            let pattern = t.trips[trip as usize].pattern;
            let (late, early) = &mut margins[pattern as usize];
            *late = (*late).max(delay.clamp(0, MAX_LATE) as u16);
            *early = (*early).max((-delay.max(-MAX_EARLY)).max(0) as u16);
        };
        for ((trip, _), index) in &state.by_trip {
            add(*trip, state.vehicles[*index as usize].delay.unwrap_or(0));
        }
        for ((trip, _), known) in state.trips.iter() {
            known.observations.iter().for_each(|k| add(*trip, k.delay));
        }
        Self(margins)
    }

    /// Delay, then advance.
    pub fn of(&self, pattern: u32) -> (i32, i32) {
        let (late, early) = self.0[pattern as usize];
        (late.into(), early.into())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::carriers::model::{Observation, RawTripUpdate};
    use crate::core::time::service_origin;
    use crate::modules::vehicles::engine::Engine;
    use crate::testing::{DAY, carriers, line_timetable};

    fn margins_with(delays: &[i32]) -> Vec<(u16, u16)> {
        let now = service_origin(DAY) + 8 * 3_600;
        let timetable = Arc::new(line_timetable());
        let update = RawTripUpdate {
            trip_id: "tec:1-A".into(),
            day: DAY,
            observations: (1..)
                .zip(delays)
                .map(|(sequence, &delay)| Observation { sequence, delay, time: now })
                .collect(),
            ..RawTripUpdate::default()
        };
        let mut engine = Engine::new(timetable, Arc::default(), &carriers());
        engine.set_updates("tec", now, vec![update]);
        Margins::of_state(&engine.refresh(now)).0
    }

    #[test]
    fn a_line_has_the_margins_of_its_worst_vehicle() {
        assert!(margins_with(&[]).iter().all(|m| *m == (0, 0)));
        for (delays, expected) in
            [(&[600, -120][..], (600, 120)), (&[50_000, -50_000], (10_800, 1_800))]
        {
            let margins = margins_with(delays);
            assert_eq!(margins.iter().filter(|m| **m == expected).count(), 1, "{margins:?}");
            assert_eq!(margins.iter().filter(|m| **m != (0, 0)).count(), 1, "the others are free");
        }
    }
}
