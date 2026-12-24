//! The operators: who they are, what they publish and how to read it.
//!
//! To add one: write its folder, then its line in `ALL`. Nothing else names a
//! carrier.

pub mod delijn;
pub mod estimate;
pub mod gtfs_rt;
pub mod merge;
pub mod model;
pub mod polling;
pub mod pulse;
pub mod replay;
pub mod selection;
pub mod sncb;
pub mod stib;
pub mod tec;

use anyhow::{Result, ensure};

use crate::timetable::Timetable;
use crate::timetable::build::Import;
use model::{Context, FeedKind, FeedSpec, Profile, Realtime, TicketInfo};

static ALL: [&dyn Carrier; 4] = [&tec::Tec, &stib::Stib, &delijn::DeLijn, &sncb::Sncb];

/// Ids stored before there were several carriers have no prefix. They are his.
pub const LEGACY: &str = "tec";

/// The id in its current form.
pub fn qualified(id: String) -> String {
    if id.is_empty() || id.contains(':') { id } else { format!("{LEGACY}:{id}") }
}

pub trait Carrier: Sync {
    fn profile(&self) -> &'static Profile;

    /// How to read its timetable archive.
    fn import(&self) -> Import;

    /// What it publishes in real time, and how often we would like to read it.
    fn feeds(&self) -> &'static [FeedSpec];

    /// Reads its feeds. One for the life of the process: it may remember.
    fn decoder(&self) -> Box<dyn Decoder>;

    /// Where its tickets are sold.
    fn tickets(&self) -> TicketInfo;

    /// Short place name that tells apart lines with the same number.
    /// `route` is the id without the prefix.
    fn area(&self, _route: &str) -> Option<&'static str> {
        None
    }
}

pub trait Decoder: Send {
    /// The feed is not trusted: whatever it holds, this must not panic.
    fn decode(&mut self, kind: FeedKind, bytes: &[u8], context: &Context) -> Result<Realtime>;
}

/// The carriers in service.
#[derive(Clone)]
pub struct Registry(Vec<&'static dyn Carrier>);

impl Registry {
    /// All of them, or those of the list.
    pub fn enabled(ids: &[String]) -> Result<Self> {
        for id in ids {
            ensure!(ALL.iter().any(|c| c.profile().id == id), "unknown carrier {id}");
        }
        let wanted = |c: &&dyn Carrier| ids.is_empty() || ids.iter().any(|i| i == c.profile().id);
        Ok(Self(ALL.iter().copied().filter(|c| wanted(c)).collect()))
    }

    /// # Panics
    /// When two carriers have the same id.
    pub fn of(carriers: Vec<&'static dyn Carrier>) -> Self {
        let ids: std::collections::HashSet<_> = carriers.iter().map(|c| c.profile().id).collect();
        assert_eq!(ids.len(), carriers.len(), "two carriers with the same id");
        Self(carriers)
    }

    pub fn iter(&self) -> impl Iterator<Item = &'static dyn Carrier> + '_ {
        self.0.iter().copied()
    }

    pub fn get(&self, id: &str) -> Option<&'static dyn Carrier> {
        self.iter().find(|c| c.profile().id == id)
    }

    /// The carrier of a line, a stop or a trip.
    pub fn owner(&self, id: &str) -> Option<&'static dyn Carrier> {
        self.get(id.split_once(':')?.0)
    }

    /// Place name of a route of the timetable.
    pub fn area(&self, t: &Timetable, route: u32) -> Option<&'static str> {
        let (carrier, local) = t.text(t.routes[route as usize].id).split_once(':')?;
        self.get(carrier)?.area(local)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_ids_get_the_prefix_of_their_carrier() {
        let of = |id: &str| qualified(id.to_owned());
        assert_eq!(of("H2133-24291"), "tec:H2133-24291");
        assert_eq!((of("stib:1").as_str(), of("").as_str()), ("stib:1", ""));
    }

    #[test]
    fn the_registry_is_consistent() {
        let all = Registry::enabled(&[]).unwrap();
        let all = Registry::of(all.0);
        assert!(all.get(LEGACY).is_some());
        for carrier in all.iter() {
            let profile = carrier.profile();
            assert_eq!(profile.id, carrier.import().naming.carrier);
            assert!(profile.id.bytes().all(|b| b.is_ascii_lowercase()));
            assert!(profile.website.starts_with("https://"));
            for color in [profile.color, profile.text_color] {
                assert!(color.len() == 6 && u32::from_str_radix(color, 16).is_ok());
            }
            let kinds: std::collections::HashSet<_> =
                carrier.feeds().iter().map(|f| f.kind).collect();
            assert_eq!(kinds.len(), carrier.feeds().len(), "one feed of each kind");
            let measured = kinds.contains(&FeedKind::Positions);
            assert_eq!(measured, profile.capabilities.measured_positions);
            assert!(measured || kinds.contains(&FeedKind::TripUpdates), "nothing to show");
        }
        let two = Registry::enabled(&["sncb".into(), "tec".into()]).unwrap();
        assert_eq!(two.iter().count(), 2);
        assert!(Registry::enabled(&["other".into()]).is_err());
    }
}
