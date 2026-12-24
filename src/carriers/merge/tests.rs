use super::*;
use crate::carriers::delijn::DeLijn;
use crate::carriers::{Carrier, tec::Tec};
use crate::testing::{DAY, fixture};
use crate::timetable::build::build;

fn part(carrier: &dyn Carrier) -> Timetable {
    let id = carrier.profile().id;
    let own =
        fixture().into_iter().map(|(name, text)| (name, text.replace("tec:", &format!("{id}:"))));
    build(&mut own.collect::<std::collections::HashMap<_, _>>(), &carrier.import(), None).unwrap().0
}

fn runs(t: &Timetable, carrier: &str, day: Day) -> bool {
    let part = t.part(carrier).unwrap();
    (part.first_trip..part.first_trip + part.trip_count).any(|trip| t.trip_runs_on(trip, day))
}

/// One date in 1970 or in 2099 moved the days covered: the others had no trip left.
#[test]
fn the_dates_of_a_carrier_do_not_decide_for_the_others() {
    let network = merge(vec![part(&Tec), part(&DeLijn)], DAY).unwrap();
    assert!(runs(&network, "tec", DAY) && runs(&network, "delijn", DAY));
    for wrong in [0, DAY - 5_000, DAY + 5_000, Day::MAX - 3] {
        for is_first in [true, false] {
            let mut odd = part(&DeLijn);
            odd.base_day = wrong;
            odd.last_day = wrong.saturating_add(10);
            odd.parts.as_vec()[0].last_day = odd.last_day;
            let parts = if is_first { vec![odd, part(&Tec)] } else { vec![part(&Tec), odd] };
            let network = merge(parts, DAY).unwrap();
            assert!(runs(&network, "tec", DAY), "{wrong}");
            assert!(!runs(&network, "delijn", DAY), "{wrong}");
            assert!(network.day_count <= 400);
        }
    }
}

/// The calendar of the archive itself, with one old date in it.
#[test]
fn an_old_date_does_not_shut_out_the_present() {
    let mut files = fixture();
    let dates = files["calendar_dates.txt"].clone() + "19700105,1,extra\n20991231,1,extra\n";
    files.insert("calendar_dates.txt", dates);
    let part = build(&mut files, &Tec.import(), None).unwrap().0;
    assert!(runs(&merge(vec![part], DAY).unwrap(), "tec", DAY));
}

#[test]
fn a_part_that_is_refused_leaves_the_others() {
    let dir = tempfile::tempdir().unwrap();
    let save = |name: &str, mut part: Timetable| {
        let path = dir.path().join(name);
        snapshot::save(&mut part, &path).unwrap();
        path
    };
    let mut large = part(&DeLijn);
    let route = large.routes[0];
    large.routes.extend(std::iter::repeat_n(route, usize::from(u16::MAX)));
    let paths = [save("large", large), save("tec", part(&Tec))];
    let output = dir.path().join("network.bin");
    let inputs = paths.each_ref().map(|path| path.as_path());
    let network = merge_files(&inputs, &output, DAY).unwrap();
    assert_eq!(network.parts.len(), 1);
    assert!(runs(&network, "tec", DAY));
    // Nothing at all: the file of before stays.
    let before = std::fs::read(&output).unwrap();
    assert!(merge_files(&inputs[..1], &output, DAY).is_err());
    assert_eq!(std::fs::read(&output).unwrap(), before);
}

/// Thousands of stops at the same place: every pair was linked.
#[test]
fn a_crowd_of_stops_at_one_place_stays_cheap() {
    let mut files = fixture();
    let (mut stops, mut trips, mut times) =
        (files["stops.txt"].clone(), files["trips.txt"].clone(), files["stop_times.txt"].clone());
    for i in 0..20_000 {
        // Same name for half of them.
        let name = if i % 2 == 0 { "Same".to_owned() } else { format!("Other {i}") };
        stops += &format!("{name},gs:tec:Z{i},50.2,4.5,0,,0\n");
    }
    for trip in 0..200 {
        trips += &format!("gr:tec:R1,week,gt:tec:{}-Z,one,Parc,0\n", trip + 100);
        for at in 0..100 {
            let stop = trip * 100 + at;
            let row = format!("10:{0:02}:00,10:{0:02}:00,0,0,gs:tec:Z{stop},{1}", at / 2, at + 1);
            times += &format!("{row},gt:tec:{}-Z\n", trip + 100);
        }
    }
    files.insert("stops.txt", stops);
    files.insert("trips.txt", trips);
    files.insert("stop_times.txt", times);
    let started = std::time::Instant::now();
    let network = merge(vec![build(&mut files, &Tec.import(), None).unwrap().0], DAY).unwrap();
    assert!(network.transfers.len() < 6_000_000, "{}", network.transfers.len());
    assert!(started.elapsed().as_secs() < 60, "{:?}", started.elapsed());
}

/// The network is read in place: a merge while the service runs must neither cut
/// nor change the file under it.
#[test]
fn a_new_network_leaves_the_one_in_use_as_it_was() {
    use std::os::unix::fs::MetadataExt;
    let dir = tempfile::tempdir().unwrap();
    let save = |name: &str, mut part: Timetable| {
        let path = dir.path().join(name);
        snapshot::save(&mut part, &path).unwrap();
        path
    };
    let (one, two) = (save("tec", part(&Tec)), save("delijn", part(&DeLijn)));
    let output = dir.path().join("network.bin");
    merge_files(&[&one, &two], &output, DAY).unwrap();
    let used = snapshot::load(&output).unwrap();
    let before = (used.trips.len(), used.strings.bytes.to_vec(), used.pattern_along.to_vec());
    let file = std::fs::metadata(&output).unwrap().ino();
    for inputs in [&[one.as_path()][..], &[two.as_path(), one.as_path()][..]] {
        merge_files(inputs, &output, DAY).unwrap();
        assert_ne!(std::fs::metadata(&output).unwrap().ino(), file, "another file");
        let now = (used.trips.len(), used.strings.bytes.to_vec(), used.pattern_along.to_vec());
        assert!(before == now);
    }
    assert!(runs(&used, "delijn", DAY));
}
