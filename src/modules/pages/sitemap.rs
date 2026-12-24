//! List of the pages for the search engines, in parts.

use super::escape::Esc;
use super::facts::Source;
use super::model::Language;
use super::{content, paths, towns::TOWNS, views};
use crate::carriers::Carrier;
use crate::core::time::{Day, format_day};
use crate::modules::pages::facts::language_of;

/// Far below the limit of the format, 50,000.
const PART: usize = 5_000;

/// An address with the day of its last change, when it is known.
struct Entry {
    path: String,
    alternates: Vec<(Language, String)>,
    changed: Option<Day>,
}

impl Entry {
    fn new(path: String, changed: Option<Day>) -> Self {
        Self { path, alternates: Vec::new(), changed }
    }
}

/// Fixed pages, carriers, towns and lists.
fn general(source: &Source) -> Vec<Entry> {
    let mut all = Vec::new();
    let mut translated = |path: &dyn Fn(Language) -> String, changed: Option<Day>| {
        let alternates = Language::ALL.map(|l| (l, path(l))).to_vec();
        for l in Language::ALL {
            all.push(Entry { path: path(l), alternates: alternates.clone(), changed });
        }
    };
    for page in &content::PAGES {
        translated(&|l| page.path(l), page.updated(Language::Fr));
    }
    let profiles: Vec<_> = source.app.carriers.iter().map(Carrier::profile).collect();
    let t = source.timetable();
    for p in &profiles {
        let dataset = t.part(p.id).map(|part| part.dataset_day.min(source.book.today));
        translated(&|l| views::carrier_path(l, p), dataset);
    }
    for town in &TOWNS {
        translated(&|l| paths::town(l, &town.slug(l)), None);
    }
    for p in profiles {
        let (l, slug) = (language_of(p), paths::slug(p.name));
        let letters = super::service::letters(source, p);
        if letters.is_empty() {
            continue;
        }
        all.push(Entry::new(paths::carrier_lines(l, &slug), None));
        let lists = letters.into_iter().map(|c| paths::carrier_stops(l, &slug, c));
        all.extend(lists.map(|path| Entry::new(path, None)));
    }
    all
}

/// Lines, then stops, of one carrier.
fn own(source: &Source, carrier: &str) -> [Vec<Entry>; 2] {
    let t = source.timetable();
    let is_own = |part: u32| t.text(t.parts[part as usize].id) == carrier;
    let lines = source
        .book
        .lines
        .iter()
        .filter(|l| l.is_indexed && is_own(t.routes[l.routes[0] as usize].part));
    let places = source
        .book
        .places
        .iter()
        .filter(|p| p.is_indexed && is_own(u32::from(t.stops[p.stop as usize].part)));
    [
        lines
            .filter_map(|l| Some(Entry::new(source.line_link(l.routes[0])?.path, Some(l.changed))))
            .collect(),
        places
            .filter_map(|p| Some(Entry::new(source.place_link(p.stop)?.path, Some(p.changed))))
            .collect(),
    ]
}

fn parts(source: &Source) -> Vec<(String, Vec<Entry>)> {
    let mut all = vec![("general".to_owned(), general(source))];
    for carrier in source.app.carriers.iter() {
        let profile = carrier.profile();
        let slug = paths::slug(profile.name);
        for (kind, mut entries) in ["lines", "stops"].into_iter().zip(own(source, profile.id)) {
            let mut at = 1;
            while !entries.is_empty() {
                let rest = entries.split_off(entries.len().min(PART));
                all.push((format!("{kind}-{slug}-{at}"), entries));
                (entries, at) = (rest, at + 1);
            }
        }
    }
    all
}

const HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n";
const SPACE: &str = "http://www.sitemaps.org/schemas/sitemap/0.9";

fn lastmod(day: Option<Day>) -> String {
    day.map_or(String::new(), |day| format!("<lastmod>{}</lastmod>", format_day(day)))
}

pub fn index(source: &Source, site: &str) -> String {
    let items = parts(source).into_iter().map(|(name, entries)| {
        let newest = lastmod(entries.iter().filter_map(|e| e.changed).max());
        format!("<sitemap><loc>{}/sitemaps/{name}.xml</loc>{newest}</sitemap>\n", Esc(site))
    });
    let items: String = items.collect();
    format!("{HEAD}<sitemapindex xmlns=\"{SPACE}\">\n{items}</sitemapindex>\n")
}

pub fn part(source: &Source, site: &str, name: &str) -> Option<String> {
    let (_, entries) = parts(source).into_iter().find(|(n, _)| n == name)?;
    let mut out =
        format!("{HEAD}<urlset xmlns=\"{SPACE}\" xmlns:xhtml=\"http://www.w3.org/1999/xhtml\">\n");
    let address = |path: &str| Esc(&format!("{site}{path}")).to_string();
    for entry in entries {
        out += &format!("<url><loc>{}</loc>{}", address(&entry.path), lastmod(entry.changed));
        for (l, path) in &entry.alternates {
            out += &format!(
                "<xhtml:link rel=\"alternate\" hreflang=\"{}\" href=\"{}\"/>",
                l.code(),
                address(path)
            );
        }
        out += "</url>\n";
    }
    Some(out + "</urlset>\n")
}
