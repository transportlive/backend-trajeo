use super::super::block::{Frame, Point, coarsen};
use super::*;
use crate::modules::vehicles::frame::{UNKNOWN_BYTE, UNKNOWN_DELAY};

/// Midnight UTC, on a Wednesday.
const T: i64 = 20_810 * DAY;

struct Random(u64);

impl Random {
    fn below(&mut self, limit: u64) -> u64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(11);
        (self.0 >> 33) % limit
    }

    fn unit(&mut self) -> f64 {
        self.below(1_000_000) as f64 / 1e6
    }
}

/// Frames of buses that wander, stand still, vanish and come back.
fn traffic(seed: u64, from: i64, to: i64, skip: impl Fn(i64) -> bool) -> Vec<Frame> {
    let mut random = Random(seed);
    let mut buses: Vec<(u32, f64, f64, f64, f64, i64)> = Vec::new();
    let mut next = 0;
    let mut frames = Vec::new();
    for time in (from..to).step_by(STEP_SECONDS as usize) {
        while buses.len() < 25 {
            next += 1;
            let turn = random.unit() * 6.3;
            let speed = random.unit() * 0.004;
            buses.push((
                next,
                50.0 + (random.unit() - 0.5) * 0.08,
                4.0 + (random.unit() - 0.5) * 0.12,
                turn.sin() * speed,
                turn.cos() * speed,
                time + 300 + random.below(5_000) as i64,
            ));
        }
        let mut frame = Frame { time: time as u32, points: Vec::new() };
        for (id, lat, lon, dy, dx, _) in &mut buses {
            if random.below(4) > 0 {
                (*lat, *lon) = (*lat + *dy, *lon + *dx);
            }
            if random.below(15) == 0 {
                continue;
            }
            let delay = match random.below(20) {
                0 => UNKNOWN_DELAY,
                n => n as i16 * 60 - 180,
            };
            frame.points.push(Point {
                vehicle: *id,
                lat5: (*lat * 1e5) as i32,
                lon5: (*lon * 1e5) as i32,
                time: time as u32,
                delay,
                bearing: UNKNOWN_BYTE,
                flags: 0,
            });
        }
        buses.retain(|b| b.5 > time);
        coarsen(&mut frame);
        if !skip(time) {
            frames.push(frame);
        }
    }
    frames
}

fn route(vehicle: u32) -> String {
    format!("tec:R{}", vehicle % 7)
}

fn import(history: &History, frames: &[Frame]) {
    let start = |f: &Frame| i64::from(f.time) - i64::from(f.time).rem_euclid(BLOCK_SECONDS);
    for block in frames.chunk_by(|a, b| start(a) == start(b)) {
        let ids = block.iter().flat_map(|f| &f.points).map(|p| (p.vehicle, route(p.vehicle)));
        history.import(start(&block[0]), block.to_vec(), ids.collect()).unwrap();
    }
}

type Row = (i64, String, Option<i16>);

/// The same answer without any index: follows each bus second by second.
fn slowly(frames: &[Frame], c: (f64, f64, f64), from: i64, to: i64) -> Vec<Row> {
    let mut last: HashMap<u32, (i64, f64, f64, i16)> = HashMap::new();
    let mut found: HashMap<(u32, u32), Row> = HashMap::new();
    // Nothing links the buses on both sides of a missing block.
    let (mut part, mut block) = (0, 0);
    for frame in frames {
        let time = i64::from(frame.time);
        part += u32::from(time / BLOCK_SECONDS > block + 1);
        block = time / BLOCK_SECONDS;
        for p in &frame.points {
            let (lat, lon) = (f64::from(p.lat5) / 1e5, f64::from(p.lon5) / 1e5);
            let before = last.insert(p.vehicle, (time, lat, lon, p.delay));
            let before = before.filter(|b| time - b.0 <= 120);
            let (t0, lat0, lon0, d0) = before.unwrap_or((time, lat, lon, p.delay));
            for t in t0.max(from)..=time.min(to) {
                let share = if time > t0 { (t - t0) as f64 / (time - t0) as f64 } else { 0.0 };
                let at = (lat0 + (lat - lat0) * share, lon0 + (lon - lon0) * share);
                let (dy, dx) = (at.0 - c.0, (at.1 - c.1) * c.0.to_radians().cos());
                let meters = dy.hypot(dx) * 111_195.0;
                if !found.contains_key(&(p.vehicle, part)) && meters <= c.2 {
                    let minutes = [d0, p.delay].into_iter().find(|d| *d != UNKNOWN_DELAY);
                    found.insert((p.vehicle, part), (t, route(p.vehicle), minutes.map(|d| d / 60)));
                }
            }
        }
    }
    let mut rows: Vec<Row> = found.into_values().collect();
    rows.sort();
    rows
}

fn quickly(history: &History, c: (f64, f64, f64), from: i64, to: i64) -> Vec<Row> {
    let circle = Circle::new(c.0, c.1, c.2).unwrap();
    let found = history.passages(&circle, from, to, &[], &AtomicBool::new(false)).unwrap();
    let row = |p: &Passage| (p.time, found.routes[p.route as usize].clone(), p.delay);
    let mut rows: Vec<Row> = found.list.iter().map(row).collect();
    rows.sort();
    rows
}

/// Same trips; the exact method finds a bus up to a second earlier, and very
/// short crossings that fall between two seconds. A bus that stands in the
/// circle when the period starts has the delay of the moment it stopped, as
/// the points in between are not kept. An unknown delay is replaced by that
/// of the next frame.
fn compare(history: &History, frames: &[Frame], seed: u64) -> usize {
    let mut random = Random(seed);
    let (first, last) = (frames[0].time, frames[frames.len() - 1].time);
    let mut total = 0;
    for _ in 0..40 {
        let c = (
            50.0 + (random.unit() - 0.5) * 0.06,
            4.0 + (random.unit() - 0.5) * 0.09,
            100.0 + random.unit() * random.unit() * 4_900.0,
        );
        let a = i64::from(first) + random.below(u64::from(last - first)) as i64;
        let b = i64::from(first) + random.below(u64::from(last - first)) as i64;
        let (from, to) = (a.min(b), a.max(b));
        let (slow, quick) = (slowly(frames, c, from, to), quickly(history, c, from, to));
        total += slow.len();
        let mut rest = quick.clone();
        for row in &slow {
            let same = |q: &Row| {
                q.1 == row.1
                    && (q.2 == row.2 || row.0 == from || row.2.is_none())
                    && (0..=1).contains(&(row.0 - q.0))
            };
            let at = rest.iter().position(same);
            assert!(at.is_some(), "missing {row:?} in {c:?} {from}..{to}: {quick:?}");
            rest.remove(at.unwrap());
        }
        assert!(rest.len() <= 1 + slow.len() / 50, "too many: {rest:?} for {slow:?}");
    }
    total
}

#[test]
fn passages_agree_with_a_slow_count_at_every_stage_of_the_index() {
    let dir = tempfile::tempdir().unwrap();
    let history = History::open(dir.path(), i64::MAX).unwrap();
    // Two hours before midnight to three after, with an interruption.
    let hole = |t: i64| (T + 1_500..T + 2_700).contains(&t);
    let frames = traffic(5, T - 2 * HOUR, T + 3 * HOUR, hole);
    let (early, late) = frames.split_at(200);
    import(&history, &early[..early.len() - early.len() % 30]);
    assert!(compare(&history, &early[..180], 1) > 100, "blocks only");
    import(&history, &frames[180..]);
    let _ = late;
    let files = || history.zones.list().len();
    assert_eq!(files(), 0);
    let stop = AtomicBool::new(false);
    let circle = Circle::new(50.0, 4.0, 1_000.0).unwrap();
    let all = history.passages(&circle, T - DAY, T + DAY, &[], &stop);
    assert!(matches!(all, Err(ZoneError::NotReady)), "too much to read directly");
    history.index(T - 2 * HOUR).unwrap();
    assert_eq!(files(), 4, "one joined day, then three hours");
    assert!(compare(&history, &frames, 2) > 300, "hours and days");
    history.index(T - 2 * HOUR).unwrap();
    assert_eq!(files(), 4, "nothing left to do");
    // After a restart.
    drop(history);
    let history = History::open(dir.path(), i64::MAX).unwrap();
    compare(&history, &frames, 3);
    stop.store(true, Ordering::Relaxed);
    let stopped = history.passages(&circle, T - DAY, T + DAY, &[], &stop);
    assert!(matches!(stopped, Err(ZoneError::Stopped)));
}

#[test]
fn routes_coverage_and_retention() {
    let dir = tempfile::tempdir().unwrap();
    let history = History::open(dir.path(), i64::MAX).unwrap();
    let hole = |t: i64| (T + 900..T + 1_800).contains(&t);
    let frames = traffic(9, T, T + 26 * HOUR, hole);
    import(&history, &frames);
    history.index(T).unwrap();
    let circle = Circle::new(50.0, 4.0, 4_000.0).unwrap();
    let go = AtomicBool::new(false);
    let ask =
        |from, to, routes: &[String]| history.passages(&circle, from, to, routes, &go).unwrap();
    let all = ask(T, T + 26 * HOUR, &[]);
    let one = ask(T, T + 26 * HOUR, &["tec:R3".to_owned()]);
    assert_eq!(one.routes, ["tec:R3"]);
    let r3 = all.routes.iter().position(|r| r == "tec:R3").unwrap() as u32;
    assert_eq!(one.list.len(), all.list.iter().filter(|p| p.route == r3).count());
    let steps = |p: &Passages| p.recorded.iter().map(|(_, m)| m.count_ones()).sum::<u32>();
    assert_eq!(steps(&all), 26 * 120 - 30, "fifteen minutes are missing");
    assert_eq!(steps(&ask(T + 60, T + 120, &[])), 3);
    // A question outside the recording.
    assert!(ask(T - 500, T - 100, &[]).recorded.is_empty() && ask(T + 9, T, &[]).list.is_empty());

    // Two hours are past retention: the day is cut, the rest is unchanged.
    let limit = T + 2 * HOUR;
    let before = ask(limit + 600, T + 26 * HOUR, &[]);
    history.purge(limit).unwrap();
    history.index(limit).unwrap();
    assert_eq!(history.zones.list()[0].0, limit);
    assert_eq!(ask(limit + 600, T + 26 * HOUR, &[]).list.len(), before.list.len());
    assert!(ask(T, limit - 120, &[]).list.is_empty());
    history.purge(T + 40 * HOUR).unwrap();
    history.index(T + 40 * HOUR).unwrap();
    assert!(history.zones.list().is_empty());
}

#[test]
fn a_damaged_segment_does_not_hide_the_others() {
    let dir = tempfile::tempdir().unwrap();
    let history = History::open(dir.path(), i64::MAX).unwrap();
    import(&history, &traffic(3, T, T + 3 * HOUR, |_| false));
    history.index(T).unwrap();
    fs::write(history.zones.path(T, T + HOUR), "damaged").unwrap();
    let circle = Circle::new(50.0, 4.0, 5_000.0).unwrap();
    let found = history.passages(&circle, T, T + 3 * HOUR, &[], &AtomicBool::new(false)).unwrap();
    assert!(!found.list.is_empty());
    assert_eq!(found.recorded[0].0, T + HOUR, "the lost hour is not called empty");
}

/// One damaged hour stopped the joining of every later day, and the purge.
#[test]
fn a_damaged_hour_is_set_aside_and_indexed_again() {
    let dir = tempfile::tempdir().unwrap();
    let history = History::open(dir.path(), i64::MAX).unwrap();
    import(&history, &traffic(3, T, T + 23 * HOUR, |_| false));
    history.index(T).unwrap();
    let hours = history.zones.list();
    assert_eq!(hours.len(), 23);
    fs::write(history.zones.path(T, T + HOUR), "damaged").unwrap();
    // The head is good, a later part is not.
    let path = history.zones.path(T + HOUR, T + 2 * HOUR);
    let mut bytes = fs::read(&path).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 0x55;
    fs::write(&path, bytes).unwrap();
    import(&history, &traffic(4, T + 24 * HOUR, T + 48 * HOUR, |_| false));
    history.index(T).unwrap();
    assert!(path.with_extension("damaged").is_file());
    assert!(history.zones.list().iter().any(|(s, e)| e - s > 20 * HOUR), "the next day is joined");
    history.index(T).unwrap();
    assert!(history.zones.list()[0].1 - T > 20 * HOUR, "then this one, nothing lost");
}
