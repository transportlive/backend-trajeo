//! Reads the feeds of the operator.

use anyhow::{Result, bail};

use super::model::NAMING;
use crate::carriers::gtfs_rt;
use crate::carriers::model::{FeedKind, Realtime};

pub struct SncbFeeds;

pub fn decode(kind: FeedKind, bytes: &[u8]) -> Result<Realtime> {
    Ok(match kind {
        FeedKind::TripUpdates => {
            Realtime::TripUpdates(gtfs_rt::trip_updates(bytes, &NAMING, true)?)
        }
        FeedKind::Alerts => Realtime::Alerts(gtfs_rt::alerts(bytes, &NAMING)?),
        FeedKind::Positions | FeedKind::WaitingTimes => bail!("not published"),
    })
}
