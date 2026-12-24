use std::path::PathBuf;

use super::format::{HEADER_LEN, MEMORY_SECTIONS, checksum};
use super::text::{House, fold, parse_query, word_cost};
use super::{AddressIndex, Kind, build};

const HEADER: &str = "EPSG:3812_x,EPSG:3812_y,EPSG:4326_lat,EPSG:4326_lon,address_id,box_number,house_number,\
municipality_id,municipality_name_de,municipality_name_fr,municipality_name_nl,postcode,postname_fr,postname_nl,\
street_id,streetname_de,streetname_fr,streetname_nl,region_code,status\n";

/// lat, lon, number, municipality (de/fr/nl), code, village, street id, street (de/fr/nl).
type Row = (f64, f64, &'static str, [&'static str; 3], u16, &'static str, u32, [&'static str; 3]);
const ROWS: &[Row] = &[
    (50.4640, 4.8650, "12", ["Namur", "Namur", "Namen"], 5000, "Namur", 1, ["", "Rue de Fer", ""]),
    (50.4642, 4.8652, "14A", ["Namur", "Namur", "Namen"], 5000, "Namur", 1, ["", "Rue de Fer", ""]),
    (
        50.4644,
        4.8654,
        "20/24",
        ["Namur", "Namur", "Namen"],
        5000,
        "Namur",
        1,
        ["", "Rue de Fer", ""],
    ),
    (
        50.4600,
        4.8600,
        "3",
        ["Namur", "Namur", "Namen"],
        5000,
        "Namur",
        2,
        ["", "Rue de Dinant", ""],
    ),
    (
        50.2600,
        4.9100,
        "3",
        ["Dinant", "Dinant", "Dinant"],
        5500,
        "Dinant",
        3,
        ["", "Rue de Namur", ""],
    ),
    (
        50.4700,
        4.8300,
        "5",
        ["Namur", "Namur", "Namen"],
        5020,
        "Flawinne",
        4,
        ["", "Rue de l'Eglise", ""],
    ),
    (
        50.2620,
        4.9120,
        "5",
        ["Dinant", "Dinant", "Dinant"],
        5500,
        "Dinant",
        5,
        ["", "Rue de l'Église", ""],
    ),
    (
        50.6400,
        5.5700,
        "7",
        ["Lüttich", "Liège", "Luik"],
        4000,
        "Liège",
        6,
        ["", "Place du 20 Août", ""],
    ),
    (
        50.6420,
        5.5720,
        "9",
        ["Lüttich", "Liège", "Luik"],
        4000,
        "Liège",
        7,
        ["", "Place Saint-Lambert", ""],
    ),
    (
        50.6300,
        6.0300,
        "2",
        ["Eupen", "Eupen", "Eupen"],
        4700,
        "",
        8,
        ["Bergstraße", "Rue de la Montagne", ""],
    ),
    (50.6310, 6.0310, "8", ["Eupen", "Eupen", "Eupen"], 4700, "", 9, ["Aachener Strasse", "", ""]),
    (
        50.4100,
        4.4400,
        "1",
        ["Charleroi", "Charleroi", "Charleroi"],
        6000,
        "Charleroi",
        10,
        ["", "Avenue Paul Pastur", ""],
    ),
    // Outside Wallonia: ignored.
    (44.5000, -3.7000, "1", ["Namur", "Namur", "Namen"], 5000, "Namur", 11, ["", "Rue Perdue", ""]),
];

struct Fixture {
    index: AddressIndex,
    path: PathBuf,
    _dir: tempfile::TempDir,
}

fn fixture() -> Fixture {
    let mut csv = HEADER.to_owned();
    for (i, (lat, lon, number, town, code, village, id, street)) in ROWS.iter().enumerate() {
        csv += &format!(
            "0,0,{lat},{lon},{i},,{number},1,{},{},{},{code},{village},,{id},{},{},{},BE-WAL,current\n",
            town[0], town[1], town[2], street[0], street[1], street[2]
        );
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("addresses.idx");
    let report = build::from_csv(csv.as_bytes(), &path).unwrap();
    assert_eq!((report.rows, report.skipped, report.streets), (13, 1, 10));
    Fixture { index: AddressIndex::open(&path).unwrap(), path, _dir: dir }
}

impl Fixture {
    fn first(&self, query: &str) -> String {
        self.index
            .search(query, None, 5)
            .unwrap()
            .first()
            .map(|h| h.label.clone())
            .unwrap_or_default()
    }
}

#[test]
fn folds_accents_ligatures_and_apostrophes() {
    assert_eq!(fold("Rue de l’Église"), "rue de l eglise");
    assert_eq!(fold("Straße  Cœur e\u{301}"), "strasse coeur e");
}

#[test]
fn finds_the_house_number_anywhere() {
    let f = fixture();
    for query in [
        "rue de fer 12 namur",
        "12 rue de fer namur",
        "12, rue de fer, 5000 Namur",
        "namur rue de fer 12",
        "r. de fer n°12 B-5000 namur",
        "RUE DE FER 12 bte 3, NAMUR",
        "Rue de Fer 12, 5000 Namur, Belgique",
        "rue fer 12",
    ] {
        assert_eq!(f.first(query), "Rue de Fer 12, 5000 Namur", "{query}");
    }
}

#[test]
fn reads_suffixes_and_ranges() {
    let f = fixture();
    assert_eq!(f.first("rue de fer 14a"), "Rue de Fer 14A, 5000 Namur");
    assert_eq!(f.first("rue de fer 14 a"), "Rue de Fer 14A, 5000 Namur");
    assert_eq!(f.first("rue de fer 14"), "Rue de Fer 14A, 5000 Namur");
    assert_eq!(f.first("rue de fer 22 namur"), "Rue de Fer 20/24, 5000 Namur");
    assert_eq!(f.first("rue de fer 20/24 namur"), "Rue de Fer 20/24, 5000 Namur");
}

#[test]
fn an_unknown_number_gives_the_street_only() {
    let f = fixture();
    let hits = f.index.search("rue de fer 99 namur", None, 5).unwrap();
    assert_eq!((hits[0].kind, hits[0].label.as_str()), (Kind::Street, "Rue de Fer, 5000 Namur"));
}

#[test]
fn a_number_can_belong_to_the_street_name() {
    let f = fixture();
    assert_eq!(f.first("place du 20 aout 7 liege"), "Place du 20 Août 7, 4000 Liège");
    assert_eq!(f.first("7 place du 20 aout"), "Place du 20 Août 7, 4000 Liège");
    assert_eq!(f.first("place du 20 aout"), "Place du 20 Août, 4000 Liège");
}

#[test]
fn matches_while_typing_and_with_typos() {
    let f = fixture();
    assert_eq!(f.first("rue de f"), "Rue de Fer, 5000 Namur");
    assert_eq!(f.first("avenue paul past"), "Avenue Paul Pastur, 6000 Charleroi");
    assert_eq!(f.first("av. pual pastru 1 charleroi"), "Avenue Paul Pastur 1, 6000 Charleroi");
    assert_eq!(f.first("pl st lambret"), "Place Saint-Lambert, 4000 Liège");
    assert_eq!(f.first("placesaint lambert"), "Place Saint-Lambert, 4000 Liège");
}

#[test]
fn german_and_dutch_names_work() {
    let f = fixture();
    assert_eq!(f.first("bergstrasse 2 eupen"), "Bergstraße 2, 4700 Eupen");
    assert_eq!(f.first("Bergstr. 2 eupen"), "Bergstraße 2, 4700 Eupen");
    assert_eq!(f.first("berg strasse 2"), "Bergstraße 2, 4700 Eupen");
    assert_eq!(f.first("rue de la montagne 2 eupen"), "Rue de la Montagne 2, 4700 Eupen");
    assert_eq!(f.first("aachener str 8"), "Aachener Strasse 8, 4700 Eupen");
    assert_eq!(f.first("rue de fer namen"), "Rue de Fer, 5000 Namur");
}

#[test]
fn the_street_and_the_town_are_not_confused() {
    let f = fixture();
    assert_eq!(f.first("rue de dinant 3 namur"), "Rue de Dinant 3, 5000 Namur");
    assert_eq!(f.first("rue de namur 3 dinant"), "Rue de Namur 3, 5500 Dinant");
    assert_eq!(f.first("dinant rue de namur"), "Rue de Namur, 5500 Dinant");
}

#[test]
fn towns_are_places() {
    let f = fixture();
    let hits = f.index.search("namur", None, 5).unwrap();
    assert_eq!((hits[0].kind, hits[0].label.as_str()), (Kind::Place, "5000 Namur"));
    assert_eq!(f.first("flawinne"), "5020 Flawinne (Namur)");
    assert_eq!(f.first("4000"), "4000 Liège");
}

#[test]
fn a_wrong_or_unknown_town_still_finds_the_street() {
    let f = fixture();
    assert_eq!(f.first("rue de fer 12 flawinne"), "Rue de Fer 12, 5000 Namur");
    assert_eq!(f.first("rue de fer 12 atlantide"), "Rue de Fer 12, 5000 Namur");
    assert!(f.first("atlantide").is_empty());
}

#[test]
fn distance_orders_equal_matches_only() {
    let f = fixture();
    let near = |lat, lon, q: &str| f.index.search(q, Some((lat, lon)), 5).unwrap()[0].label.clone();
    assert_eq!(near(50.47, 4.83, "rue de l'eglise 5"), "Rue de l'Eglise 5, 5020 Flawinne");
    assert_eq!(near(50.26, 4.91, "rue de l'eglise 5"), "Rue de l'Église 5, 5500 Dinant");
    // An explicit town wins over the position.
    assert_eq!(near(50.47, 4.83, "rue de l'eglise 5 dinant"), "Rue de l'Église 5, 5500 Dinant");
}

#[test]
fn reverse_gives_the_closest_address() {
    let f = fixture();
    let hit = f.index.reverse(50.46405, 4.86505, 200.0).unwrap().unwrap();
    assert_eq!(hit.label, "Rue de Fer 12, 5000 Namur");
    assert!(f.index.reverse(50.0, 5.0, 200.0).unwrap().is_none());
    assert!(f.index.reverse(f64::NAN, 500.0, 200.0).unwrap().is_none());
    assert!(f.index.reverse(-89.9, -179.9, 200.0).unwrap().is_none());
}

#[test]
fn odd_input_is_harmless() {
    let f = fixture();
    let long = "a1 ".repeat(5000);
    for query in [
        "",
        "   ",
        "0",
        "99999999999999999999",
        "'\"%_*",
        "日本語",
        "🚌",
        "12",
        "\0",
        "rue",
        "xyzxyz",
        &long,
    ] {
        let hits = f.index.search(query, Some((f64::NAN, 1e300)), 10).unwrap();
        assert!(hits.len() <= 10);
    }
    assert!(f.index.search("rue", None, 0).unwrap().is_empty());
    assert!(f.first("xyzxyz").is_empty());
}

#[test]
fn a_damaged_file_is_refused() {
    let f = fixture();
    let mut bytes = std::fs::read(&f.path).unwrap();
    let other = f.path.with_extension("bad");
    std::fs::write(&other, &bytes[..bytes.len() - 1]).unwrap();
    assert!(AddressIndex::open(&other).is_err());
    bytes[200] ^= 1;
    std::fs::write(&other, &bytes).unwrap();
    assert!(AddressIndex::open(&other).is_err());
}

/// The checksum only says that the copy is complete: an index can be wrong and
/// carry the right one. Such a file is an error, or is harmless; never a panic.
#[test]
fn a_wrong_index_with_a_right_checksum_never_panics() {
    let f = fixture();
    let good = std::fs::read(&f.path).unwrap();
    let length = |i: usize| u64::from_le_bytes(good[16 + 8 * i..][..8].try_into().unwrap());
    let memory: u64 = (0..MEMORY_SECTIONS).map(length).sum();
    let memory = HEADER_LEN..HEADER_LEN + memory as usize;
    let other = f.path.with_extension("wrong");
    let (mut refused, mut used) = (0, 0);
    // The numbers of the index and those of its disk part, one after the other.
    for at in (HEADER_LEN..good.len() - 4).step_by(3) {
        for wrong in [u32::MAX, i32::MAX as u32, 0, 70_000] {
            let mut bytes = good.clone();
            bytes[at..at + 4].copy_from_slice(&wrong.to_le_bytes());
            let sum = checksum(&bytes[memory.clone()]);
            bytes[8..16].copy_from_slice(&sum.to_le_bytes());
            std::fs::write(&other, bytes).unwrap();
            let index = AddressIndex::open(&other).unwrap();
            if index.check().is_err() {
                refused += 1;
                continue;
            }
            used += 1;
            let _ = index.search("rue de fer 12 namur", Some((50.46, 4.86)), 5);
            let _ = index.reverse(50.464, 4.865, 250.0);
        }
    }
    assert!(refused > 100 && used > 100, "{refused} refused, {used} used");
    // An index without any cell, whose closing record is missing.
    let mut bytes = good[..HEADER_LEN].to_vec();
    bytes[16..].fill(0);
    bytes[8..16].copy_from_slice(&checksum(&[]).to_le_bytes());
    std::fs::write(&other, bytes).unwrap();
    let empty = AddressIndex::open(&other).unwrap();
    assert!(empty.check().is_err());
}

#[test]
fn parses_house_numbers() {
    let house = |q: &str| parse_query(q).into_iter().find_map(|w| w.house);
    let is = |number, suffix: &str| Some(House { number, suffix: suffix.to_owned() });
    assert_eq!(house("rue x 12 b"), is(12, "b"));
    assert_eq!(house("rue x 12bis namur"), is(12, "bis"));
    assert_eq!(house("12 l'eglise"), is(12, ""));
    assert_eq!(house("rue x"), None);
}

#[test]
fn word_costs_are_ordered() {
    let cost = |a, b| word_cost(a, b, true).unwrap_or(u16::MAX);
    assert!(cost("gare", "gare") < cost("gar", "gare"));
    assert!(cost("gar", "gare") < cost("gaer", "gare"));
    assert_eq!(cost("fer", "mer"), u16::MAX);
    assert_eq!(word_cost("12", "13", true), None);
}

/// Share of half-typed streets, without a town, that are found from a position
/// 3 to 12 km away: `(first, among the first five)`. Needs the real index:
/// `ADDRESS_INDEX=... cargo test --release half_typed -- --ignored --nocapture`.
#[test]
#[ignore = "needs the real index"]
fn half_typed_streets_near_the_user() {
    let index =
        AddressIndex::open(&PathBuf::from(std::env::var("ADDRESS_INDEX").unwrap())).unwrap();
    let mut seed = 7u64;
    let mut random = |below: usize| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) as usize % below
    };
    let (mut tried, mut first, mut five) = (0, 0, 0);
    let mut times = Vec::new();
    while tried < 1_000 {
        let street = index.street(random(index.street_count()));
        let name = index.string(street.names[0]).to_owned();
        let words = fold(&name);
        let Some((start, last)) = words.rsplit_once(' ').filter(|(_, l)| l.len() >= 6) else {
            continue;
        };
        tried += 1;
        let query = format!("{start} {}", &last[..last.len() / 2]);
        let away = 0.03 + random(90) as f64 / 1_000.0;
        let side = if random(2) == 0 { away } else { -away };
        let near = (f64::from(street.lat) / 1e5 + side, f64::from(street.lon) / 1e5 + away / 2.0);
        let started = std::time::Instant::now();
        let hits = index.search(&query, Some(near), 5).unwrap();
        times.push(started.elapsed());
        let place = hits.iter().position(|h| h.label.starts_with(&name));
        first += usize::from(place == Some(0));
        five += usize::from(place.is_some());
    }
    times.sort_unstable();
    println!("first {first}, five {five} of {tried}; p50 {:?}, p95 {:?}", times[500], times[950]);
}
