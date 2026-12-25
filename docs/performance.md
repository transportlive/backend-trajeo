# What the server costs

Measured on 2026-12-24. The limits and the memory of each situation are summed up
in `architecture.md`, section 6. `research/performance.md` keeps the figures and
the choices of the first version.

"Before" is the code of the same morning. Both were measured in the same way: the
release image in a container of 512 MB and 2 processors, the four real archives and
recordings (about 2,600 vehicles, 595,000 trips), in replay mode.

## 1. Before and after

| Memory that cannot be given back (`anon`) | Before | After |
|---|---|---|
| At rest, four minutes after the start, median of 3 | 108 MB | 32 MB |
| Just after 1,000 plans and other requests | 132 MB | 52 MB |
| A minute later | 130 MB | 32 MB |
| 1,000 sockets, one in ten on the whole country | 116 MB | 45 MB |
| 4,000 sockets, one in five on the whole country | 183 MB | 99 MB |
| 5,000 sockets that ask and never read | 264 to 285 MB | 119 to 227 MB |

The timetable is no longer in this memory. It is a file of 60.5 MB that the system
maps, and whose pages it takes back when it needs room: about 80 MB of file cache in
all after a start, 25 MB after a restart. A server with less memory works, and
reads the disk more often.

| Processor | Before | After |
|---|---|---|
| Nobody connected, per minute (3 runs of 3 minutes) | 0.17 to 0.23 s | 0.14 to 0.20 s |
| 4,000 sockets, per minute | 1.4 to 2.2 s | 1.7 to 2.3 s |
| Statistics and punctuality of one day | 59.5 s | 9.7 s |
| First start, everything to build | about 10 s | about 10 s |
| Start with the timetables ready | 0.6 to 0.7 s | 0.4 s |

The live mode against imitated operators (TEC every 15.4 s, STIB every 20 s, 1,338
vehicles, 4,000 sockets, one in five on the whole country), by `LIVE_REFRESH_SECONDS`:

| | 1 s | 5 s |
|---|---|---|
| Processor, per minute | 1.7 to 1.9 s | 1.7 to 2.4 s |
| Memory of the process | 90 to 96 MB | 92 to 94 MB |
| Sent to a client on a city | 0.7 MB an hour | 0.6 MB an hour |
| Sent to a client on the whole country | 11 MB an hour | 9.5 MB an hour |

The two cost the same within the spread of the runs, because the state changes when
an operator publishes, not when it is asked. A day-time map has twice as many vehicles.

At rest the gain is within the spread of the runs. The work of a refresh itself did
not change much; section 4 gives its parts.

| Disk | Before | After |
|---|---|---|
| Written in a day for the statistics | 616 MB | 91 MB |
| Written in a day for the punctuality (`bus.db`) | 3,320 MB | 430 MB |
| Positions kept, 30 days | 100 % | about 83 % for the blocks, 95 % for the index of the zones |
| Timetables | 33 MB | 76 MB |
| Image | 71.3 MB | 71.4 MB |

| Latency, one client | Before | After |
|---|---|---|
| `POST /v1/plan`, median | 127 to 145 ms | 115 to 126 ms |
| `POST /v1/plan`, 95 % | 271 to 292 ms | 237 to 274 ms |
| `GET /v1/search`, median | 3.4 to 3.7 ms | 3.8 to 4.4 ms |
| `GET /v1/vehicles`, whole country, median | 1.7 to 1.8 ms | 1.9 to 2.1 ms |
| The others (departures, stops, zone, lines), median | 0.1 to 0.6 ms | the same |

The two series of this table were taken 40 minutes apart on a shared computer.
Search stayed about 0.3 ms slower in the later runs too: probably real, cause not
looked for. For the
planner alone, 1,024 plans with the two versions in turns (`cpus 2`, three pairs)
took 27, 31 and 37 % less time.

Requests per second, 64 clients that never pause: 21,000 before and after; the noise
is 4 %. Data for a client: 0.7 MB an hour in a city, 13 to 14 MB an hour on the
whole country, not changed. The list of the lines is 80 KB, compressed.

## 2. What was changed

- **The timetable is mapped, not read** (`timetable/array.rs`, `snapshot.rs`). The
  file `network.bin` holds the arrays as they are in memory. It is checked whole
  when it is opened, and replaced by its name: a file in use never changes. This is
  one of the few places with `unsafe`; the reasons are written there. The check uses
  ordinary reads, so an unreadable disk is an error and not a crash. The timetables
  of the carriers stay compressed, and an old `network.bin` is built again.
- **The feeds are read as a stream** (`carriers/gtfs_rt`): each entity is
  converted and forgotten. Alerts with the same words share them.
- **Two arenas for the allocator** (`Dockerfile`). By default there are four for each
  processor of the computer, whatever the container may use, and each keeps
  half-empty pages. 12 MB less with
  4,000 sockets, for the same processor time.
- **The buffers of the planner go away** when nobody searched for 30 to 60 seconds.
  They take 17 MB for each simultaneous search.
- **The planner looks at fewer trips** (`planner/margins.rs`). It looked for buses
  up to three hours late on each line; it now looks as far back as the worst delay
  that line has. 1,024 plans gave the same 3,509 journeys with both.
- **The statistics of a quarter are a small file** until eight of them join
  their day. Before, each quarter wrote the whole day again.
- **The punctuality is sorted by hour first** (version 5 of the database), so a
  quarter changes neighbouring pages. The conversion took 1.2 s and 11 MB of memory
  for a base of 44 MB. The file doubles meanwhile, and uses the free pages later.
- **The blocks of positions are compressed more**, once, when they are closed.
- **The memory is looked at every 250 ms** when little is used and fewer than 64
  clients are there, and every 50 ms otherwise. It was the busiest thread at rest.

## 3. Measuring again

```
scripts/measure.sh build
scripts/measure.sh rest | latency | rush | sockets 4000 20 | attack 5000 | stages | disk
MEMORY=192m scripts/measure.sh latency <another image>
```

The script starts its own server, on no port of the computer, and removes it.
`stages` and `disk` run the code of the repository and not the image. Compare
two versions in turns (one, the other, one, the other): two series half an hour apart
differ by more than most changes. `examples/load.rs` holds the clients,
`examples/costs.rs` the parts.

## 4. Where the time goes

| Part of a refresh | Time |
|---|---|
| Delays of the TEC, 8.1 MB | 14 ms |
| Delays of De Lijn, 7.6 MB | 12 ms |
| Alerts of De Lijn, 3.5 MB | 9 ms |
| Waiting times of the STIB, 1.1 MB | 8 ms |
| Alerts of the TEC, 2.0 MB | 6 ms |
| All the other feeds | 5 ms |
| Counting the passages | 2.4 ms |
| Estimating, placing the vehicles and encoding the frames | 6 to 9 ms |
| History | 0.6 ms |

Reading the JSON is most of it. A feed that did not change is not sent again by the
operator and costs nothing.

## 5. Tried or considered, and left out

| Idea | Why not |
|---|---|
| One arena for the allocator | 2 MB less, for a lock shared by all the threads |
| Smaller caches for each thread | 2 MB less |
| zstd level 19 for the positions | 1 % smaller than level 15, and slower |
| Higher levels for the statistics | 4 % smaller; these files are written more than once |
| Estimating positions only when someone looks | they feed the history, the statistics and `/v1/vehicles`; 9 ms per refresh at most |
| Protocol buffers instead of JSON | no real sample on the disk. It could spare most of the reading time; to be tried with real answers of the operators |
| `panic`, `opt-level`, `lto` | not changed: a panic must cost one request and not the server |

## 6. Risks

- An unreadable sector under `network.bin` stops the process (`SIGBUS`), where a read
  would have given an error. The service starts again, checks the file with ordinary
  reads, and makes it again if it cannot be read. This case was reasoned, not tried.
- A database is converted when a newer server starts, and an older one refuses it
  afterwards: keep a copy of `bus.db` before each update.
- The statistics of the day are read from up to nine files instead of one.

## 7. How small a server

First start, everything to build, then 1,000 plans and other requests:

| Limit of the container | Before | After |
|---|---|---|
| 256 MB | works | works |
| 192 MB | not measured | works, same latency |
| 128 MB | killed while the four timetables are merged | works, same latency |
| 96 MB | not measured | killed at the same place |

These runs have no socket. With 5,000 silent sockets at 256 MB the
server stays up, but another client gets only half of its answers; at 512 MB it
gets all of them, or all but one. The limit of 512 MB therefore stays: 192 MB is enough for a
trial, not for a public address.

## 8. How to measure the memory

`docker stats` shows memory and part of the file cache together, and depends on the
moment: after a start the cache alone is 80 MB, and it goes away when something else
needs room. Compare `anon` in `memory.stat` of the container, which cannot be given
back, and say what was done before: `scripts/measure.sh` prints it. The version before
these changes held 105 to 116 MB at rest, and 150 to 163 MB after some hours of use:
the timetable (61 MB), two buffers of the planner (17 MB each) never given back,
half-empty pages of up to 49 arenas (about 42 MB), and the alerts (6 MB).

## 9. The proxy

nginx holds every connection of the site, and is killed as a whole when its memory
runs out. Measured with the image and the configuration of `deploy/`, TLS 1.3 and
the server on 2 processors; memory of the container, kernel included.

| | Before | After |
|---|---|---|
| Workers | one for each processor of the computer (12 here) | 2 |
| Memory without a connection | 92 MB | 11 MB |
| One live connection | 73 KB | 62 KB |
| One connection that asks nothing | not measured | 38 KB |
| One live connection whose client reads nothing | not measured apart | 120 KB, for 10 s |
| Limit of the memory | 256 MB | 384 MB |
| Live connections let in | 12,000, killed at 6,000 | 2,500 |

Three limits bound that memory and only hold together:

- `limit_conn live` (2,500): the live connections. Beyond it, 503 with
  `Retry-After`; those that are open stay.
- `worker_connections` (3,000 for each of the 2 workers): everything, connections
  that ask nothing included, which `limit_conn` does not see. A live connection
  takes two. When few are left, nginx closes those that ask nothing.
- `sysctls` in the compose file: what waits in the kernel for each connection.

| A minute, on a container of 384 MB | Peak | Killed | Others |
|---|---|---|---|
| 2,500 live, then 2,500 more that try again without end | 179 MB | 0 | 275 requests of 275 answered, the 2,500 all alive |
| 10 live, then 12,000 that ask nothing | 212 MB | 0 | 275 of 275 |
| 100 live, then 2,400 that subscribe and never read | 292 MB | 0 | 276 of 276 |
| 2,500 that subscribe and never read | 331 MB | 0 | not measured |

To let more riders in, change the three together: `live` = (memory - 30 MB) / 140 KB
and `worker_connections` = 1.2 times `live`. That gives 3,500 with 512 MB and 7,000
with 1 GB, computed and not measured. The server behind takes 8,000 with 512 MB
(`MAX_SOCKETS`), when each rider looks at another place; with 10,000 it cut some of
them (`security/audit-3.md`, F3).

An address may hold 200 live connections, in the proxy as in the server
(`MAX_SOCKETS_PER_IP`), and 100 requests at once. An IPv6 customer counts as one /64.

## 10. A thousand displays

`scripts/measure.sh displays 1000 <different stops>`, on 2026-12-25: release image in
512 MB and 2 processors, the four archives, replay mode. Each screen asks every 15 s,
with a new connection, for two minutes. The client runs on the same computer.

| 1,000 screens on | Answers | Failures | Median | 95 % | Worst | `anon` before, after | Processor, 30 s |
|---|---|---|---|---|---|---|---|
| 1 stop | 7,896 | 0 | 1.6 ms | 2.5 ms | 16 ms | 23 MB, 40 MB | 1.5 s |
| 10 stops | 7,884 | 0 | 1.5 ms | 2.3 ms | 13 ms | 23 MB, 40 MB | 1.4 s |
| 1,000 stops | 7,900 | 0 | 2.0 ms | 3.3 ms | 12 ms | 23 MB, 51 MB | 2.3 s |

"Before" is a server without any request. A first run lost 13 % of its questions: the
client reused connections just when the server closes those that are idle for 15 s. The
tool now opens a new one, as said above; a browser asks again by itself. Not measured:
watches of a whole carrier, which cost more for each different question, and days on end.

### Televisions connected with a code

`scripts/measure.sh televisions 1000`, same server, same day. Each television has an address
of its own. One that waits asks every 5 s, one that shows a board every 15 s, for 90 s.
Figures of the processor include the opening and the connecting of all of them.

| 1,000 televisions | Answers | Failures | Median | 95 % | Worst | `anon` | Processor, 15 s |
|---|---|---|---|---|---|---|---|
| Before | | | | | | 19 MB | |
| That wait with a code | 17,726 | 0 | 0.3 ms | 1.8 ms | 27 ms | 39 MB | 0.8 s |
| That show a board | 5,884 | 0 | 0.9 ms | 9.0 ms | 63 ms | 47 MB | 0.4 s |
| Flood: codes asked for from 40,000 blocks of addresses, 10,000 waiting | | | | | | 35 MB, on its own | 25.6 s |

The flood takes most of the two processors, as any flood of requests that reaches the server.
During the first run each refusal read all the places, and the server gave 1,500 a second;
it now reads them once a second at most and gives 60,000.

## 11. Twenty thousand watched journeys

`examples/commutes.rs`, on 2026-12-25: release build in 512 MB and 2 processors, the four
archives, 20,000 accounts with one watched journey each, spread over the network and the
morning. One round runs each 30 s, on a thread of its own. At 07:30 every trip of TEC,
De Lijn and SNCB until noon is cancelled at once.

| Round | Journeys near | Searches | Messages | Time | Memory of the process |
|---|---|---|---|---|---|
| 03:00 | 0 | 0 | 0 | 6 ms | 62 MB |
| 07:29 | 11,656 | 0 | 0 | 0.13 s | 67 MB |
| Strike, 1st | 11,836 | 2,490 | 2,753 | 5.2 s | 107 MB |
| Strike, 2nd | 11,836 | 2,465 | 2,702 | 5.2 s | 117 MB |
| Strike, 3rd | 12,007 | 186 | 204 | 0.7 s | 111 MB, 122 at most |
| Strike, 6th | 12,186 | 0 | 0 | 0.16 s | 114 MB |

A search costs about 2 ms, and the same question is asked once. A round spends 5 s on them
at most: the rest waits for the next one, unless the departure is less than five minutes
away. So everyone near is told within a minute and a half, once. No request to the
operators is added. Not measured: the sending itself, to real push services.

## 12. Left undone

- Not measured: 24 hours with the real operators, a new timetable that arrives while
  the server runs, the HTTP attack of `architecture.md` since these changes.
- Protocol buffers, see section 5.
- `a_flood_of_subscriptions_is_not_answered_one_by_one` (`tests/security.rs`) fails at
  times on a busy computer with "0 snapshots". It sends 60 messages, the client
  answers the first ping, and the 61st message is over the allowance of a socket
  (`MESSAGES`, 60 at once), which closes it. When the server reads all of them before
  its first snapshot is due, none was sent. The server does what it should; sending
  fewer than 60 messages, still far more than the 10 snapshots allowed, should be enough.
