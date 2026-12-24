# Statistics of the network

Module `network_statistics`: punctuality of the network and of each line by day,
ISO week, month and year, and the same period of several years side by side.
Requests are described in `api-contract.md`. This page says what is kept, for how
long, and why.

## What is counted

A trip counts once, for its line, when it passes the middle of its route (the
`main` measures of the dashboards), or when it is announced as cancelled. It goes
to the day and hour, in Brussels, at which it was observed. So a day is complete
soon after midnight, and only whole days are published.

Only carriers that publish delays are counted. For each of them the module also
counts the steps of five minutes during which a fresh feed of delays was read
(276, 288 or 300 a day, depending on the change of the clocks). This is
`observedShare`: a hole is told, never filled.

## Files

In `<data>/network-statistics` (`<data>/demo/network-statistics` in replay mode):

| File | Content | Life |
|---|---|---|
| `lines.nst` | permanent number of each line, its names, its last 12 ids | rewritten when a timetable brings new lines |
| `journal/<day>.nsj` | counters by quarter of an hour | 3 days after the day |
| `open/<month>.nst`, `.prev` | month in progress, and its version of the day before | until the month is over |
| `months/<month>.nst` | month that is over | written once, never again |

A counter is a histogram of 35 classes of delay, plus the cancelled trips. The
class limits hold those of "on time" (more than -60 s, less than 180 s), so this
share is exact; a quantile is the middle of its class. Histograms add up: a week, a
year or a carrier is the sum of its days, and never a mean of medians.

A month holds, compressed with zstd and protected by a checksum per part:

- the network: carrier and kind, by day and hour;
- the lines, 64 in a part, by day, plus a rest without a date and the hours of the
  whole month (measured and on time only);
- the steps observed by carrier and day, and the list of lines.

There is no table of weeks or years: adding up at most 60 months is fast enough,
and nothing can disagree. The first bytes give the format; a server refuses the
file of another format instead of misreading it.

### Measured cost

`examples/network_statistics.rs`, made-up delays on the four real timetables of
December 2026 (3,925 lines) scaled to 100,000 trips a day, five years, in a
container with two processors:

| | |
|---|---|
| Disk | 6.0 MB for a year |
| Network, one month, five years | 4 ms |
| Network, one year, five years | 51 ms |
| One line, one year, five years | 5 ms |
| Ranking of all lines over a year | 42 ms |
| Memory at rest | about 2 MB |
| Adding a day / closing a month | 30 ms / 0.6 s |

Real delays may compress a little differently.

### Crash, damage, full disk

A new content is written beside the old one, synchronised, then renamed. The day
in progress is a list of records with a length and a checksum: a cut leaves the
last one out. At most the last ten minutes or so are lost, plus what the poller
had not received. Every step of `flush` can stop anywhere and start again.

A damaged file is renamed `.damagedN` and never erased; a month in progress is
rebuilt from the day before and the journal. A damaged final month stays where it
is and reads as a hole. An error of the disk is not damage: nothing is renamed or
replaced, and the counters wait in memory for the next call (one day at most).

**Back up `months/` and `lines.nst`**: nothing can compute them again.

### Lines whose id changes

Some carriers give new ids with each timetable. A new id joins a known line when
exactly one line that has just disappeared has the same carrier, kind and number,
and the same id apart from its version, or else the same long name. In doubt it
becomes another line: its history is cut, never mixed.

## Privacy

A line with one trip an hour may have one driver.

- Counters of a quarter of an hour, which could describe one trip, live 3 days
  (positions: 30 days).
- In the files that stay, no dated cell of a line holds 1 to 4 trips. A smaller day goes
  into the rest of the month, without a date; a rest that would itself be too small
  takes the smallest day with it; under five in the whole month, nothing is kept.
  Cancelled trips and hours follow the same rule.
- The rest and the hours of a line are published for a whole month that is over
  only. In a month in progress, the difference between two answers would give one
  day away. No line has figures by day and hour.
- The network by day and hour, for a carrier and a kind of vehicle, follows the same
  rule: an hour with 1 to 4 trips goes into a rest of its day, without an hour. When
  a carrier has a single line of a kind, that line can be read by hour there, though
  never under five trips.
- A rest may hold 1 to 4 cancelled trips next to measured ones; they are published
  as `null`.
- Published counts are rounded to 5 and `null` under 5, zero included. Shares are
  rounded to 5 % under 100 trips, 1 % under 1,000 and 0.1 % beyond. Medians need 5
  trips, the ninth decile 10. Lines are ranked from 30 trips (day, week) or 100
  (month, year).

What remains: a line with five trips or more on a day has a rounded punctuality
for that day, kept without limit. To shorten this, delete old files of `months/`;
the network statistics of those months go with them.

## Demonstration

A server in replay mode counts nothing and answers `demo: true`. To fill its page:

```sh
cargo run --release --example network_statistics -- \
  data/timetables/tec.bin,data/timetables/sncb.bin \
  data/demo/network-statistics 2026-12-23 1300
```

Restart the server afterwards. The figures come from a formula, not from the
operators; the folder is marked `SYNTHETIC`.
