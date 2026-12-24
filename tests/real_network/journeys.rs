//! Journeys across the carriers.

use super::*;

const NAMUR: (f64, f64) = (50.4646, 4.8661);
const ATOMIUM: (f64, f64) = (50.8949, 4.3415);
const GHENT: (f64, f64) = (51.0536, 3.7253);
const ANTWERP: (f64, f64) = (51.2203, 4.4015);
const CHARLEROI: (f64, f64) = (50.4114, 4.4446);
/// Next to the stop Delporte of the STIB.
const ETTERBEEK: (f64, f64) = (50.8245, 4.3860);

fn request(from: (f64, f64), to: (f64, f64), time: i64, arrive_by: bool) -> Request {
    let position = |(lat, lon)| Position { lat, lon };
    Request {
        from: position(from),
        to: position(to),
        time,
        arrive_by,
        max_walk_meters: itinerary::DEFAULT_WALK_METERS,
        selection: Selection::default(),
    }
}

fn scratch(t: &Timetable) -> Scratch {
    Scratch::new(t.stops.len(), t.patterns.len())
}

/// Finds a ride again in the timetable, without the help of the planner.
fn check_ride(state: &LiveState, leg: &Leg) {
    let t = &state.timetable;
    let trip = t.find_trip(leg.trip_id.as_ref().unwrap()).expect("a trip of the timetable");
    let pattern = t.pattern_of(trip);
    let route = t.route_of(trip);
    assert_eq!(leg.route_id.as_deref(), Some(t.text(route.id)));
    let carrier = leg.carrier_id.as_deref().unwrap();
    assert!(t.text(route.id).starts_with(&format!("{carrier}:")));
    let scheduled = (leg.scheduled_departure.unwrap(), leg.scheduled_arrival.unwrap());
    let station = |stop: u32| {
        let stop = &t.stops[stop as usize];
        if stop.parent == u32::MAX {
            t.text(stop.id)
        } else {
            t.text(t.stops[stop.parent as usize].id)
        }
    };
    let same_place = |position: u32, id: &str| {
        let stop = t.find_stop(id).unwrap();
        station(t.stop_at(pattern, position)) == station(stop)
    };
    // Some lines pass twice at a stop.
    let runs = |day: Day| {
        let origin = service_origin(day);
        let at = |p: u32| {
            origin + i64::from(t.departure(trip, p)) == scheduled.0
                && same_place(p, leg.from.stop_id.as_ref().unwrap())
        };
        let end = |p: u32| {
            origin + i64::from(t.arrival(trip, p)) == scheduled.1
                && same_place(p, leg.to.stop_id.as_ref().unwrap())
        };
        t.trip_runs_on(trip, day)
            && (0..pattern.stop_count).any(|a| at(a) && (a + 1..pattern.stop_count).any(end))
    };
    let today = local_day(scheduled.0);
    assert!(runs(today) || runs(today - 1), "{:?} is not in the timetable", leg.trip_id);
    assert!(leg.departure <= leg.arrival);
}

fn check(state: &LiveState, journey: &Itinerary, request: &Request) {
    let t = &state.timetable;
    let legs = &journey.legs;
    assert!(legs.windows(2).all(|w| w[0].arrival <= w[1].departure));
    if request.arrive_by {
        assert!(journey.arrival <= request.time);
    } else {
        assert!(journey.departure >= request.time);
    }
    let mut last: Option<&Leg> = None;
    let mut walk = 0;
    for leg in legs {
        if leg.mode == "walk" {
            walk = leg.arrival - leg.departure;
            continue;
        }
        check_ride(state, leg);
        if let Some(before) = last {
            let margin = leg.departure - before.arrival - walk;
            let is_train = before.mode == "train" || leg.mode == "train";
            let stop = |place: &Option<String>| {
                let index = t.find_stop(place.as_ref().unwrap()).unwrap();
                t.stops[index as usize]
            };
            let (a, b) = (stop(&before.to.stop_id), stop(&leg.from.stop_id));
            let wanted = match (a.parent == b.parent && a.parent != u32::MAX, b.change) {
                (true, change) if change > 0 => i64::from(change),
                _ if is_train => 240,
                _ => 60,
            };
            assert!(margin >= wanted, "{margin} s to change, {wanted} wanted");
        }
        walk = 0;
        last = Some(leg);
    }
    let mut order: Vec<&str> = Vec::new();
    for id in legs.iter().filter_map(|l| l.carrier_id.as_deref()) {
        if !order.contains(&id) {
            order.push(id);
        }
    }
    assert_eq!(journey.carriers, order);
}

fn modes(journeys: &[Itinerary]) -> HashSet<&'static str> {
    journeys.iter().flat_map(|j| &j.legs).map(|l| l.mode).collect()
}

#[test]
fn journeys_combine_the_carriers() {
    let Some(t) = network() else { return };
    let state = engine(&t).refresh(NOW);
    let mut scratch = scratch(&t);
    let trips = [
        (NAMUR, ATOMIUM, vec!["sncb", "stib"], vec!["train", "metro"]),
        (GHENT, ANTWERP, vec!["delijn", "sncb"], vec!["train"]),
        (CHARLEROI, ETTERBEEK, vec!["tec", "sncb", "stib"], vec!["train", "metro"]),
    ];
    for (from, to, carriers, wanted) in trips {
        for (time, arrive_by) in [(NOW, false), (NOW + 4 * 3_600, true)] {
            let request = request(from, to, time, arrive_by);
            let found = plan(&state, &request, &mut scratch);
            assert!(!found.is_empty());
            found.iter().for_each(|journey| check(&state, journey, &request));
            let combined = found
                .iter()
                .any(|j| carriers.iter().all(|c| j.carriers.contains(&(*c).to_owned())));
            assert!(combined, "{:?}", found.iter().map(|j| &j.carriers).collect::<Vec<_>>());
            assert!(wanted.iter().all(|mode| modes(&found).contains(mode)));
            let legs = || found.iter().flat_map(|j| &j.legs);
            let trains = || legs().filter(|l| l.mode == "train");
            assert!(trains().all(|l| l.shape.is_none()), "the SNCB publishes no shape");
            assert!(trains().any(|l| l.from.platform.is_some()));
            assert!(legs().filter(|l| l.mode == "metro").all(|l| l.shape.is_some()));
        }
    }
}

/// Several trains an hour: one of them is not the whole answer.
#[test]
fn the_next_departures_are_proposed_too() {
    let Some(t) = network() else { return };
    let state = engine(&t).refresh(NOW);
    let mut scratch = scratch(&t);
    const KORENMARKT: (f64, f64) = (51.0543, 3.7219);
    const MEIR: (f64, f64) = (51.2180, 4.4090);
    for (from, to) in [(KORENMARKT, MEIR), (NAMUR, ATOMIUM), (CHARLEROI, ETTERBEEK)] {
        for (time, arrive_by) in [(NOW + 420, false), (NOW + 4 * 3_600, true)] {
            let request = request(from, to, time, arrive_by);
            let found = plan(&state, &request, &mut scratch);
            found.iter().for_each(|journey| check(&state, journey, &request));
            let times: Vec<_> = found.iter().map(|j| (j.departure, j.arrival)).collect();
            assert!((3..=5).contains(&found.len()), "{from:?} {arrive_by}: {times:?}");
            for (i, a) in found.iter().enumerate() {
                let beaten = found.iter().enumerate().any(|(j, b)| {
                    i != j
                        && b.departure >= a.departure
                        && b.arrival <= a.arrival
                        && b.transfers <= a.transfers
                });
                assert!(!beaten, "{times:?}");
            }
            // A change of platform says from where to where.
            let walks = found.iter().flat_map(|j| {
                let rides = 1..j.legs.len().saturating_sub(1);
                j.legs[rides].iter().filter(|l| l.mode == "walk")
            });
            for walk in walks {
                assert!(walk.from.name.is_some() && walk.to.name.is_some());
                let differs = (&walk.from.name, &walk.from.platform, &walk.from.stop_id)
                    != (&walk.to.name, &walk.to.platform, &walk.to.stop_id);
                assert!(differs);
            }
        }
    }
}

#[test]
fn journeys_keep_to_the_wanted_carriers_and_kinds() {
    let Some(t) = network() else { return };
    let state = engine(&t).refresh(NOW);
    let mut scratch = scratch(&t);
    let mut ask = |carriers: &[&str], kinds: &[&str]| {
        let own = |list: &[&str]| list.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        let registry: Registry = bus_backend::testing::carriers();
        let selection = Selection::new(&registry, &own(carriers), &own(kinds)).unwrap();
        let request = Request { selection, ..request(NAMUR, ATOMIUM, NOW, false) };
        let found = plan(&state, &request, &mut scratch);
        found.iter().for_each(|journey| check(&state, journey, &request));
        found
    };
    let buses = ask(&[], &["bus"]);
    assert!(!buses.is_empty() && modes(&buses).iter().all(|m| ["bus", "walk"].contains(m)));
    let two = ask(&["sncb", "stib"], &[]);
    assert!(!two.is_empty());
    assert!(two.iter().flat_map(|j| &j.carriers).all(|c| c == "sncb" || c == "stib"));
    assert!(ask(&["delijn"], &["train"]).is_empty());
}

/// All the intercity trains of Bruxelles-Central, to Namur.
#[test]
fn a_commute_takes_a_whole_category_of_trains() {
    use bus_backend::modules::statistics::commute::Commute;
    let Some(t) = network() else { return };
    let platforms = |id: &str| -> Vec<u32> { t.boarding(t.find_stop(id).unwrap()) };
    let ids = |list: &[u32]| -> Vec<String> {
        list.iter().map(|&s| t.text(t.stops[s as usize].id).to_owned()).collect()
    };
    let (from, to) = (platforms("sncb:S8813003"), platforms("sncb:S8863008"));
    let served = from.iter().flat_map(|&p| t.stop_uses(p));
    let routes: HashSet<u32> = served.map(|u| t.patterns[u.pattern as usize].route).collect();
    let is_ic = |r: &&u32| t.text(t.routes[**r as usize].short_name).starts_with("IC");
    let routes: Vec<String> =
        routes.iter().filter(is_ic).map(|&r| t.route_id(r).unwrap()).collect();
    assert!((50..=200).contains(&routes.len()), "{}", routes.len());
    let all = Commute {
        from: ids(&from),
        to: ids(&to),
        routes: routes.clone(),
        days: 0x7f,
        earliest: 360,
        latest: 600,
    };
    let started = std::time::Instant::now();
    let found = all.departures(&t, local_day(NOW));
    println!("{} routes, {} departures, {:?}", routes.len(), found.len(), started.elapsed());
    assert!(found.len() >= 3);
    let useful: HashSet<String> = found.iter().map(|d| d.route.clone()).collect();
    assert!(useful.len() < routes.len(), "most of them do not go to Namur");
    let less = Commute { routes: useful.into_iter().collect(), ..all };
    assert_eq!(less.departures(&t, local_day(NOW)), found);
}

/// Run by hand: `cargo test --release --test real_network -- --ignored --nocapture`
#[test]
#[ignore = "a measure, not a check"]
fn latency_across_the_country() {
    const CENTRES: [(f64, f64); 12] = [
        (50.8467, 4.3525),
        (51.2194, 4.4025),
        (51.0543, 3.7174),
        (50.4108, 4.4446),
        (50.6326, 5.5797),
        (50.4674, 4.8720),
        (50.8798, 4.7005),
        (51.2093, 3.2247),
        (50.4542, 3.9567),
        (50.9307, 5.3325),
        (50.6056, 3.3880),
        (49.6833, 5.8167),
    ];
    let Some(t) = network() else { return };
    println!("{} MB in memory", t.memory() / 1_000_000);
    let state = engine(&t).refresh(NOW);
    let mut scratch = scratch(&t);
    for (name, across) in [("across the country", true), ("inside a city", false)] {
        let mut times = Vec::new();
        for (i, from) in CENTRES.iter().enumerate() {
            for (j, to) in CENTRES.iter().enumerate() {
                if across == (i == j) {
                    continue;
                }
                let shift = if across { 0.0 } else { 0.03 };
                let to = (to.0 + shift, to.1 + shift);
                for (time, arrive_by) in [(NOW, false), (NOW + 5 * 3_600, true)] {
                    let request = request(*from, to, time, arrive_by);
                    let started = std::time::Instant::now();
                    let found = plan(&state, &request, &mut scratch);
                    times.push((started.elapsed().as_micros() / 100, found.len(), i, j));
                }
            }
        }
        times.sort_unstable();
        let at = |share: f64| times[((times.len() - 1) as f64 * share) as usize].0 as f64 / 10.0;
        println!(
            "{name}: {} plans, {:.1} journeys each, median {} ms, 95 % {} ms, worst {} ms",
            times.len(),
            times.iter().map(|t| t.1).sum::<usize>() as f64 / times.len() as f64,
            at(0.5),
            at(0.95),
            at(1.0)
        );
    }
}
