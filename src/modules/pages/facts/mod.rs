//! What the timetable says, in the terms of a rider.

pub mod carrier;
pub mod line;
pub mod place;

use super::book::Book;
use super::model::{Language, Link};
use super::paths::{self, Kind};
use crate::app::App;
use crate::carriers::model::Profile;
use crate::carriers::selection::vehicle_kind;
use crate::core::time::Day;
use crate::modules::vehicles::model::LiveState;
use crate::timetable::Timetable;

/// Everything that a page may read.
pub struct Source<'a> {
    pub app: &'a App,
    pub state: &'a LiveState,
    pub book: &'a Book,
}

impl<'a> Source<'a> {
    pub fn timetable(&self) -> &'a Timetable {
        &self.state.timetable
    }

    /// The carrier of a part of the timetable, if it is in service.
    pub fn profile(&self, part: u32) -> Option<&'static Profile> {
        let t = self.timetable();
        self.app.carriers.get(t.text(t.parts[part as usize].id)).map(|c| c.profile())
    }

    /// Link to a stop, when its page is worth reading.
    pub fn place_link(&self, stop: u32) -> Option<Link> {
        let place = self.book.place_at(stop).filter(|p| p.is_indexed)?;
        let t = self.timetable();
        let entry = &t.stops[place.stop as usize];
        let language = language_of(self.profile(u32::from(entry.part))?);
        let name = t.text(entry.name);
        let tail = paths::with_key(&paths::slug(name), place.key);
        Some(Link::new(name, paths::place(language, &tail)))
    }

    /// Link to a line, likewise. The text is its number.
    pub fn line_link(&self, route: u32) -> Option<Link> {
        let line = self.book.line_at(route).filter(|l| l.is_indexed)?;
        let main = line.routes[0];
        let language = language_of(self.profile(self.timetable().routes[main as usize].part)?);
        let tail = paths::with_key(&line_slug(self, main), line.key);
        let name = self.timetable().text(self.timetable().routes[main as usize].short_name);
        Some(Link::new(name, paths::line(language, &tail)))
    }
}

/// Pages about a stop or a line exist once, in the language of its riders.
pub fn language_of(profile: &Profile) -> Language {
    Language::first_of(profile.languages)
}

/// Long names are typed by hand: `A -- B`, or with two spaces.
pub fn long_name(source: &Source, route: u32) -> String {
    let t = source.timetable();
    let words = t.text(t.routes[route as usize].long_name).split_whitespace();
    words.map(|w| if w == "--" { "–" } else { w }).collect::<Vec<_>>().join(" ")
}

fn line_slug(source: &Source, route: u32) -> String {
    let t = source.timetable();
    let r = &t.routes[route as usize];
    let carrier = source.profile(r.part).map_or("", |p| p.short_name);
    paths::slug(&format!("{carrier} {} {}", t.text(r.short_name), t.text(r.long_name)))
}

/// First and last departure, in seconds of the service day, and how many.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Hours {
    pub first: u32,
    pub last: u32,
    pub count: u32,
}

/// On the working day, the Saturday and the Sunday of reference.
pub type Week = [Option<Hours>; 3];

fn add(hours: &mut Option<Hours>, departure: u32) {
    let h = hours.get_or_insert(Hours { first: departure, last: departure, count: 0 });
    h.first = h.first.min(departure);
    h.last = h.last.max(departure);
    h.count += 1;
}

/// All the departures of several lines together.
pub fn total<'a>(weeks: impl Iterator<Item = &'a Week>) -> Week {
    let mut all: Week = [None; 3];
    for week in weeks {
        for (sum, hours) in all.iter_mut().zip(week) {
            let Some(hours) = hours else { continue };
            match sum {
                Some(sum) => {
                    sum.first = sum.first.min(hours.first);
                    sum.last = sum.last.max(hours.last);
                    sum.count += hours.count;
                }
                None => *sum = Some(*hours),
            }
        }
    }
    all
}

pub fn count(week: &Week) -> u32 {
    week[0].map_or(0, |h| h.count)
}

/// How a line is called on a sign, with the kind of its vehicles.
#[derive(Clone, Debug, PartialEq)]
pub struct Sign {
    pub number: String,
    pub kind: &'static str,
    pub page: Option<Link>,
}

fn sign(source: &Source, route: u32) -> Sign {
    let t = source.timetable();
    let r = &t.routes[route as usize];
    let number = t.text(r.short_name).to_owned();
    Sign { number, kind: vehicle_kind(r.kind), page: source.line_link(route) }
}

/// Days on which the hours were read.
pub fn days(book: &Book) -> [Option<Day>; 3] {
    [0, 1, 2].map(|at| book.reference[at].as_ref().map(|(day, _)| *day))
}

pub fn app_path(kind: Kind, id: &str) -> String {
    paths::app(kind, id)
}
