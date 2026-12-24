# Architecture

Decided on 2026-12-24, when Navibee grew from one carrier (TEC) to four (TEC, STIB-MIVB, De Lijn, SNCB-NMBS). The HTTP contract is in `api-contract.md`; the feeds are described in `research/api.md`.

## 1. Rules

1. **One folder per module.** Every module has the same five files:

   | File | Holds | Must not hold |
   |---|---|---|
   | `model.rs` | domain types of the module | HTTP or JSON shapes |
   | `dto.rs` | what comes in: bodies, query strings, and for a carrier the operator's own format; validation | logic |
   | `response.rs` | what goes out, and the conversions from the model | database or timetable access |
   | `service.rs` | the logic; knows nothing of HTTP | `axum` types |
   | `controller.rs` | routes and handlers: read the DTO, call the service, return the response | logic |

   A module that stores data adds `repository.rs` (SQL, and only there). A larger module adds files with a precise name (`raptor.rs`, `segment.rs`), or a subfolder. A file with nothing to say yet states in one line why (for example `dto.rs` of a module without input).
2. **No file over 500 lines**, tests included. A test of the repository checks it.
3. A module uses another one through its `service` and `model`. The few other files that are meant for the others are listed, one by one, in `tests/structure.rs` (`accounts::extract`, the frames of `vehicles`, the readers of `statistics`...). No `controller`, `dto` or `repository` is among them.
   - Modules do not depend on each other in a circle. One exception: `vehicles` shows what riders say (`reports::crowding`, `reports::bodies`), and a report is about a live vehicle.
   - What several modules need goes down: to `timetable/` (platforms of a stop), `carriers/selection.rs` (carriers and kinds chosen by a request) or `core/`.
   - `personal_data` is above all the others: the copy and the deletion of what they hold about a user.
   - A service returns typed values, never JSON. It may use `ApiError` and the small types of `core/http/extract.rs` (`Client`, `DeviceId`, `Position`), which are the common language of the modules and not HTTP messages.
4. `core/` knows no module. The part shared by the carriers knows the live state (`vehicles::engine`) and no other module. A carrier module knows no other carrier module. Nothing outside `carriers/<id>/` may test for a carrier by name: it asks for a *capability*.
5. Code, names and comments in English.
6. No `unwrap` or `expect` outside the tests, and no `unsafe`: `Cargo.toml` refuses them, and each exception gives its reason.

## 2. Layout

```
src/
  main.rs  lib.rs  app.rs
  core/       config, clock, context, time, geo, files, names, text, http (errors, extractors, guard, large answers),
              server, database (connection, migrations), limits (rate, slots, transfers, pace, pressure)
  timetable/  the compact timetable: build from an archive, file, service days
  carriers/   one module per operator, see 3
  modules/    vehicles, network (routes, stops, search), carriers, departures, alerts, planner,
              addresses, history, zones, statistics, dashboard, accounts, favorites, commutes,
              personal_data, notifications, reports, photos, moderation, tickets, open_data, pages, status,
              api_tokens (tokens for the public data, their limits), mcp (tools for AI agents)
```

The list of modules may change where the code shows a better cut; the six rules may not. `tests/structure.rs` checks the size of the files, the five files of each module, where SQL, JSON and `axum` may appear, who may use whom, and that there is no circle.

## 3. Carriers

```
carriers/
  mod.rs        trait Carrier, registry (the only list of carriers)
  model.rs      Profile, Capabilities, FeedSpec, Realtime (the common form)
  polling/      one scheduler for all, shared request budget, ETag, back-off, library of timetables
  selection.rs  the carriers and kinds that a request asks for
  replay.rs     plays the recordings of all the carriers together
  merge/        joins the timetables, finds the walks between networks
  estimate/     position of a trip from its timetable and last known delay
  gtfs_rt/      decoder of GTFS-realtime, for the carriers that publish it
  tec/ stib/ delijn/ sncb/     model, dto, response, service, controller
```

A carrier implements one trait: its profile (id, name, links, licence line), its capabilities, its list of feeds, where its tickets are sold, how to read its timetable archive (id prefix, limits, name clean-up) and how to decode a feed into `Realtime`. **Adding a carrier = one folder, plus one line in the registry**, plus its samples. No other file changes: `tests/carriers.rs` adds an invented one this way.

| Carrier | Timetable (zip) | Realtime | Positions |
|---|---|---|---|
| `tec` | 86 MB, 180,000 trips | GTFS-realtime | measured, with trip id |
| `stib` | 17 MB, 91,000 trips | own JSON | measured, but as "metres after stop X towards Y", without vehicle or trip id |
| `delijn` | 142 MB, 275,000 trips, 8 million stop times | GTFS-realtime | not published: estimated |
| `sncb` | 8 MB, 48,000 trips, no shapes, platforms known | GTFS-realtime | not published: estimated |

### Estimated positions

A trip appears on the map without a measured position only when **the operator itself reports it running today** (present in its trip updates, not cancelled, with at least one time). Its place is computed between two stops from the timetable and the last known delay, along the shape, or in a straight line without one. Such a vehicle always carries the `estimated` flag, never "at stop" nor a speed, and is not written to the history. A trip known only from the timetable is never drawn.

### STIB vehicles

The feed gives neither vehicle nor trip. The module places each vehicle on the shape of its line, then follows it from one refresh to the next (same line, same direction, plausible advance), which gives a stable handle. The link with a scheduled trip is a guess: it may serve to show the destination and the next stops, never a delay. Waiting times are published by the operator and used as such for departures.

## 4. One network for the planner

Each carrier has its own compact timetable, rebuilt when its archive changes. They are then **merged into one**, with ids prefixed by the carrier, so that search, departures and RAPTOR work on a single index space. A carrier whose archive is missing or refused keeps its last good timetable, and the others go on.

- Walks between stops are computed by distance over the merged stops, all carriers together.
- The platforms of one place get one station when the timetable of a carrier is built (`timetable/build/places.rs`); each carrier says how its names hold a platform.
- Changing takes 60 s, or 240 s when a train is involved, plus the walk. Within one station, the minimum time of `transfers.txt` replaces this margin. The times that the SNCB gives between two different stations are not used (almost all are 240 s, the margin that a train has anyway, to which the walk is added), nor is type 5 (staying in the train).
- The search (RAPTOR, `planner/raptor.rs`) allows five rides. It leaves aside the stops that are too far from the destination to improve the best arrival, assuming nothing goes faster than 70 m/s in a straight line.
- Builds run one at a time, in a child process, so memory peaks do not add up.

## 5. Request budget

The free key of the Belgian Mobility Company allows about 12,000 requests a day for **all** carriers. Each feed states the period it would like; the scheduler adds them up and stretches all of them by the same factor when the total passes `DAILY_REQUESTS` (default 11,500), and slows down between 01:30 and 04:30. A new carrier therefore cannot exhaust the quota.

| Feed | Wanted period |
|---|---|
| TEC positions | 20 s |
| STIB positions | 30 s |
| TEC trip updates | 60 s |
| De Lijn, SNCB trip updates | 90 s |
| STIB waiting times | 120 s |
| Alerts | 300 s, De Lijn 600 s |
| Timetables | hourly check |

## 6. Memory

Measured on 2026-12-24 with the four real archives and recordings, in a container of 512 MB and 2 CPUs (`scripts/measure.sh`). `performance.md` says what was changed to get there, what it costs and how to measure again. **No data was cut.**

| Timetable | Build | Memory of the build, file cache not included | File |
|---|---|---|---|
| `tec` | 3 to 4 s | 64 MB | 4.5 MB |
| `stib` | 0.6 s | 49 MB | 1.3 MB |
| `delijn` | 4 to 5 s | 88 MB | 7.6 MB |
| `sncb` | 0.5 s | 88 MB at most | 1.8 MB |
| the four merged | 0.2 s | 117 MB, its file included | 60.5 MB, used in place |

The network is one file that the server maps: its pages are file cache, which the system takes back when it needs room. The table below counts what cannot be taken back.

| Server | Memory of the process |
|---|---|
| At rest, 2,600 vehicles | 29 to 32 MB |
| After 1,000 plans, then a minute later | 52 MB, 32 MB |
| 1,000 sockets that read, one in ten on the whole country | 45 MB |
| 4,000 sockets that read, one in five on the whole country | 99 MB |
| 5,000 sockets that ask and never read | 119 to 227 MB |

- First start with nothing prepared: about 10 s.
- Not measured again since the timetable is mapped, so probably lower now: 10,000 connections that ask for all the lines and never read, 399 MB; two planners during a De Lijn build, 212 MB.
- A planner takes about 17 MB of buffers, one per simultaneous search (two), and gives them back when nobody searched for 30 to 60 seconds.
- A snapshot of the whole network has 2,600 records of 24 bytes, 62 KB, for 18 KB with one carrier. The live frames of all the sockets therefore leave at a bounded pace (`core/limits/pace.rs`): without it, the 5,000 silent sockets above filled the memory before `pressure` could act. A message holds 128 vehicles, because each socket keeps a buffer as large as the largest one.
- Under the attack by sockets, another client gets all its answers. Under the one by HTTP, about half; the others are 503 or cut, and the service recovers by itself.
- Huge pages are off in the image (`thp:never`): a page freed in part still counts for the container. The allocator has two arenas (`narenas:2`), one for each processor of the container.
- Disk: positions of one carrier take 7 MB a day; about 13 MB with those of the STIB (extrapolated from the number of vehicles). Statistics take at most 6 MB a day; what is written in a day is in `performance.md`.

| `POST /v1/plan` | Median | 95 % | Worst |
|---|---|---|---|
| 200 random journeys between 16 cities, one client | 98 ms | 381 ms | 568 ms |
| 4 clients at once, 14 plans per second | 251 ms | 569 ms | 952 ms |

With the TEC alone it was 45 and 120 ms: journeys now cross the country, and each request searches several departures.
