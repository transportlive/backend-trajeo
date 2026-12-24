//! Reads the feeds of the operator.

use anyhow::{Result, bail};

use super::model::{AREAS, NAMING};
use crate::carriers::gtfs_rt;
use crate::carriers::model::{FeedKind, Realtime};

pub struct TecFeeds;

pub fn decode(kind: FeedKind, bytes: &[u8]) -> Result<Realtime> {
    Ok(match kind {
        FeedKind::Positions => Realtime::Positions(gtfs_rt::vehicles(bytes, &NAMING)?),
        FeedKind::TripUpdates => {
            Realtime::TripUpdates(gtfs_rt::trip_updates(bytes, &NAMING, false)?)
        }
        FeedKind::Alerts => Realtime::Alerts(gtfs_rt::alerts(bytes, &NAMING)?),
        FeedKind::WaitingTimes => bail!("not published"),
    })
}

pub fn area(route: &str) -> Option<&'static str> {
    let letter = route.chars().next()?;
    AREAS.iter().find(|(first, _)| *first == letter).map(|(_, name)| *name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn areas_come_from_the_first_letter() {
        assert_eq!(area("N2010-21947"), Some("Namur"));
        assert_eq!(area("X9010-23649"), Some("Luxembourg"));
        assert_eq!((area("Z1"), area("")), (None, None));
    }
}
