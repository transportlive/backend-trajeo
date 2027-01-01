use super::build::build;
use super::*;
use crate::carriers::selection::Selection;
use crate::core::time::parse_iso_date;
use crate::modules::network::search::{Index, search};
use crate::testing::{DAY, build_fixture, fixture};

fn raw(
    mut files: std::collections::HashMap<&'static str, String>,
) -> anyhow::Result<(Timetable, build::Report)> {
    build(&mut files, &crate::carriers::tec::model::IMPORT, None)
}

#[test]
fn scattered_rows_are_grouped_and_deduplicated() {
    let (t, report) = build_fixture();
    // All R1 trips share one pattern, all R2 trips another; one rhythm each.
    assert_eq!((report.trips, report.patterns, report.profiles), (6, 2, 2));
    let trip = t.find_trip("tec:1-A").unwrap();
    let pattern = t.pattern_of(trip);
    let stops: Vec<_> =
        (0..4).map(|p| t.text(t.stops[t.stop_at(pattern, p) as usize].id)).collect();
    assert_eq!(stops, ["tec:A", "tec:B", "tec:C", "tec:D"]);
    assert_eq!(t.departure(trip, 1), 8 * 3600 + 120);
    // Arrival and departure may differ.
    let dwell = t.find_trip("tec:3-A").unwrap();
    assert_eq!(t.departure(dwell, 1) - t.arrival(dwell, 1), 60);
}

#[test]
fn trips_with_the_same_number_stay_apart() {
    let (t, _) = build_fixture();
    let ids: Vec<_> =
        ["tec:1-A", "tec:1-N", "tec:1-X"].iter().map(|id| t.find_trip(id).unwrap()).collect();
    assert!(ids[0] != ids[1] && ids[1] != ids[2]);
    assert_eq!(t.trip_id(ids[1]), "tec:1-N");
    assert_eq!(t.find_trip("tec:1-Z"), None);
    assert_eq!(t.departure(ids[1], 0), 25 * 3600);
}

#[test]
fn calendar_dates_override_the_calendar() {
    let (t, _) = build_fixture();
    let day = |text| parse_iso_date(text).unwrap();
    let week = t.find_trip("tec:1-A").unwrap();
    let extra = t.find_trip("tec:1-X").unwrap();
    assert_eq!(day("2026-12-23"), DAY);
    assert!(t.trip_runs_on(week, DAY));
    assert!(!t.trip_runs_on(week, day("2026-12-25")), "removed on Christmas day");
    assert!(!t.trip_runs_on(week, day("2026-12-26")), "not on Saturdays");
    assert!(t.trip_runs_on(week, day("2026-12-27")), "added on a Sunday");
    assert!(t.trip_runs_on(extra, day("2026-12-26")) && !t.trip_runs_on(extra, DAY));
    // The feed ends before the calendar does.
    assert!(!t.trip_runs_on(week, day("2027-01-06")));
    assert!(!t.trip_runs_on(week, day("2026-12-01")));
}

#[test]
fn stops_follow_the_shape() {
    let (t, _) = build_fixture();
    let pattern = t.pattern_of(t.find_trip("tec:1-A").unwrap());
    let along: Vec<_> = (0..4).map(|p| t.along(pattern, p)).collect();
    assert_eq!(along[0], 0.0);
    assert!((along[1] - 712.0).abs() < 5.0, "{along:?}");
    assert!((along[3] - 3.0 * along[1]).abs() < 5.0);
    // The middle point of the straight shape is simplified away.
    assert_eq!(t.shape(pattern.shape).len(), 2);
}

#[test]
fn nearby_stops_are_linked_on_foot() {
    let (t, _) = build_fixture();
    let c = t.find_stop("tec:C").unwrap();
    let c2 = t.find_stop("tec:C2").unwrap();
    let links = t.stop_transfers(c);
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].to, c2);
    assert!((140..150).contains(&links[0].meters));
    assert_eq!(t.platforms(t.find_stop("tec:s-c").unwrap()).len(), 2);
}

#[test]
fn snapshot_round_trip_and_damage() {
    let (mut t, _) = build_fixture();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.bin");
    snapshot::save(&mut t, &path).unwrap();
    let loaded = snapshot::load(&path).unwrap();
    assert_eq!(loaded.version, t.version);
    assert_eq!(loaded.trip_id(3), t.trip_id(3));
    assert_eq!(loaded.pattern_along, t.pattern_along);
    assert_eq!(loaded.find_route("tec:R2"), t.find_route("tec:R2"));

    let mut bytes = std::fs::read(&path).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle] ^= 0xff;
    std::fs::write(&path, &bytes).unwrap();
    assert!(snapshot::load(&path).is_err());
    std::fs::write(&path, &bytes[..middle]).unwrap();
    assert!(snapshot::load(&path).is_err());
}

/// Any other byte, any missing one: the file used in place is refused as a whole.
#[test]
fn a_snapshot_used_in_place_is_checked_when_it_is_opened() {
    let (mut t, _) = build_fixture();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.bin");
    snapshot::save(&mut t, &path).unwrap();
    let compressed = snapshot::load(&path).unwrap();
    snapshot::save_in_place(&mut t, &path).unwrap();
    let loaded = snapshot::load(&path).unwrap();
    let bytes = std::fs::read(&path).unwrap();

    let other = dir.path().join("other.bin");
    for at in (0..bytes.len()).step_by(7).chain(0..40) {
        let mut damaged = bytes.clone();
        damaged[at] ^= 0x10;
        std::fs::write(&other, &damaged).unwrap();
        assert!(snapshot::load(&other).is_err(), "byte {at}");
    }
    for length in [0, 7, 8, 15, 16, 17, bytes.len() / 2, bytes.len() - 8, bytes.len() - 1] {
        std::fs::write(&other, &bytes[..length]).unwrap();
        assert!(snapshot::load(&other).is_err(), "{length} bytes");
    }

    // A new file, or none, changes nothing for who reads the old one.
    snapshot::save(&mut t, &path).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert_eq!(loaded.version, compressed.version);
    assert_eq!(loaded.pattern_along, compressed.pattern_along);
    assert_eq!(loaded.strings.bytes, compressed.strings.bytes);
    assert_eq!(loaded.departures, compressed.departures);
    assert!((0..4).all(|trip| loaded.trip_id(trip) == t.trip_id(trip)));
}

#[test]
fn version_changes_with_the_content() {
    let (t, _) = build_fixture();
    let mut other = fixture();
    let times = other["stop_times.txt"].replace("08:30:00", "08:31:00");
    other.insert("stop_times.txt", times);
    assert_ne!(t.version, raw(other).unwrap().0.version);
    assert!(t.version.starts_with("20261222-"));
}

#[test]
fn search_ignores_accents_and_returns_stations() {
    let (t, _) = build_fixture();
    let index = Index::new(&t);
    let found = search(&t, &index, "eglise", &Selection::default(), 10);
    assert_eq!(found.routes.len(), 1);
    assert_eq!(found.stops.len(), 1);
    assert_eq!(t.text(t.stops[found.stops[0] as usize].id), "tec:s-c");
    assert_eq!(
        t.text(t.routes[search(&t, &index, "2", &Selection::default(), 10).routes[0] as usize].id),
        "tec:R2"
    );
    assert!(search(&t, &index, " - ", &Selection::default(), 10).stops.is_empty());
}

#[test]
fn missing_files_and_bad_rows_are_errors() {
    for name in ["trips.txt", "routes.txt", "stop_times.txt"] {
        let mut broken = fixture();
        broken.remove(name);
        assert!(raw(broken).is_err(), "{name}");
    }
    let mut broken = fixture();
    broken.insert("stop_times.txt", fixture()["stop_times.txt"].replace("08:02:00", "xx"));
    assert!(raw(broken).is_err());
}

/// A file with a good digest and wrong contents: every index leads somewhere, or
/// the file is refused. Later, each one would be a panic in a request.
#[test]
fn a_snapshot_with_a_wrong_index_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.bin");
    let is_loaded = |change: &dyn Fn(&mut Timetable)| {
        let (mut t, _) = build_fixture();
        change(&mut t);
        snapshot::save_in_place(&mut t, &path).unwrap();
        snapshot::load(&path).is_ok()
    };
    assert!(is_loaded(&|_| {}));
    let changes: [&dyn Fn(&mut Timetable); 25] = [
        &|t| t.strings.ends.as_vec()[2] = u32::MAX,
        &|t| t.search_names.ends.as_vec().truncate(1),
        &|t| t.day_count = 0,
        &|t| t.day_count = u32::MAX,
        &|t| t.base_day = i32::MIN,
        &|t| t.last_day = i32::MAX,
        &|t| t.parts.as_vec()[0].trip_count = u32::MAX,
        &|t| t.parts.as_vec()[0].first_suffix = u32::MAX,
        &|t| t.routes.as_vec()[0].part = 9,
        &|t| t.stops.as_vec()[0].part = 9,
        &|t| t.stops.as_vec()[0].parent = 9_999,
        &|t| t.children.as_vec()[0] = 9_999,
        &|t| t.patterns.as_vec()[0].route = 9_999,
        &|t| t.patterns.as_vec()[0].stop_count = 0,
        &|t| t.patterns.as_vec()[0].first_stop = u32::MAX,
        &|t| t.pattern_stops.as_vec()[0] = 9_999,
        &|t| t.pattern_along.as_vec().truncate(1),
        &|t| t.trips.as_vec()[0].pattern = 9_999,
        &|t| t.trips.as_vec()[0].profile = u32::MAX - 1,
        &|t| t.trips.as_vec()[0].start = u32::MAX,
        &|t| t.trips.as_vec()[0].low = 9_999,
        &|t| t.trips_by_id.as_vec()[0] = 9_999,
        &|t| t.uses.as_vec()[0].position = 9_999,
        &|t| t.uses_ends.as_vec()[0] = 9_999,
        &|t| t.shape_ends.as_vec()[0] = u32::MAX,
    ];
    for (number, change) in changes.iter().enumerate() {
        assert!(!is_loaded(change), "change {number}");
    }
}

#[test]
fn names_in_other_languages_are_kept_once_each() {
    let mut files = fixture();
    files.insert(
        "translations.txt",
        "table_name,field_name,record_id,field_value,language,translation\n\
         stops,stop_name,gs:tec:C,,nl,NAMUR Kerk\n\
         stops,stop_name,,NAMUR Parc,nl-BE,NAMUR Park\n\
         stops,stop_name,,NAMUR Parc,fr,NAMUR Parc\n\
         stops,stop_name,gs:tec:E,,en,NAMUR Fortress\n\
         stops,stop_name,gs:tec:E,,en,NAMUR Citadel\n\
         stops,stop_name,gs:tec:Z,,nl,Nergens\n\
         stops,stop_name,gs:tec:F,,it,NAMUR Ospedale\n\
         trips,trip_headsign,,Parc,nl,Park\n\
         routes,route_long_name,,Gare - Église,nl,Station - Kerk\n\
         agency,agency_name,,TEC,nl,TEC\n"
            .to_owned(),
    );
    let (t, _) = raw(files).unwrap();
    let names_in = |t: &Timetable, language| {
        let list = crate::modules::network::service::names(t, language).names;
        list.into_iter().map(|(a, b)| (a.to_owned(), b.to_owned())).collect::<Vec<_>>()
    };
    let expected = [
        ("Gare - Église", "Station - Kerk"),
        ("Namur Parc", "Namur Park"),
        ("Namur Église", "Namur Kerk"),
        ("Parc", "Park"),
    ];
    let expected = expected.map(|(a, b)| (a.to_owned(), b.to_owned()));
    assert_eq!(names_in(&t, "nl"), expected);
    // Two answers for one name: none is taken.
    assert!(names_in(&t, "en").is_empty() && names_in(&t, "fr").is_empty());

    // The same after the merge, where the indexes of the texts move, and from the file.
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("network");
    let other = build_fixture().0;
    let mut network = crate::carriers::merge::merge(vec![other, t], DAY).unwrap();
    snapshot::save_in_place(&mut network, &path).unwrap();
    assert_eq!(names_in(&snapshot::load(&path).unwrap(), "nl"), expected);
}
