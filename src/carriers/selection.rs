//! What a request may choose in the network: some carriers, some kinds of
//! vehicles.

use super::Registry;
use crate::core::http::{ApiError, ApiResult};
use crate::timetable::Timetable;
use crate::timetable::model::{BUS, METRO, TRAIN, TRAM, kind_bit};

const KINDS: [(&str, u8); 4] = [("train", TRAIN), ("metro", METRO), ("tram", TRAM), ("bus", BUS)];

/// Kind of vehicle, from the GTFS route type.
pub fn vehicle_kind(route_type: u32) -> &'static str {
    let bit = kind_bit(route_type);
    KINDS.iter().find(|(_, b)| *b == bit).map_or("bus", |(name, _)| name)
}

/// Bit of a kind of vehicle.
pub fn parse_kind(name: &str) -> Option<u8> {
    KINDS.iter().find(|(n, _)| *n == name).map(|(_, bit)| *bit)
}

/// Names of the kinds in a set of bits, always in the same order.
pub fn kind_names(bits: u8) -> Vec<&'static str> {
    KINDS.iter().filter(|(_, bit)| bits & bit != 0).map(|(name, _)| *name).collect()
}

/// The carriers and the kinds of vehicles that a request wants.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Selection {
    /// `None` = all.
    carriers: Option<Vec<&'static str>>,
    kinds: Option<u8>,
}

impl Selection {
    /// Without any name, everything is wanted. An unknown one matches nothing.
    pub fn lenient(registry: &Registry, carriers: &[String], kinds: &[String]) -> Self {
        let ids = || carriers.iter().filter_map(|id| Some(registry.get(id)?.profile().id));
        let bits = || kinds.iter().filter_map(|k| parse_kind(k)).fold(0, |a, b| a | b);
        Self {
            carriers: (!carriers.is_empty()).then(|| ids().collect()),
            kinds: (!kinds.is_empty()).then(bits),
        }
    }

    /// Refuses unknown names.
    pub fn new(registry: &Registry, carriers: &[String], kinds: &[String]) -> ApiResult<Self> {
        if carriers.iter().any(|id| registry.get(id).is_none()) {
            return Err(ApiError::bad_request("unknown carrier"));
        }
        if kinds.iter().any(|k| parse_kind(k).is_none()) {
            return Err(ApiError::bad_request("kinds are train, metro, tram and bus"));
        }
        Ok(Self::lenient(registry, carriers, kinds))
    }

    /// The same text for the same choice, whatever the order of the names.
    pub fn key(&self) -> String {
        let mut carriers = self.carriers.clone();
        if let Some(list) = &mut carriers {
            list.sort_unstable();
            list.dedup();
        }
        format!("{carriers:?} {:?}", self.kinds)
    }

    pub fn is_everything(&self) -> bool {
        self.carriers.is_none() && self.kinds.is_none()
    }

    pub fn has_carrier(&self, id: &str) -> bool {
        self.carriers.as_ref().is_none_or(|list| list.contains(&id))
    }

    /// Is one of these kinds wanted?
    pub fn has_kind(&self, bits: u8) -> bool {
        self.kinds.is_none_or(|kinds| kinds & bits != 0)
    }

    pub fn has_any_kind(&self) -> bool {
        self.kinds.is_none()
    }

    pub fn has_route(&self, t: &Timetable, route: u32) -> bool {
        if self.is_everything() {
            return true;
        }
        t.routes
            .get(route as usize)
            .is_some_and(|r| self.has_kind(kind_bit(r.kind)) && self.has_carrier(t.carrier_of(r)))
    }

    pub fn has_stop(&self, t: &Timetable, stop: u32) -> bool {
        let stop = &t.stops[stop as usize];
        self.has_kind(stop.kinds) && self.has_carrier(t.text(t.parts[stop.part as usize].id))
    }

    /// One answer for each route of the timetable, for a search that asks often.
    pub fn routes(&self, t: &Timetable) -> Option<Vec<bool>> {
        let all = 0..t.routes.len() as u32;
        (!self.is_everything()).then(|| all.map(|r| self.has_route(t, r)).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_selection_refuses_or_ignores_unknown_names() {
        let registry = Registry::enabled(&[]).unwrap();
        let list = |names: &[&str]| -> Vec<String> { names.iter().map(|n| (*n).into()).collect() };
        let t = crate::testing::line_timetable();
        let of = |c: &[&str], k: &[&str]| Selection::new(&registry, &list(c), &list(k));
        assert!(of(&[], &[]).unwrap().is_everything());
        assert!(of(&["tec"], &["bus", "train"]).unwrap().has_route(&t, 0));
        assert!(!of(&["sncb"], &[]).unwrap().has_route(&t, 0));
        assert!(!of(&[], &["train"]).unwrap().has_route(&t, 0));
        assert!(of(&["other"], &[]).is_err() && of(&[], &["boat"]).is_err());
        let nothing = Selection::lenient(&registry, &list(&["other"]), &[]);
        assert!(!nothing.has_route(&t, 0) && !nothing.has_carrier("tec"));
        assert_eq!(kind_names(BUS | TRAIN), ["train", "bus"]);
        assert_eq!((vehicle_kind(2), vehicle_kind(3), vehicle_kind(700)), ("train", "bus", "bus"));
    }
}
