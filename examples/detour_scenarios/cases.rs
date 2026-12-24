//! The families of cases, and what should come out of each.

use bus_backend::core::geo::{Point5, Track};
use bus_backend::core::time::{Day, service_origin};
use bus_backend::modules::detours::detector::Detector;
use bus_backend::modules::detours::detector::branch::Branch;
use bus_backend::modules::detours::detector::geometry::{locate, samples, to_line};
use bus_backend::modules::detours::detector::habits::shape_hash;
use bus_backend::modules::detours::model::{Fix, State};
use bus_backend::timetable::Timetable;

use crate::world::{Closure, Random, Run, around, road_of, trips_through};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Family {
    Closed,
    OneWay,
    Two,
    FirstDay,
    Night,
    LostBus,
    TwoLostBuses,
    Noise,
    WrongShape,
    Depot,
    Terminus,
    SomeOnly,
}
use Family::*;

const FAMILIES: [Family; 12] = [
    Closed,
    OneWay,
    Two,
    FirstDay,
    Night,
    LostBus,
    TwoLostBuses,
    Noise,
    WrongShape,
    Depot,
    Terminus,
    SomeOnly,
];

#[derive(Default)]
struct Score {
    cases: usize,
    expected: usize,
    found: usize,
    wrong: usize,
    ended: usize,
    to_end: usize,
    delays: Vec<f64>,
    trips: Vec<f64>,
    end_delays: Vec<f64>,
    errors: Vec<f64>,
}

fn quantile(values: &mut [f64], share: f64) -> f64 {
    values.sort_by(f64::total_cmp);
    values.get(((values.len() as f64 - 1.0) * share).round() as usize).copied().unwrap_or(f64::NAN)
}

/// Marks what is driven on a usual day, except a part that nobody drives.
fn learn(
    detector: &mut Detector,
    t: &Timetable,
    trips: &[u32],
    day: Day,
    except: Option<&Closure>,
) {
    let mut patterns: Vec<u32> = trips.iter().map(|x| t.pattern_of(*x).shape).collect();
    patterns.sort_unstable();
    patterns.dedup();
    for shape in patterns {
        let points = t.shape(shape);
        let (track, hash) = (Track::new(&points), shape_hash(&points));
        let gap = except.and_then(|c| {
            let back: Vec<_> = c.road.iter().rev().map(|(p, h)| (*p, (h + 180) % 360)).collect();
            locate(&c.road, &track, 25.0).or_else(|| locate(&back, &track, 25.0))
        });
        let mut along = 0.0;
        while along < track.length() {
            if gap.is_none_or(|(from, to)| along < from || along > to) {
                detector.habits.note(hash, along, day - 1);
            }
            along += 90.0;
        }
    }
}

/// Is it at the place of this closure?
fn is_there(branch: &Branch, road: &[(Point5, u16)]) -> bool {
    let skipped = branch.skipped();
    let near = road.iter().filter(|(p, _)| to_line(*p, &skipped).0 < 40.0).count();
    near * 10 >= road.len() * 7
}

fn path_error(branch: &Branch, truth: &[Point5]) -> f64 {
    let track = Track::new(&branch.path);
    let all = samples(&track, 0.0, track.length(), 25.0);
    all.iter().map(|(p, _)| to_line(*p, truth).0).sum::<f64>() / all.len().max(1) as f64
}

struct Case {
    runs: Vec<Run>,
    closures: Vec<Closure>,
    all: Vec<u32>,
}

/// Draws a place and its vehicles until the family makes sense there.
fn draw(
    t: &Timetable,
    day: Day,
    active: &[u32],
    family: Family,
    random: &mut Random,
) -> Option<(Case, i64)> {
    let hour = if family == Night { 21.5 } else { random.between(6.0, 17.0) };
    let start = service_origin(day) + (hour * 3_600.0) as i64;
    let trip = active[random.below(active.len())];
    let mut road = road_of(t, trip, random)?;
    let track = Track::new(&t.shape(t.pattern_of(trip).shape));
    let mut way = around(&road, random);
    if family == Depot {
        // To the depot, and never back.
        road = samples(&track, track.length() * 0.6, track.length(), 60.0);
        way = around(&road, random);
        way.truncate(4);
    } else if family == Terminus {
        road = samples(&track, (track.length() - 500.0).max(0.0), track.length(), 50.0);
        way = around(&road, random);
        way.pop();
    }
    let is_end = matches!(family, Depot | Terminus);
    let is_apart = |line: &[Point5]| {
        let shape = t.shape(t.pattern_of(trip).shape);
        let inside = &line[1..line.len() - usize::from(!is_end)];
        let points = Track::new(inside);
        samples(&points, 0.0, points.length(), 40.0)
            .iter()
            .all(|(p, _)| to_line(*p, &shape).0 > 80.0)
    };
    if !is_apart(&way) {
        return None;
    }
    let until = if family == Night { start + 86_400 } else { start + 3 * 3_600 };
    let make = |road: Vec<(Point5, u16)>, around: Vec<Point5>| Closure {
        road,
        around,
        from: start,
        until,
        one_way: matches!(family, OneWay | Depot | Terminus),
        to_end: is_end,
    };
    let mut closures = vec![make(road.clone(), way)];
    if family == Two {
        let from = locate(&road, &track, 25.0)?.1 + 900.0;
        (from + 1_800.0 < track.length()).then_some(())?;
        let second = samples(&track, from, from + 700.0, 50.0);
        let other = around(&second, random);
        is_apart(&other).then_some(())?;
        closures.push(make(second, other));
    }
    let trips = trips_through(t, active, &road);
    let origin = service_origin(day);
    let is_near = |trip: &u32| {
        let begins = origin + i64::from(t.departure(*trip, 0));
        (start - 4_500..start + 5 * 3_600).contains(&begins)
    };
    let trips: Vec<u32> = trips.into_iter().filter(is_near).collect();
    let mut runs = Vec::new();
    let mut lost = 0;
    for &trip in &trips {
        let plain = Run::new(t, trip, day, &[], random);
        let run = match family {
            Noise => plain,
            LostBus | TwoLostBuses => {
                let limit = if family == LostBus { 1 } else { 2 };
                // Each one its own way.
                let own = Closure { around: around(&road, random), ..closures[0].clone() };
                let run = Run::new(t, trip, day, &[own], random);
                lost += usize::from(run.is_diverted);
                if run.is_diverted && lost > limit { plain } else { run }
            }
            WrongShape => {
                let always = Closure { from: 0, until: i64::MAX, ..closures[0].clone() };
                Run::new(t, trip, day, &[always], random)
            }
            // Every other vehicle is a short run or another service.
            SomeOnly if random.unit() < 0.6 => plain,
            _ => Run::new(t, trip, day, &closures, random),
        };
        runs.push(run);
    }
    let diverted = runs.iter().filter(|r| r.is_diverted).count();
    let wanted = match family {
        Noise => runs.len() >= 5,
        LostBus => diverted == 1,
        TwoLostBuses => diverted == 2,
        _ => diverted >= 3,
    };
    wanted.then_some((Case { runs, closures, all: trips }, start))
}

fn play(
    t: &Timetable,
    day: Day,
    case: &mut Case,
    start: i64,
    family: Family,
    score: &mut Score,
    random: &mut Random,
) {
    let mut detector = Detector::default();
    if family != FirstDay {
        let except = (family == WrongShape).then(|| &case.closures[0]);
        learn(&mut detector, t, &case.all, day, except);
    }
    let expected = matches!(family, Closed | OneWay | Two | FirstDay | Night);
    let count = if family == Two { 2 } else { 1 };
    let canyon = if family == Noise { 0.12 } else { 0.0 };
    let last = start + if family == Night { 9 * 3_600 } else { 6 * 3_600 };
    let mut shown = vec![None::<i64>; case.closures.len()];
    let mut over = vec![None::<i64>; case.closures.len()];
    let (mut wrong, mut now) = (false, start - 4_500);
    let mut nearest = vec![String::new(); case.closures.len()];
    let mut most = vec![0; case.closures.len()];
    while now < last {
        let fixes: Vec<Fix> = case
            .runs
            .iter_mut()
            .filter(|run| run.begins() <= now && !run.is_over(now))
            .filter_map(|run| run.fix(now, random, canyon))
            .collect();
        if detector.observe(t, fixes.into_iter(), now, &|_| false) {
            for branch in detector.branches.iter().filter(|b| b.is_shown()) {
                let place = case.closures.iter().position(|c| is_there(branch, &c.road));
                match place.filter(|_| expected) {
                    Some(at) => {
                        if shown[at].is_none() {
                            shown[at] = Some(now);
                        }
                        if branch.state == State::Over && over[at].is_none() {
                            over[at] = Some(now);
                            score.errors.push(path_error(branch, &case.closures[at].around));
                        }
                    }
                    None if !wrong => {
                        wrong = true;
                        if std::env::var_os("VERBOSE").is_some() {
                            println!(
                                "  {family:?}: wrong at {} m, {} trips, skipped {:.0?}, lines {:?}",
                                branch.exit.0,
                                branch.trips,
                                branch.section(),
                                branch.lines
                            );
                        }
                    }
                    None => {}
                }
            }
        }
        for branch in &detector.branches {
            for (at, closure) in case.closures.iter().enumerate() {
                let trips = branch.trips_since(0);
                if trips > most[at] && is_there(branch, &closure.road) {
                    most[at] = trips;
                    nearest[at] = format!("{trips} together, known {}", branch.is_known);
                }
            }
        }
        now += 20;
    }
    if std::env::var_os("VERBOSE").is_some() && expected && shown.contains(&None) {
        for b in &detector.branches {
            println!(
                "    {:?} exit {:.0?} back {:.0?}, {} trips, path of {}, known {}, detour {}",
                b.lines.iter().map(|l| (&l.0.route_id, l.0.direction)).collect::<Vec<_>>(),
                b.exit,
                b.back,
                b.trips,
                b.path.len(),
                b.is_known,
                b.detour
            );
        }
    }
    score.cases += 1;
    score.wrong += usize::from(wrong);
    if !expected {
        return;
    }
    for at in 0..count {
        let closure = &case.closures[at];
        let single = std::slice::from_ref(closure);
        // The time at which each vehicle left the road, from the simulation.
        let mut passes: Vec<(i64, i64)> = case
            .runs
            .iter()
            .filter(|r| r.is_diverted)
            .map(|r| Run::new(t, r.trip, day, single, &mut Random(1)).shifted_to(r))
            .filter(|p| p.0 != 0)
            .collect();
        passes.sort_unstable();
        if passes.len() < 3 {
            continue;
        }
        score.expected += 1;
        let Some(at_time) = shown[at] else {
            if std::env::var_os("VERBOSE").is_some() {
                println!(
                    "  {family:?}: missed, {} vehicles, {:.0} m of road, back {:.0} min before the end; {}",
                    passes.len(),
                    closure.road.len() as f64 * 50.0,
                    (last - passes[2].1) as f64 / 60.0,
                    nearest[at],
                );
            }
            continue;
        };
        score.found += 1;
        score.delays.push((at_time - passes[0].0) as f64 / 60.0);
        score.trips.push(passes.iter().filter(|p| p.0 <= at_time).count() as f64);
        if family == Night {
            // Nobody drives there at night: it must not be called over.
            score.to_end += 1;
            score.ended += usize::from(over[at].is_none());
            continue;
        }
        let after = case.runs.iter().filter(|r| !r.is_diverted && r.begins() > closure.until - 600);
        if after.count() >= 6 {
            score.to_end += 1;
            if let Some(end) = over[at] {
                score.ended += 1;
                score.end_delays.push((end - closure.until) as f64 / 60.0);
            }
        }
    }
}

pub fn run(t: &Timetable, day: Day, active: &[u32], count: usize) {
    println!(
        "family        cases expected found wrong | first bus -> shown, min (p50 p90), buses | ended, min after the end (p50) | path error m (p50 p90)"
    );
    let (mut expected, mut found, mut wrong) = (0, 0, 0);
    for family in FAMILIES {
        let mut random = Random(0x5eed + family as u64);
        let mut score = Score::default();
        let mut tries = 0;
        while score.cases < count && tries < count * 400 {
            tries += 1;
            if let Some((mut case, start)) = draw(t, day, active, family, &mut random) {
                play(t, day, &mut case, start, family, &mut score, &mut random);
            }
        }
        println!(
            "{:<13} {:>5} {:>8} {:>5} {:>5} | {:>5.1} {:>5.1} {:>4.0} | {}/{} {:>5.1} | {:>4.0} {:>4.0}",
            format!("{family:?}"),
            score.cases,
            score.expected,
            score.found,
            score.wrong,
            quantile(&mut score.delays, 0.5),
            quantile(&mut score.delays, 0.9),
            quantile(&mut score.trips, 0.5),
            score.ended,
            score.to_end,
            quantile(&mut score.end_delays, 0.5),
            quantile(&mut score.errors, 0.5),
            quantile(&mut score.errors, 0.9),
        );
        expected += score.expected;
        found += score.found;
        wrong += score.wrong;
    }
    println!(
        "recall {:.3} ({found}/{expected}), precision {:.3} ({wrong} wrong)",
        found as f64 / expected as f64,
        found as f64 / (found + wrong) as f64
    );
}
