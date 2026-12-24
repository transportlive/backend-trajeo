use super::*;

#[test]
fn moves_come_back() {
    let mut out = Vec::new();
    let base = Spot { step: -1, lat: 5_000, lon: 400, delay: 3 };
    let mut spots = vec![base];
    for (step, lat, lon, delay) in
        [(1, 4, -6, 0), (1, -4, 6, 1), (1, 0, 0, -5), (3, 0, 0, 0), (1, 5, 0, 0), (1, 0, 7, -603)]
    {
        let last = spots[spots.len() - 1];
        spots.push(Spot {
            step: last.step + step,
            lat: last.lat + lat,
            lon: last.lon + lon,
            delay: last.delay + delay,
        });
    }
    write_run(&mut out, 7, 0, base.step, spots.len() - 1, &write_points(&spots));
    let run = Runs { input: &out, way: 0 }.next().unwrap();
    assert_eq!(run.way, 7);
    let mut read = vec![base];
    run.walk(|_, b| {
        read.push(b);
        true
    })
    .unwrap();
    assert_eq!(read, spots);
}

#[test]
fn a_header_comes_back() {
    let header = Header {
        start: 1_797_984_000,
        recorded: vec![0, 0x3fff_ffff, 5],
        routes: vec![String::new(), "R1".into()],
        ways: vec![
            Way { root: root_of(1_797_984_000, 9), route: 1, last: None },
            Way { root: root_of(1_797_983_100, 0), route: 0, last: Some(4) },
        ],
        tiles: BTreeMap::new(),
    };
    let mut writer = Writer { header, chunks: Vec::new() };
    writer.tile(tile_key(500, 266), b"abc").unwrap();
    writer.tile(tile_key(501, 2), b"defg").unwrap();
    let ways = writer.header.ways.clone();
    let segment = Segment::from_bytes(writer.finish().unwrap()).unwrap();
    assert_eq!((segment.header.start, segment.header.ways.clone()), (1_797_984_000, ways));
    assert_eq!(segment.header.recorded, [0, 0x3fff_ffff, 5]);
    assert_eq!(segment.tile(tile_key(501, 2)).unwrap().unwrap(), b"defg");
}
