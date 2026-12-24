//! Small hand-made network shared by unit and integration tests.
//!
//! Line R1 runs east along 50.00 N: A (4.00), B (4.01), C (4.02), D (4.03).
//! Line R2 runs north along 4.02 E: C2 (50.001), E (50.03), F (50.05).
//! C and C2 belong to the same station. 2026-12-23 is a Wednesday.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::HashMap;

use crate::carriers::merge::merge;
use crate::carriers::{Carrier, Registry, tec};
use crate::core::time::Day;
use crate::timetable::Timetable;
use crate::timetable::build::{Report, build};

/// 2026-12-23.
pub const DAY: Day = 20_810;

pub fn fixture() -> HashMap<&'static str, String> {
    let file = |lines: &str| lines.to_owned();
    HashMap::from([
        (
            "feed_info.txt",
            file("feed_version,feed_end_date,feed_start_date\n20261222, 20270105, 20261222\n"),
        ),
        (
            "routes.txt",
            file(
                "route_type,route_id,route_short_name,route_long_name,route_color,route_text_color\n\
            3,gr:tec:R1,1,Gare - Église,FFCD00,000000\n\
            3,gr:tec:R2,2,Centre - Hôpital,FFCD00,000000\n",
            ),
        ),
        (
            "stops.txt",
            file(
                "stop_name,stop_id,stop_lat,stop_lon,location_type,parent_station,wheelchair_boarding\n\
            NAMUR Gare,gs:tec:A,50.0,4.0,0,tec:s-a,1\n\
            NAMUR Marché,gs:tec:B,50.0,4.01,0,tec:s-b,2\n\
            NAMUR Église,gs:tec:C,50.0,4.02,0,tec:s-c,1\n\
            NAMUR Église,gs:tec:C2,50.001,4.02,0,tec:s-c,1\n\
            NAMUR Parc,gs:tec:D,50.0,4.03,0,tec:s-d,0\n\
            NAMUR Citadelle,gs:tec:E,50.03,4.02,0,tec:s-e,0\n\
            NAMUR Hôpital,gs:tec:F,50.05,4.02,0,tec:s-f,0\n\
            NAMUR Gare,tec:s-a,50.0,4.0,1,,\n\
            NAMUR Marché,tec:s-b,50.0,4.01,1,,\n\
            NAMUR Église,tec:s-c,50.0005,4.02,1,,\n\
            NAMUR Parc,tec:s-d,50.0,4.03,1,,\n\
            NAMUR Citadelle,tec:s-e,50.03,4.02,1,,\n\
            NAMUR Hôpital,tec:s-f,50.05,4.02,1,,\n",
            ),
        ),
        (
            "calendar.txt",
            file(
                "end_date,friday,monday,saturday,service_id,start_date,sunday,thursday,tuesday,wednesday\n\
            20270320,1,1,0,week,20261220,0,1,1,1\n",
            ),
        ),
        (
            "calendar_dates.txt",
            file(
                "date,exception_type,service_id\n\
            20261225,2,week\n20261226,1,extra\n20261227,1,week\n",
            ),
        ),
        // Points out of order, on purpose.
        (
            "shapes.txt",
            file(
                "shape_dist_traveled,shape_id,shape_pt_lat,shape_pt_lon,shape_pt_sequence\n\
            ,one,50.0,4.03,30\n,two,50.001,4.02,1\n,one,50.0,4.0,10\n,two,50.05,4.02,2\n,one,50.0,4.015,20\n",
            ),
        ),
        (
            "trips.txt",
            file(
                "route_id,service_id,trip_id,shape_id,trip_headsign,direction_id\n\
            gr:tec:R1,week,gt:tec:1-A,one,Parc,0\n\
            gr:tec:R1,week,gt:tec:2-A,one,Parc,0\n\
            gr:tec:R2,week,gt:tec:3-A,two,Hôpital,0\n\
            gr:tec:R2,week,gt:tec:4-A,two,Hôpital,0\n\
            gr:tec:R1,week,gt:tec:1-N,one,Parc,0\n\
            gr:tec:R1,extra,gt:tec:1-X,one,Parc,0\n",
            ),
        ),
        // Rows of a trip are scattered and unsorted, on purpose.
        (
            "stop_times.txt",
            file(
                "arrival_time,departure_time,drop_off_type,pickup_type,stop_id,stop_sequence,trip_id\n\
            08:02:00,08:02:00,0,0,gs:tec:B,2,gt:tec:1-A\n\
            08:06:00,08:06:00,0,0,gs:tec:D,4,gt:tec:1-A\n\
            08:30:00,08:30:00,0,0,gs:tec:A,1,gt:tec:2-A\n\
            08:32:00,08:32:00,0,0,gs:tec:B,2,gt:tec:2-A\n\
            08:34:00,08:34:00,0,0,gs:tec:C,3,gt:tec:2-A\n\
            08:36:00,08:36:00,0,0,gs:tec:D,4,gt:tec:2-A\n\
            08:00:00,08:00:00,0,0,gs:tec:A,1,gt:tec:1-A\n\
            08:04:00,08:04:00,0,0,gs:tec:C,3,gt:tec:1-A\n\
            08:08:00,08:08:00,0,0,gs:tec:C2,1,gt:tec:3-A\n\
            08:12:00,08:13:00,0,1,gs:tec:E,2,gt:tec:3-A\n\
            08:17:00,08:17:00,0,0,gs:tec:F,3,gt:tec:3-A\n\
            08:38:00,08:38:00,0,0,gs:tec:C2,1,gt:tec:4-A\n\
            08:42:00,08:43:00,0,1,gs:tec:E,2,gt:tec:4-A\n\
            08:47:00,08:47:00,0,0,gs:tec:F,3,gt:tec:4-A\n\
            25:00:00,25:00:00,0,0,gs:tec:A,1,gt:tec:1-N\n\
            25:02:00,25:02:00,0,0,gs:tec:B,2,gt:tec:1-N\n\
            25:04:00,25:04:00,0,0,gs:tec:C,3,gt:tec:1-N\n\
            25:06:00,25:06:00,0,0,gs:tec:D,4,gt:tec:1-N\n\
            09:00:00,09:00:00,0,0,gs:tec:A,1,gt:tec:1-X\n\
            09:02:00,09:02:00,0,0,gs:tec:B,2,gt:tec:1-X\n\
            09:04:00,09:04:00,0,0,gs:tec:C,3,gt:tec:1-X\n\
            09:06:00,09:06:00,0,0,gs:tec:D,4,gt:tec:1-X\n",
            ),
        ),
    ])
}

/// The timetable of the first carrier, made from some files, as the only one of
/// the network.
///
/// # Panics
/// When the files are not a valid timetable.
pub fn network_of(mut files: HashMap<&'static str, String>) -> (Timetable, Report) {
    let import = tec::Tec.import();
    let (part, report) = build(&mut files, &import, None).expect("valid files");
    (merge(vec![part], DAY).expect("a valid network"), report)
}

/// # Panics
/// When the fixture is broken.
pub fn build_fixture() -> (Timetable, Report) {
    network_of(fixture())
}

pub fn line_timetable() -> Timetable {
    build_fixture().0
}

/// All the carriers, as in production.
///
/// # Panics
/// Never: an empty list is valid.
pub fn carriers() -> Registry {
    Registry::enabled(&[]).expect("all of them")
}
