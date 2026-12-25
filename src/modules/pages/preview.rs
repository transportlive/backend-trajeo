//! What a messaging app shows of a shared stop: the lines that the web server
//! puts in the `<head>` of the app at `/stop/{id}`, the same for everyone. See
//! `docs/pages.md`, section 9.

use std::sync::Arc;

use super::escape::Esc;
use super::facts::language_of;
use super::facts::place::municipality;
use super::model::{APP_NAME, Language};
use super::paths::slug;
use super::response::shortened;
use super::towns;
use super::views::{full_name, kinds};
use crate::app::App;
use crate::carriers::model::Profile;
use crate::carriers::selection::kind_names;
use crate::core::http::{ApiError, ApiResult, PATIENCE};
use crate::core::text::normalize;

/// Longer than this together, letters: only the first name.
const BOTH_NAMES: usize = 60;

/// `None` = no such stop.
pub async fn stop(app: &Arc<App>, id: String) -> ApiResult<Option<String>> {
    let shared = app.clone();
    let done = app.pages.slot.try_run(PATIENCE, move |_| read(&shared, &id));
    done.await?.ok_or_else(ApiError::busy)
}

fn read(app: &App, id: &str) -> Option<String> {
    let state = app.state();
    let t = &state.timetable;
    let stop = &t.stops[t.find_stop(id)? as usize];
    let carrier = app.carriers.get(t.text(t.parts[stop.part as usize].id))?.profile();
    let (lat, lon) = (stop.lat(), stop.lon());
    let town = municipality(app, lat, lon).or_else(|| served_town(carrier, lat, lon));
    let kinds = kind_names(stop.kinds);
    let site = app.config.site.url.as_deref();
    let name = t.text(stop.name);
    let dutch = is_in_brussels(carrier, lat, lon).then(|| t.name_in("nl", name)).flatten();
    Some(head(&both(name, dutch), town.as_deref(), &kinds, carrier, site))
}

/// Where the signs are in French and in Dutch: all the stops of the carrier of
/// the town, and those of the one that writes both.
fn is_in_brussels(carrier: &Profile, lat: f64, lon: f64) -> bool {
    let town = towns::find(Language::Fr, "bruxelles");
    let is_there = town.is_some_and(|t| t.has(lat, lon));
    carrier.region == "Bruxelles" || is_there && carrier.languages.starts_with(&["fr", "nl"])
}

/// `Bourse / Beurs`, unless it is the same word or too long for a title.
fn both(name: &str, dutch: Option<&str>) -> String {
    let is_short = |other: &&str| name.chars().count() + other.chars().count() <= BOTH_NAMES;
    let is_new = |other: &&str| !normalize(name).contains(&normalize(other));
    match dutch.filter(is_short).filter(is_new) {
        Some(dutch) => format!("{name} / {dutch}"),
        None => name.to_owned(),
    }
}

/// The addresses do not cover the whole country. A carrier of one town does not
/// write it in the names of its stops; the others do.
fn served_town(carrier: &Profile, lat: f64, lon: f64) -> Option<String> {
    let town = towns::find(Language::Fr, &slug(carrier.region))?;
    town.has(lat, lon).then(|| town.name(language_of(carrier)).to_owned())
}

/// `Suède (Forest)`, but `Namur Gare` alone: the town is there already.
fn with_town(name: &str, town: Option<&str>) -> String {
    let words = |text: &str| format!(" {} ", normalize(text));
    match town {
        Some(town) if !words(name).contains(&words(town)) => format!("{name} ({town})"),
        _ => name.to_owned(),
    }
}

fn head(
    name: &str,
    town: Option<&str>,
    list: &[&str],
    carrier: &Profile,
    site: Option<&str>,
) -> String {
    let l: Language = language_of(carrier);
    let place = with_town(&shortened(name, 90), town);
    let next = l.of("prochains départs", "volgende vertrekken", "next departures");
    let title = format!("{place}{} {next}", l.of("\u{a0}:", ":", ":"));
    let served = [kinds(l, list), full_name(carrier)];
    let served: Vec<&str> = served.iter().map(String::as_str).filter(|s| !s.is_empty()).collect();
    let free = l.of(
        "Les prochains passages à cet arrêt, sans compte ni installation.",
        "De volgende vertrekken aan deze halte, zonder account of installatie.",
        "The next departures from this stop, no account, nothing to install.",
    );
    let description = format!("{}. {free}", capitalized(&served.join(", ")));
    let (title, description) = (Esc(&title), Esc(&description));
    let mut out = format!(
        "<title>{title} | {APP_NAME}</title><meta name=\"description\" content=\"{description}\">\
         <meta property=\"og:type\" content=\"website\"><meta property=\"og:site_name\" content=\"{APP_NAME}\">\
         <meta property=\"og:locale\" content=\"{}\"><meta property=\"og:title\" content=\"{title}\">\
         <meta property=\"og:description\" content=\"{description}\">",
        l.of("fr_BE", "nl_BE", "en_GB"),
    );
    if let Some(url) = site {
        out += &format!(
            "<meta property=\"og:image\" content=\"{url}/share.jpg\"><meta property=\"og:image:width\" content=\"1200\">\
             <meta property=\"og:image:height\" content=\"630\"><meta property=\"og:image:alt\" content=\"{APP_NAME}\">\
             <meta name=\"twitter:card\" content=\"summary_large_image\">"
        );
    }
    out
}

fn capitalized(text: &str) -> String {
    let mut letters = text.chars();
    let first = letters.next().map(|c| c.to_uppercase().collect::<String>());
    first.unwrap_or_default() + letters.as_str()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_carrier_of_one_town_gives_it_to_its_stops() {
        let (stib, tec) =
            (&crate::carriers::stib::model::PROFILE, &crate::carriers::tec::model::PROFILE);
        assert_eq!(served_town(stib, 50.8341, 4.3359).as_deref(), Some("Bruxelles"));
        assert_eq!(served_town(stib, 50.8300, 4.5100), None, "Tervuren");
        assert_eq!(served_town(tec, 50.8341, 4.3359), None);
    }

    #[test]
    fn brussels_gives_both_names() {
        let (stib, sncb, tec) = (
            &crate::carriers::stib::model::PROFILE,
            &crate::carriers::sncb::model::PROFILE,
            &crate::carriers::tec::model::PROFILE,
        );
        assert!(is_in_brussels(stib, 50.8300, 4.5100), "Tervuren");
        assert!(is_in_brussels(sncb, 50.8358, 4.3364));
        assert!(!is_in_brussels(sncb, 50.4688, 4.8622), "Namur");
        assert!(!is_in_brussels(tec, 50.8358, 4.3364));
        assert_eq!(both("Bourse", Some("Beurs")), "Bourse / Beurs");
        assert_eq!(both("Flagey", Some("FLAGEY")), "Flagey");
        assert_eq!(both("Suède", None), "Suède");
        let long = "a".repeat(40);
        assert_eq!(both(&long, Some(&"b".repeat(40))), long);
    }

    #[test]
    fn the_town_is_said_once() {
        assert_eq!(with_town("Suède", Some("Forest")), "Suède (Forest)");
        assert_eq!(with_town("Liege Gare", Some("Liège")), "Liege Gare");
        assert_eq!(with_town("Montigny", Some("Mont")), "Montigny (Mont)");
        assert_eq!(with_town("Quiet Place", None), "Quiet Place");
    }
}
