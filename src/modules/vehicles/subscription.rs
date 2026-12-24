//! What one socket watches: an area, some routes or carriers, and the handles it
//! was last sent.

use std::collections::HashSet;

use bytes::Bytes;

use super::dto::Request;
use super::frame::{FrameKind, Record, encode_messages};
use super::model::LiveState;
use crate::carriers::Registry;
use crate::carriers::selection::Selection;
use crate::core::geo::BBox;

pub(super) struct Subscription {
    bbox: Option<BBox>,
    /// `None` = every route.
    routes: Option<HashSet<u32>>,
    selection: Selection,
    /// Handles the client currently shows, sorted.
    shown: Vec<u32>,
    pub(super) generation: u64,
    pub(super) version: String,
}

/// Every accepted position is inside this box.
const EVERYWHERE: [f64; 4] = [1.5, 48.0, 8.0, 53.0];

impl Subscription {
    pub(super) fn new(request: &Request, state: &LiveState, all: &Registry) -> Option<Self> {
        let Request::Subscribe { bbox, routes, carriers, kinds } = request;
        let bbox = match bbox {
            Some(values) => Some(BBox::new(*values)?),
            None => None,
        };
        let routes = routes.as_deref().unwrap_or_default();
        let carriers = carriers.as_deref().unwrap_or_default();
        let kinds = kinds.as_deref().unwrap_or_default();
        if routes.len().max(carriers.len()).max(kinds.len()) > 50 {
            return None;
        }
        let covers_all = bbox.is_none_or(|b| {
            b.contains(EVERYWHERE[1], EVERYWHERE[0]) && b.contains(EVERYWHERE[3], EVERYWHERE[2])
        });
        Some(Self {
            bbox: bbox.filter(|_| !covers_all),
            routes: state.timetable.route_set(routes),
            selection: Selection::lenient(all, carriers, kinds),
            shown: Vec::new(),
            generation: 0,
            version: state.timetable.version.clone(),
        })
    }

    pub(super) fn selection(&self) -> &Selection {
        &self.selection
    }

    /// Next messages for this client, computed from what it already has.
    pub(super) fn frame(&mut self, state: &LiveState, kind: FrameKind) -> Vec<Bytes> {
        let everything =
            self.bbox.is_none() && self.routes.is_none() && self.selection.is_everything();
        let previous = std::mem::replace(&mut self.generation, state.generation);
        let mut shown = Vec::with_capacity(self.shown.len() + 8);
        let mut records: Vec<&Record> = Vec::new();
        for (vehicle, record) in state.vehicles.iter().zip(&state.records) {
            let visible = everything
                || (self.bbox.is_none_or(|b| b.contains(vehicle.lat(), vehicle.lon()))
                    && self.routes.as_ref().is_none_or(|r| r.contains(&vehicle.route))
                    && vehicle.is_in(&state.timetable, &self.selection));
            if !visible {
                continue;
            }
            shown.push(vehicle.handle);
            let is_new = || self.shown.binary_search(&vehicle.handle).is_err();
            if kind == FrameKind::Snapshot || vehicle.changed > previous || is_new() {
                records.push(record);
            }
        }
        let old = std::mem::replace(&mut self.shown, shown);
        // Whole network and no refresh missed: the frame made once for all.
        if everything && kind == FrameKind::Snapshot {
            return state.full_snapshot.clone();
        }
        if everything && previous + 1 == state.generation {
            return state.full_delta.clone();
        }
        let removed: Vec<u32> = match kind {
            FrameKind::Snapshot => Vec::new(),
            FrameKind::Delta => {
                old.into_iter().filter(|h| self.shown.binary_search(h).is_err()).collect()
            }
        };
        encode_messages(kind, state.feed_time, &records, &removed)
    }
}
