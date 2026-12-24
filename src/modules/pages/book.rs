//! The list of the pages about stops and lines, made once a day and with each
//! new timetable. What a page says is read again in the timetable when asked.

use std::sync::{Arc, Mutex};

use tracing::{info, warn};

use super::changes::Changes;
use crate::app::App;
use crate::core::limits::slots::Slots;
use crate::core::sync::lock;
use crate::core::time::{Day, local_day};
use crate::timetable::days::DayTrips;
use crate::timetable::model::NONE;

/// A stop or station of one carrier, both sides of the road together.
#[derive(Clone, Copy, Debug)]
pub struct Place {
    pub key: u64,
    /// Index in the timetable.
    pub stop: u32,
    /// Lines that call here on one of the days of reference.
    pub lines: u16,
    /// Departures on the working day of reference.
    pub departures: u32,
    pub is_indexed: bool,
    pub changed: Day,
}

/// A line for the riders: one route of the timetable, or several that share
/// their number and their stops.
#[derive(Clone, Debug)]
pub struct Line {
    pub key: u64,
    /// Indexes in the timetable, the one with most trips first.
    pub routes: Vec<u32>,
    /// Trips on the working day of reference.
    pub trips: u32,
    pub is_indexed: bool,
    pub changed: Day,
}

/// A working day, a Saturday and a Sunday, among the next seven days.
pub type Reference = [Option<(Day, Arc<DayTrips>)>; 3];

pub struct Book {
    /// Timetable and day it was made for.
    pub version: String,
    pub today: Day,
    pub reference: Reference,
    pub places: Vec<Place>,
    pub lines: Vec<Line>,
    /// Page of each stop and of each route of the timetable, or `NONE`.
    pub place_of: Vec<u32>,
    pub line_of: Vec<u32>,
    /// Sorted by key. A line has one for each of its routes.
    pub place_keys: Vec<(u64, u32)>,
    pub line_keys: Vec<(u64, u32)>,
    /// Keys of the pages that existed, sorted.
    pub gone: Vec<u64>,
}

fn find(keys: &[(u64, u32)], key: u64) -> Option<usize> {
    let at = keys.binary_search_by_key(&key, |(k, _)| *k).ok()?;
    Some(keys[at].1 as usize)
}

impl Book {
    pub fn place(&self, key: u64) -> Option<&Place> {
        self.places.get(find(&self.place_keys, key)?)
    }

    pub fn line(&self, key: u64) -> Option<&Line> {
        self.lines.get(find(&self.line_keys, key)?)
    }

    pub fn place_at(&self, stop: u32) -> Option<&Place> {
        let page = *self.place_of.get(stop as usize)?;
        (page != NONE).then(|| &self.places[page as usize])
    }

    pub fn line_at(&self, route: u32) -> Option<&Line> {
        let page = *self.line_of.get(route as usize)?;
        (page != NONE).then(|| &self.lines[page as usize])
    }

    pub fn is_gone(&self, key: u64) -> bool {
        self.gone.binary_search(&key).is_ok()
    }
}

pub struct PageBook {
    current: Mutex<Option<Arc<Book>>>,
    /// One page at a time: the crawlers never take more than one processor.
    pub slot: Slots,
}

impl Default for PageBook {
    fn default() -> Self {
        Self { current: Mutex::default(), slot: Slots::new(1) }
    }
}

impl PageBook {
    /// The list of today, made if needed: about a second of work. Blocking.
    pub fn get(&self, app: &App) -> Arc<Book> {
        let state = app.state();
        let today = local_day(app.clock.now());
        // The others wait: they want the same list.
        let mut current = lock(&self.current);
        let version = &state.timetable.version;
        if let Some(book) = current.as_ref().filter(|b| b.version == *version && b.today == today) {
            return book.clone();
        }
        let started = std::time::Instant::now();
        let path = app.config.recorded_dir().join("pages.bin");
        let changes = Changes::read(&path).unwrap_or_else(|error| {
            warn!(%error, "the days of change of the pages are lost");
            Changes::default()
        });
        let (book, changes) = super::build::build(&state, today, changes);
        // A demonstration changes nothing for the real site.
        if app.config.site.is_indexable()
            && let Err(error) = changes.write(&path)
        {
            warn!(%error, "the days of change of the pages are not saved");
        }
        info!(
            ms = started.elapsed().as_millis() as u64,
            places = book.places.len(),
            indexed_places = book.places.iter().filter(|p| p.is_indexed).count(),
            lines = book.lines.len(),
            indexed_lines = book.lines.iter().filter(|l| l.is_indexed).count(),
            gone = book.gone.len(),
            "list of the pages made"
        );
        let book = Arc::new(book);
        *current = Some(book.clone());
        book
    }
}
