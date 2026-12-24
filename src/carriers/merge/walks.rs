//! Walks between stops, all carriers together.

use crate::core::geo::distance;
use crate::timetable::model::*;

/// Interchanges between stops farther apart are not useful on foot.
const TRANSFER_STRAIGHT_METERS: f64 = 350.0;
pub const WALK_DETOUR: f64 = 1.3;
/// Links kept for a stop; the busiest one has 54.
const MOST: usize = 250;

/// Links nearby stops that are served by at least one line.
pub(super) fn add(t: &mut Timetable) {
    let mut served: Vec<u32> =
        (0..t.stops.len() as u32).filter(|&i| !t.stop_uses(i).is_empty()).collect();
    served.sort_unstable_by_key(|&i| t.stops[i as usize].lat);
    let reach = (TRANSFER_STRAIGHT_METERS / 111_195.0 * 1e6) as i32 + 1;
    // A degree of longitude is never shorter than this in the area.
    let across = (TRANSFER_STRAIGHT_METERS / 60_000.0 * 1e6) as i32;
    let mut links: Vec<Vec<Transfer>> = vec![Vec::new(); t.stops.len()];
    for (at, &from) in served.iter().enumerate() {
        let a = t.stops[from as usize];
        for &to in &served[at + 1..] {
            let b = t.stops[to as usize];
            if b.lat - a.lat > reach {
                break;
            }
            if links[from as usize].len() >= MOST {
                break;
            }
            if (b.lon - a.lon).abs() > across || links[to as usize].len() >= MOST {
                continue;
            }
            let straight = distance(a.lat(), a.lon(), b.lat(), b.lon());
            if straight <= TRANSFER_STRAIGHT_METERS {
                let meters = (straight * WALK_DETOUR).round() as u32;
                links[from as usize].push(Transfer { to, meters });
                links[to as usize].push(Transfer { to: from, meters });
            }
        }
    }
    for list in links {
        t.transfers.extend(list);
        t.transfer_ends.push(t.transfers.len() as u32);
    }
}
