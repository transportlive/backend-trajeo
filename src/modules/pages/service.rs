//! Finds what an address leads to, and has the page written.

use std::collections::BTreeSet;
use std::sync::Arc;

use super::content::{self, Figures};
use super::dto::{Address, Target};
use super::facts::{self, Source, days};
use super::model::{Answer, DataFile, Document, Language};
use super::paths::{self, slug};
use super::{robots, sitemap, towns, views};
use crate::app::App;
use crate::carriers::Carrier;
use crate::carriers::model::Profile;
use crate::core::http::{ApiError, ApiResult, PATIENCE};
use crate::modules::open_data::service as open_data;

/// Runs away from the threads that serve everyone, one page at a time.
async fn work<T: Send + 'static>(
    app: &Arc<App>,
    read: impl FnOnce(&Source) -> T + Send + 'static,
) -> ApiResult<T> {
    let shared = app.clone();
    let done = app.pages.slot.try_run(PATIENCE, move |_| {
        let book = shared.pages.get(&shared);
        // The list may be a moment older or newer than the live state.
        let state = shared.state();
        (state.timetable.version == book.version)
            .then(|| read(&Source { app: &shared, state: &state, book: &book }))
    });
    done.await?.flatten().ok_or_else(ApiError::busy)
}

pub async fn page(app: &Arc<App>, address: Address) -> ApiResult<Answer> {
    let datasets = match &address.target {
        Target::Fixed(slug) if slug == "open-data" => {
            // Without the list, the page still says what the files hold.
            let files = open_data::datasets(app).await.unwrap_or_default();
            let list = files.into_iter().map(|d| DataFile {
                period: d.period,
                url: d.url,
                bytes: d.bytes,
                license: d.license,
            });
            list.collect()
        }
        _ => Vec::new(),
    };
    work(app, move |source| answer(source, &address, &datasets)).await
}

fn answer(source: &Source, address: &Address, datasets: &[DataFile]) -> Answer {
    let l = address.language;
    let missing = Answer::Missing { language: l, is_gone: false };
    let found = match &address.target {
        Target::Fixed(slug) => fixed(source, l, slug, datasets),
        Target::Town(slug) => towns::find(l, slug).map(|town| {
            views::town::page(l, town, facts::carrier::town(source, town), source.book.today)
        }),
        Target::Carrier(slug) => profile(source, slug).map(|p| carrier(source, l, p)),
        Target::CarrierLines(slug) => profile(source, slug)
            .map(|p| views::lists::lines(p, &facts::carrier::lines(source, p)))
            .filter(|d| d.is_indexed),
        Target::CarrierStops(slug, letter) => {
            profile(source, slug).and_then(|p| stops(source, p, *letter))
        }
        Target::Place(slug, key) => {
            let asked = paths::place(l, &paths::with_key(slug, *key));
            return place(source, l, &asked, *key);
        }
        Target::Line(slug, key) => {
            let asked = paths::line(l, &paths::with_key(slug, *key));
            return line(source, l, &asked, *key);
        }
    };
    found.map_or(missing, |document| settled(address, document))
}

/// The page, or its address when another one was asked for.
fn settled(address: &Address, document: Document) -> Answer {
    if document.language == address.language {
        Answer::Page(Box::new(document))
    } else {
        Answer::Moved(document.path)
    }
}

fn profile(source: &Source, name: &str) -> Option<&'static Profile> {
    source.app.carriers.iter().map(Carrier::profile).find(|p| slug(p.name) == name)
}

fn fixed(source: &Source, l: Language, slug: &str, datasets: &[DataFile]) -> Option<Document> {
    let page = content::find(l, slug)?;
    let (state, now) = (source.state, source.app.clock.now());
    // Nothing to say when no feed is read, nor of the past of a recording.
    let is_live = !source.app.config.is_demo() && state.feeds.iter().any(|f| f.is_fresh(now));
    let figures = Figures {
        carriers: &facts::carrier::carriers(source),
        datasets,
        api: source.app.config.site.api.as_deref(),
        project: source.app.config.site.project.as_deref(),
        live: is_live.then_some((state.vehicles.len(), state.feed_time)).filter(|v| v.0 > 0),
    };
    Some(content::document(page, l, &figures))
}

/// First letters of the stops of a carrier that have a page.
pub fn letters(source: &Source, p: &Profile) -> Vec<char> {
    let stops = facts::carrier::stops(source, p);
    let letters: BTreeSet<char> = stops.iter().map(|s| paths::initial(&s.link.text)).collect();
    letters.into_iter().collect()
}

fn carrier(source: &Source, l: Language, p: &'static Profile) -> Document {
    let f = facts::carrier::carrier(source, p);
    let stops = facts::carrier::stops(source, p);
    views::carrier::page(l, &f, stops, &letters(source, p), days(source.book)[0])
}

fn stops(source: &Source, p: &'static Profile, letter: char) -> Option<Document> {
    let all = facts::carrier::stops(source, p);
    let own = all.into_iter().filter(|s| paths::initial(&s.link.text) == letter).collect();
    let page = views::lists::stops(p, letter, own, &letters(source, p));
    Some(page).filter(|d| d.is_indexed)
}

/// A page found by its key, whose address may have changed.
fn keyed(source: &Source, l: Language, key: u64, page: Option<Document>, asked: &str) -> Answer {
    match page {
        Some(document) if document.path == asked => Answer::Page(Box::new(document)),
        Some(document) => Answer::Moved(document.path),
        None => Answer::Missing { language: l, is_gone: source.book.is_gone(key) },
    }
}

fn place(source: &Source, l: Language, asked: &str, key: u64) -> Answer {
    let page = source.book.place(key).and_then(|place| {
        let f = facts::place::read(source, place)?;
        let site = source.app.config.site.url.as_deref().unwrap_or_default();
        Some(views::place::page(&f, &days(source.book), place.is_indexed, place.changed, site))
    });
    keyed(source, l, key, page, asked)
}

fn line(source: &Source, l: Language, asked: &str, key: u64) -> Answer {
    let page = source.book.line(key).and_then(|line| {
        let f = facts::line::read(source, line)?;
        Some(views::line::page(&f, &days(source.book), line.is_indexed, line.changed))
    });
    if page.is_none()
        && let Some(path) = renamed(source, asked)
    {
        return Answer::Moved(path);
    }
    keyed(source, l, key, page, asked)
}

/// Some carriers give new ids with each timetable: the same readable part is
/// the same line.
fn renamed(source: &Source, asked: &str) -> Option<String> {
    let readable = |path: &str| path.rsplit_once('-').map(|(start, _)| start.to_owned());
    let wanted = readable(asked)?;
    let mut links = source.book.lines.iter().filter_map(|l| source.line_link(l.routes[0]));
    links.find(|link| readable(&link.path).as_ref() == Some(&wanted)).map(|link| link.path)
}

pub async fn sitemap(app: &Arc<App>, name: Option<String>) -> ApiResult<String> {
    let site = app.config.site.url.clone().filter(|_| app.config.site.is_indexable());
    let unknown = || ApiError::not_found("no such list");
    let site = site.ok_or_else(unknown)?;
    let read = move |source: &Source| match name {
        Some(name) => sitemap::part(source, &site, &name),
        None => Some(sitemap::index(source, &site)),
    };
    work(app, read).await?.ok_or_else(unknown)
}

pub fn llms(app: &App) -> ApiResult<String> {
    let carriers: Vec<&str> = app.carriers.iter().map(|c| c.profile().name).collect();
    let guide = robots::llms(&app.config.site, &carriers);
    guide.ok_or_else(|| ApiError::not_found("no such file"))
}
