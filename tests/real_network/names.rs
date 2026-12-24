//! Stations asked for as people say them.

use std::time::Instant;

use bus_backend::modules::addresses::stops::search_stops;
use bus_backend::timetable::model::TRAIN;

use super::*;

/// The query, the carrier and the name of the stop that must come first.
const QUERIES: [(&str, &str, &str); 35] = [
    ("mons", "sncb", "Mons"),
    ("gare de mons", "sncb", "Mons"),
    ("mons gare", "sncb", "Mons"),
    ("Mons SNCB", "sncb", "Mons"),
    ("station bergen", "sncb", "Mons"),
    ("gare de Namur", "sncb", "Namur"),
    ("namur station", "sncb", "Namur"),
    ("train station Namur", "sncb", "Namur"),
    ("NMBS Namen", "sncb", "Namur"),
    ("gare de charleroi central", "sncb", "Charleroi-Central"),
    ("charleroi gare", "sncb", "Charleroi-Central"),
    ("gare de bruxelles midi", "sncb", "Bruxelles-Midi"),
    ("gare du midi", "sncb", "Bruxelles-Midi"),
    ("station brussel-zuid", "sncb", "Bruxelles-Midi"),
    ("brussel zuid station", "sncb", "Bruxelles-Midi"),
    ("gent sint pieters", "sncb", "Gand-Saint-Pierre"),
    ("station Gent-Sint-Pieters", "sncb", "Gand-Saint-Pierre"),
    ("gare de gand", "sncb", "Gand-Saint-Pierre"),
    ("gare de liège guillemins", "sncb", "Liège-Guillemins"),
    ("Liège Guillemins gare", "sncb", "Liège-Guillemins"),
    ("liege gare", "sncb", "Liège-Saint-Lambert"),
    ("gare de Louvain-la-Neuve", "sncb", "Louvain-la-Neuve"),
    ("louvain la neuve train", "sncb", "Louvain-la-Neuve"),
    ("gare d'Ottignies", "sncb", "Ottignies"),
    ("treinstation leuven", "sncb", "Louvain"),
    ("station van mechelen", "sncb", "Malines"),
    ("bahnhof eupen", "sncb", "Eupen"),
    ("gare d'arlon", "sncb", "Arlon"),
    ("metro rogier", "stib", "Rogier"),
    ("station de métro Rogier", "stib", "Rogier"),
    // The word is in the name: these are not hidden.
    ("namur gare des bus", "tec", "Namur (Gare des bus)"),
    ("gare centrale", "stib", "Gare Centrale"),
    ("rue de la gare montzen", "tec", "Montzen Rue de la Gare"),
    ("moensberg", "sncb", "Moensberg"),
    ("station rogier", "stib", "Rogier"),
];

type Found = Vec<(String, String)>;

fn names(t: &Timetable, stops: impl Iterator<Item = u32>) -> Found {
    let name = |s: u32| {
        let stop = &t.stops[s as usize];
        let carrier = t.text(t.parts[stop.part as usize].id);
        (carrier.to_owned(), t.text(stop.name).to_owned())
    };
    stops.map(name).collect()
}

fn both(t: &Timetable, index: &Index, query: &str) -> [Found; 2] {
    let found = search(t, index, query, &Selection::default(), 20).stops;
    let places = search_stops(t, query, None, 20);
    [names(t, found.into_iter()), names(t, places.into_iter().map(|h| h.stop))]
}

#[test]
fn stations_are_found_as_people_say_them() {
    let Some(t) = network() else { return };
    let index = Index::new(&t);
    let mut wrong = Vec::new();
    for (query, carrier, name) in QUERIES {
        for (which, found) in ["search", "geocode"].iter().zip(both(&t, &index, query)) {
            let is_right = found.first().is_some_and(|(c, n)| c == carrier && n == name);
            if !is_right {
                wrong.push(format!("{which} {query}: {:?}", &found[..found.len().min(4)]));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Run by hand, like the one of the journeys.
#[test]
#[ignore = "a measure, not a check"]
fn latency_of_the_names() {
    let Some(t) = network() else { return };
    let index = Index::new(&t);
    let stations = t.stops.iter().filter(|s| s.kinds & TRAIN != 0).count();
    both(&t, &index, "mons");
    for (which, at) in [("search", 0), ("geocode", 1)] {
        let mut times = Vec::new();
        for _ in 0..20 {
            for (query, ..) in QUERIES {
                let started = Instant::now();
                if at == 0 {
                    std::hint::black_box(search(&t, &index, query, &Selection::default(), 20));
                } else {
                    std::hint::black_box(search_stops(&t, query, None, 20));
                }
                times.push(started.elapsed().as_secs_f64() * 1e3);
            }
        }
        times.sort_by(f64::total_cmp);
        let at = |share: f64| times[(times.len() as f64 * share) as usize];
        println!("{which}: median {:.1} ms, 95 % {:.1} ms ({stations})", at(0.5), at(0.95));
    }
}
