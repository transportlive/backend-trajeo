#![allow(clippy::unwrap_used)]

use super::*;
use crate::core::geo::Track;

fn p(lat: f64, lon: f64) -> Point5 {
    Point5::from_degrees(lat, lon)
}

fn far(line: &[Point5], point: Point5) -> f64 {
    Track::new(line).project(point, 0.0, f64::INFINITY).unwrap().offset
}

/// A main line to the east, and a branch from its middle to the north.
fn junction() -> Tracks {
    vec![vec![p(50.0, 4.0), p(50.0, 4.1)], vec![p(50.0, 4.05), p(50.005, 4.06), p(50.05, 4.06)]]
}

#[test]
fn a_train_follows_the_rails() {
    let (start, north) = (p(50.0001, 4.0), p(50.05, 4.0601));
    let rails = Rails::new(junction(), [start, north].into_iter());
    let line = rails.way(&[start, north]).unwrap();
    assert!(far(&line, p(50.0, 4.049)) < 5.0 && far(&line, p(50.02, 4.06)) < 5.0, "{line:?}");
    let back = rails.way(&[north, start]).unwrap();
    assert!(far(&back, p(50.0, 4.02)) < 5.0);
    let length = |line: &[Point5]| Track::new(line).length();
    assert!((length(&line) - length(&back)).abs() < 20.0);
}

#[test]
fn a_train_does_not_turn_round_on_the_way() {
    // From the east, the branch would be taken backwards: too sharp a turn.
    let (east, north) = (p(50.0, 4.1), p(50.05, 4.06));
    let rails = Rails::new(junction(), [east, north].into_iter());
    let line = rails.way(&[east, north]).unwrap();
    let direct = Track::new(&[east, p(50.0, 4.05), p(50.005, 4.06), north]).length();
    assert!(Track::new(&line).length() < direct + 100.0, "only the cost is higher");
}

#[test]
fn beyond_the_rails_the_line_is_straight() {
    let (start, abroad, further) = (p(50.0, 4.0), p(50.0, 4.3), p(50.0, 4.5));
    let rails = Rails::new(junction(), [start, abroad, further].into_iter());
    for stops in [vec![start, abroad, further], vec![further, abroad, start]] {
        let line = rails.way(&stops).unwrap();
        assert_eq!((line.first(), line.last()), (stops.first(), stops.last()));
        assert!(far(&line, p(50.0, 4.1)) < 5.0);
    }
    assert_eq!(rails.way(&[abroad, further]), None);
}

#[test]
fn the_export_is_read_and_packed() {
    let text = br#"{"type":"FeatureCollection","features":[
        {"geometry":{"type":"LineString","coordinates":[[4.0,50.0,1.5],[4.1,50.0]]},
         "properties":{"exploitation":"In operation"}},
        {"geometry":{"type":"MultiLineString","coordinates":[[[4.0,50.1],[4.1,50.1]]]},
         "properties":{"exploitation":"In operation"}},
        {"geometry":{"type":"Point","coordinates":[4.0,50.0]},
         "properties":{"exploitation":"In operation"}},
        {"geometry":null,"properties":{"exploitation":"In operation"}},
        {"geometry":{"type":"LineString","coordinates":[[4.0,50.0],[4.1,50.0]]},
         "properties":{"exploitation":"Out of service"}}]}"#;
    let tracks = from_geojson(text).unwrap();
    assert_eq!(tracks.len(), 2);
    let packed = pack(&tracks).unwrap();
    assert_eq!(unpack(&packed).unwrap(), tracks);
    assert!(unpack(&packed[..packed.len() - 4]).is_err());
    let metres = br#"{"features":[{"geometry":{"type":"LineString",
        "coordinates":[[215324.4,181279.6],[215380.7,181261.5]]},
        "properties":{"exploitation":"In operation"}}]}"#;
    assert!(from_geojson(metres).is_err(), "Lambert coordinates are refused");
}

/// Brussels-Luxembourg, Ottignies, Gembloux, Namur: line 161.
#[test]
fn the_tracks_of_belgium_lead_from_brussels_to_namur() {
    let stops =
        [p(50.83887, 4.37449), p(50.67365, 4.56936), p(50.57031, 4.69204), p(50.46878, 4.86222)];
    let rails = Rails::new(unpack(BELGIUM).unwrap(), stops.into_iter());
    let line = rails.way(&stops).unwrap();
    let length = Track::new(&line).length();
    assert!((55_000.0..65_000.0).contains(&length), "{length}");
    for stop in stops {
        assert!(far(&line, stop) < 100.0);
    }
    let mut back = stops;
    back.reverse();
    let other = Track::new(&rails.way(&back).unwrap()).length();
    assert!((length - other).abs() < 500.0, "{length} {other}");
}
