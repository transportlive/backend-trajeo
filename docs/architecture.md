# Architecture

Decided on 2026-12-24, when Trajeo grew from one carrier (TEC) to four (TEC, STIB-MIVB, De Lijn, SNCB-NMBS). The HTTP contract is in `api-contract.md`; the feeds are described in `research/api.md`.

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
  modules/    vehicles, network (routes, stops, search), carriers, departures, detours, traffic, alerts, planner,
              addresses, history, zones, statistics, dashboard, accounts, favorites, commutes,
              commute_alerts ("your bus is not running", with the next departure),
              personal_data, notifications, reports, photos, moderation, tickets, open_data, pages, status,
              contributions (requests to take part in the project),
              organisations (requests for an administration account), boards (screens, their links and their televisions),
              admin (accounts, log, totals of use), mail (queue, texts and sending of the e-mails),
              recovery (forgotten passwords, proof of an address),
              api_tokens (tokens for the public data, their limits), mcp (tools for AI agents)
```

**Messages to people.** `notifications::service::deliver` is the only way out: it takes letters (account, title, text, data, life) and says for each whether some device took it. Phones go through Expo, browsers through `notifications/web` (RFC 8030, 8188, 8291, 8292). Another channel, such as e-mail, is added there. The address of a browser comes from the browser: only the push services listed in `web/subscription.rs` are ever called, over https, without redirection, so that nobody can make the server ask an address inside the network. The encryption uses `aws-lc-rs`, which the TLS library already brings: no new code is compiled.

The list of modules may change where the code shows a better cut; the six rules may not. `tests/structure.rs` checks the size of the files, the five files of each module, where SQL, JSON and `axum` may appear, who may use whom, and that there is no circle.

## 3. Carriers

```
carriers/
  mod.rs        trait Carrier, registry (the only list of carriers)
  model.rs      Profile, Capabilities, FeedSpec, Realtime (the common form)
  polling/      one scheduler for all, rhythm of the feeds, shared request budget, back-off, library of timetables
  pulse.rs      who looks at each carrier, and its present pace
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
| `sncb` | 8 MB, 48,000 trips, no shapes (see "Rails"), platforms known | GTFS-realtime | not published: estimated |

### Estimated positions

A trip appears on the map without a measured position only when **the operator itself reports it running today** (present in its trip updates, not cancelled, with at least one time). Its place is computed between two stops from the timetable and the last known delay, along the shape, or in a straight line without one. Such a vehicle always carries the `estimated` flag, never "at stop" nor a speed, and is not written to the history. A trip known only from the timetable is never drawn.

**Rails.** The SNCB publishes no shape. At import, each train is led along the tracks of Infrabel (`geosporen`, CC0) by `timetable/rails`: the shortest way through its stations, without turning round between two of them. The tracks are a file of 87 KB in the program, `config/railway-tracks.bin`: nothing is asked of Infrabel while the server runs. Known limits:
- the real way is not published: where two lines join the same stations, the shortest one is drawn, and a diversion for works is not seen;
- the switches are not in the data: near the end of a track, a train may go to any other one within 30 m, so the platform and the side of the track are not to be trusted;
- beyond the border the line is straight.

To take the new tracks, about once a year or when a line opens: download <https://opendata.infrabel.be/api/explore/v2.1/catalog/datasets/geosporen/exports/geojson>, run `bus-backend build-tracks <export> config/railway-tracks.bin`, change `MAGIC` in `timetable/snapshot.rs` so that the kept timetables are built again, then run the tests.

### STIB vehicles

The feed gives neither vehicle nor trip. The module places each vehicle on the shape of its line, then follows it from one refresh to the next (same line, same direction, plausible advance), which gives a stable handle. The link with a scheduled trip is a guess: it may serve to show the destination and the next stops, never a delay. Waiting times are published by the operator and used as such for departures.

## 4. One network for the planner

Each carrier has its own compact timetable, rebuilt when its archive changes. They are then **merged into one**, with ids prefixed by the carrier, so that search, departures and RAPTOR work on a single index space. A carrier whose archive is missing or refused keeps its last good timetable, and the others go on.

- Walks between stops are computed by distance over the merged stops, all carriers together.
- The platforms of one place get one station when the timetable of a carrier is built (`timetable/build/places.rs`); each carrier says how its names hold a platform.
- Changing takes 60 s, or 240 s when a train is involved, plus the walk. Within one station, the minimum time of `transfers.txt` replaces this margin. The times that the SNCB gives between two different stations are not used (almost all are 240 s, the margin that a train has anyway, to which the walk is added), nor is type 5 (staying in the train).
- The search (RAPTOR, `planner/raptor.rs`) allows five rides. It leaves aside the stops that are too far from the destination to improve the best arrival, assuming nothing goes faster than 70 m/s in a straight line.
- Builds run one at a time, in a child process, so memory peaks do not add up.

## 5. Pace of the feeds and request budget

The free key of the Belgian Mobility Company allows about 12,000 requests a day for **all** carriers; without a key, 100. `DAILY_REQUESTS` (default 11,500 with a key, 95 without) is a hard limit: it is counted across restarts, rounded up, and no setting passes it.

| Setting | Meaning |
|---|---|
| `LIVE_REFRESH_SECONDS` (1 to 300, default 5) | shortest time between two requests for measured positions (TEC, STIB) |
| `FEED_REFRESH_SECONDS` (`tec:tripUpdates=30,stib:positions=10`) | the same for one feed. For the others it is their usual period |

**Asking at the right moment** (`carriers/polling/rhythm.rs`). TEC publishes about every 15.4 s (measured on the recordings of 24 December 2026). The poller learns the period of each feed from its header, and how long after that date it can be read, then asks just after the next one is expected. Too early, it tries again at the pace of the setting; when nothing comes for a whole period, less and less, once a minute at the end. Now and then a request between two publications finds out whether the source has become faster. A feed without a date (STIB) is followed by its changes. Requests stay conditional, one at a time for each carrier. After 429 or an error the wait grows; after 401 or 403 it is 15 minutes, and the log says once that the key is refused.

**Where the allowance goes** (`budget.rs`). A carrier is *watched* while a socket shows it, or for 60 s after a request for its vehicles, departures or alerts. The first look wakes the poller at once.

| Feed | Watched | Not watched | Least pace, kept for the whole day |
|---|---|---|---|
| Measured positions | each publication | 60 s | 60 s: the traffic joins positions 90 s apart at most, the detours lose a vehicle after 180 s |
| Trip updates | TEC 60 s, De Lijn and SNCB 90 s | twice that | 300 s: the statistics count five minutes at a time |
| Waiting times (STIB) | 120 s | 600 s | 600 s |
| Alerts | 300 s, De Lijn 600 s | the same | 600 s |
| Timetables | hourly | hourly | hourly |

The least pace costs about 5,400 requests a day, second attempts included. It is set aside until midnight first; the rest is shared by what is watched, and by night for a quarter. If a restart or a small allowance leaves less than that, everything slows down together.

**A tiny allowance** (below the least pace, so without a key): nothing is asked until somebody looks. Half goes to the positions, one a minute for some minutes, then a pause until five requests are saved: a short time with moving vehicles is worth more than one picture an hour. Half goes to delays, waiting times and alerts, which stay useful longer. The timetables are checked once a day. Between two visits the app shows the timetable; statistics, detours and traffic have holes. `/readyz` then only needs a valid timetable.

Simulated days (`cargo test the_table -- --ignored --nocapture`): TEC every 15.4 s, readable one second later, STIB supposed to change every 20 s. Age = mean age of the TEC positions while somebody looks; no poller could do better than 8.7 s.

| Allowance | Setting | Not watched | Watched 4 h: requests, age | Watched 6 to 23 h: requests, age |
|---|---|---|---|---|
| 95 | any | 4 requests | 32, positions 3 % of the time | 92, positions 2 % of the time |
| 11,500 | 1 s | 5,487, 39 s | 6,711, 9.8 s | 11,237, 13.4 s |
| 11,500 | 5 s | 5,487, 39 s | 6,770, 10.6 s | 11,236, 13.3 s |
| 11,500 | 15 s | 5,487, 39 s | 6,760, 11.3 s | 10,453, 20.3 s |
| 11,500 | 20 s | 5,487, 39 s | 6,431, 18.7 s | 10,596, 18.7 s |
| 100,000 | 1 s | 5,487, 39 s | 8,106, 9.3 s | 13,023, 9.3 s |
| 100,000 | 5 s | 5,487, 39 s | 6,970, 10.3 s | 12,735, 10.3 s |
| 100,000 | 15 s | 5,487, 39 s | 6,375, 21.1 s | 10,171, 21.0 s |
| 100,000 | 20 s | 5,487, 39 s | 6,433, 18.7 s | 10,596, 18.7 s |

Hence the default of 5 s. One second gains a second at most, and costs more of everything. A short setting never means a new position every second: that depends on the operator.

**Age.** A measured position is shown as old after 60 s, or two and a half periods up to 180 s. It leaves the map after 300 s, or one period and a minute up to 600 s, the age at which the apps hide it: a slow pace never empties the map between two readings.

## 6. Memory

A display asks every 15 s and holds no connection open. Boards that ask the same thing share one answer for 10 s, whoever owns them (`boards/screens.rs`): a thousand screens on one stop cost one calculation every 10 s. One answer is computed at a time (`board_slots`). Figures in `performance.md`, section 10.

A television is connected with a short code (`boards/televisions/`). Those that wait are in memory only (`codes.rs`): a restart of the server gives them another code, and nothing is written before a person confirms. The code is taken, the line inserted and the code ended in one piece on a blocking thread, so one code connects one television. The secret of the display is made when the television comes for it: the server keeps its hash alone. Two servers behind one address would need a shared place for the codes.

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
