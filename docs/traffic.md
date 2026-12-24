# The road seen from the buses (beta)

Module `traffic`: tells whether the buses get on as usual on each piece of street. It speaks of buses, not of cars.

## Settings

`TRAFFIC_ENABLED`: `false` (default) does nothing; `learn` learns the usual speeds and shows nothing; `true` shows the layer too. Start with `learn` and wait about three weeks. A state asks for the agreement of three buses, and is only as good as what it is compared with: the timetable is written in whole minutes, while the usual speed of the street is measured.

## How it works

1. **Sections** (`sections.rs`). The shapes of the bus lines, busiest first, are walked over a grid. A stretch within 20 m of a known one, in the same direction (40 degrees), is the same section, whatever the line. New stretches are cut at stops, 200 to 500 m apart. Only sections with at least 3 trips planned within 20 minutes at some time of the week are kept. Cut again when the timetable changes, about 1.5 s of work.
2. **Passages** (`follow.rs`). Successive measured positions of one trip are projected on its shape. When a bus has crossed a section, the passage has a pace (seconds a metre). Left out: positions more than 35 m from the shape (a detour), gaps over 90 s, the 80 m at both ends of a line, and time standing within 40 m of a stop. Time standing elsewhere counts: it is what a queue looks like.
3. **States** (`judge.rs`). The last 4 trips within 20 minutes; 3 must agree. Up to 1.5 times the normal time: free; from 1.5: slow; from 2.2: jammed. No agreement: no state. A bus still on its way through can tell a queue, never a free road.
4. **Normal** (`references.rs`). Each section has a histogram of paces for each of 6 kinds of hour, halved once it holds 200 passages. Its median is used after 20 passages over 3 days, and the answer says `usual`. Before: the planned time times 0.83, and the answer says `timetable`.

Only positions that the operator measures and gives with a trip are used, for buses only. A carrier counts as soon as it has such positions; nothing names one.

## What it cannot say

- Red lights, roadworks, a full bus that loads slowly and a queue look the same with a position every 15 to 30 s. Stopping costs about 5 s that cannot be taken out bus by bus.
- A stop in the middle of a queue hides part of it: time standing there is not counted.
- Bus lanes: the bus is faster than the cars. No figure is given for cars.
- It is late by nature: three buses must have passed.

## Measures

Real recordings of 24 December 2026, 10:00 (4 minutes, 720 to 766 buses): 1,335 passages on 1,209 sections, of which 15 had 3 trips. They measure the noise and the factor 0.83. They cannot check the states.

Made-up buses on the real TEC lines, 06:30 to 09:00 of a school day (`examples/traffic`):

| Truth | Said free | Said slow | Said jammed |
|---|---|---|---|
| Free road, first day | 97.6 % | 2.1 % | 0.2 % |
| Free road, after 5 days | 98.7 % | 1.2 % | 0.1 % |
| The same with 30 % of breaks and 5 % of breakdowns | 98.6 % | 1.3 % | 0.1 % |
| 2 times slower | 16.6 % | 77.5 % | 5.9 % |
| 3 times slower | 0.8 % | 59.5 % | 39.7 % |
| 5 times slower | 0.2 % | 5.4 % | 94.4 % |

Shares are of the sections that have a state. About one slowdown of 45 minutes in three to one in two is never said, for want of buses. When it is, half are said within 14 to 16 minutes, one in ten after 30. The end is said 10 to 16 minutes late. The error of the timetable on the first day is an assumption of the simulation, not a measure.

Share of the streets served by TEC buses with 3 trips planned within 20 minutes, on a school day:

| | 07:40 | 10:00 | 16:20 | 21:00 |
|---|---|---|---|---|
| Whole network, 23,450 km (each direction) | 5.1 % | 1.2 % | 4.3 % | 0.2 % |
| Centre of Namur | 31 % | 19 % | 31 % | 4 % |
| Centre of Liège | 47 % | 29 % | 42 % | 9 % |
| Centre of Charleroi | 19 % | 11 % | 16 % | 2 % |

Cost: 3.3 ms for a refresh with 1,017 vehicles, 16.9 ms with 5,622 (one refresh each 20 s or so). Structures: 4.2 MB with 1,000 vehicles, 7.1 MB with 5,600. A real server in replay mode holds 38 to 45 MB of its own memory with the layer (53 MB once) and 35 MB without. Cutting the streets takes about 1.5 s of processor and 37 to 48 MB more for that time, once for each timetable. Disk: one file, `traffic/references.bin`, 219 KB after 5 mornings, at most about 1.3 MB.

## Privacy

Nothing leads to one bus: at least 3 trips for a state, a ratio to the nearest half, no trip, line, vehicle or speed in the answer. Passages stay in memory for 20 minutes. The file only holds counts of paces for each street and kind of hour.

## Demonstration

In replay mode nothing is learnt nor written, and the answer says `demo: true`. The recording lasts 4 minutes: three buses almost never pass in the same street, so the layer is nearly always empty there. That is right. The mock server of the app has a full one.

## Running the measures

```
cargo run --release --example traffic -- recording <network.bin> <carriers folder>
cargo run --release --example traffic -- simulate <network.bin> <empty folder> tec
cargo run --release --example traffic -- load <network.bin> tec 1
cargo run --release --example traffic -- coverage <network.bin> tec
```
