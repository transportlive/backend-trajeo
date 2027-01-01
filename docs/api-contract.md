# API contract v1.4

Shared by `backend-bus` (Rust) and `frontend-bus` (Expo). Change this file first, then the code.

## Conventions

- Base path `/v1`; in public `https://trajeo.be/api/v1`, on the origin of the app: the proxy removes `/api`. JSON, UTF-8, camelCase keys. Times are Unix seconds (UTC) unless the name ends in `Date` (`YYYY-MM-DD`, Europe/Brussels service date).
- Ids are the GTFS ids without the feed prefix: `gr:tec:H2133-24291` -> `H2133-24291`. A live vehicle is identified by `(tripId, startDate)`: the upstream `vehicle.id` changes with each trip and does not identify a physical bus. It is never exposed.
- Errors: `{"error":{"code":"not_found","message":"..."}}` with the matching HTTP status. `code` is stable, `message` is for developers; the app owns user-facing text.
- Lists that can grow use `?cursor=&limit=` and return `{"items":[],"nextCursor":null}`.
- Auth: `Authorization: Bearer <access token>`. Browsing never requires an account.
- Expected times are computed by this backend from the bus position and its last known delay. The upstream feed publishes almost no predictions. `expected` is null when there is no basis for an estimate.
- Every response derived from a feed carries `feedTime`, so the app can show stale data as stale. Lists derived from a feed are therefore `{"feedTime":...,"items":[...]}`.
- The service clock is not always the device clock: in replay mode (development) the service lives at the time of the recording and loops. Compute "in 3 min" from the `X-Service-Time` response header (Unix seconds, on every response) or from `serverTime` in `GET /v1/config`, never from the device clock.
- Station ids lose their prefix too: `tec:s-poulseureglise` -> `s-poulseureglise`.

The section "Exact response shapes" at the end is part of the contract.

### Limits

A request over a limit gets 429 `rate_limited` with `Retry-After`. "30, then 40 per minute" means 30 at once, then 40 per minute.

| What | Per address (IPv4, or IPv6 /64) | Per account or device |
|---|---|---|
| All requests | 120, then 300 per minute | |
| Pages of the site (`/fr/…`, `/sitemaps/…`), by the front proxy | 60, then 120 per minute | |
| `search`, `geocode` | 30, then 120 per minute each | |
| `stops/{id}/departures` | 60, then 150 per minute | |
| `plan` | 10, then 30 per minute | |
| `history`, `history/zone/frames` | 20, then 60 per minute | |
| `history/zone` | 30, then 40 per minute | |
| `me/dashboard/data` | 60, then 120 per minute | 10, then 20 per minute |
| `Statistics` (`/v1/statistics/*`) | 60, then 120 per minute | |
| Sign-in, sign-up and the links of the e-mails | 20, then 10 per minute | see "Accounts" |
| Asking for an e-mail (`password/forgotten`, `me/email/send`) | 10, then 1 every 5 minutes | `me/email/send`: 3, then 1 every 20 minutes. A mailbox has its own count, see "E-mails" |
| Reports | 60, then 60 per minute | 6, then 1 per minute |
| Photos | 20, then 5 per minute | 5, then 1 every 2 minutes |
| Notices about photos | 5, then 1 every 2 minutes | |
| Open data files | 10, then 5 per minute | |
| `/v1/me/boards`, its preview and its links | 30, then 30 per minute | |
| `GET /v1/display` | 60, then 120 per minute for the same link: about thirty screens in one building | 1,200, then 2,400 per minute for one link, all addresses together |
| `POST /v1/televisions` | 20, then 3 per minute; at most 20 televisions waiting behind an address, 200 behind an IPv4 /24 or an IPv6 /48, 10,000 in all | |
| Codes typed that no television shows (`me/televisions/code`, `me/boards/{id}/televisions`) | 30, then 5 per minute | 10, then 1 per minute. A right code costs nothing |
| Asking for an administration account | 5, then 1 every 20 minutes | 3, then 1 every 50 minutes |

- An IPv6 /48 has four times the allowance of an address on every line except the first, where it has 3,000, then 9,000 per minute: a provider gives a /48 to one client, who would otherwise have 65,536 allowances. IPv4 has no such second level, because one IPv4 address is often a whole school or mobile operator already. The figures are chosen for that: a class of 30 can open a zone or a dashboard at the same moment.
- A `zoneActivity` widget counts as one `history/zone` request, but only when its answer is not already known: the same zone is computed once and kept 10 minutes. When the allowance is used up, `me/dashboard/data` answers 429 as a whole.
- **503 `unavailable`** with `Retry-After`: the server has no room for one more large answer. Try again after the delay, with an increasing wait. `routes`, `departures`, `plan`, `geocode`, `statistics` and the requests that check a password also give it when their queue lasts more than 5 s. The bytes of the answers on their way are limited to 32 MB in total and to a quarter of that per address or /48.
- **A reader must take at least 16 KB per second** on average, over 30 seconds, while an answer is waiting for it; otherwise the connection is reset. The app only meets this on a network where the answer would not have arrived in time anyway.
- When the server is short of memory, which only an attack should cause, it resets the connections and sockets that leave data unread for 2 seconds, then refuses new ones for a moment. The app reconnects as after any network loss, with an increasing and random wait.

## Several carriers (v1.2)

This section takes precedence over the older text wherever they differ. Module layout: `architecture.md`.

### Ids

Every GTFS id starts with its carrier: `tec:H2133-24291`, `stib:1`, `delijn:103251`, `sncb:8841004_2`; a parent station likewise (`tec:s-poulseureglise`, `sncb:S8811106`). The app treats an id as an opaque text and never splits it: the carrier is in the field `carrierId`. Ids stored before v1.2 without a prefix are TEC ids and are migrated by the server. The trip ids of De Lijn are shortened to a fixed-size hash.

### `GET /v1/carriers`

`{items:[Carrier]}`, strong ETag. The app hard-codes no carrier: names, colours, modes, links and abilities come from here.

```
Carrier      {id,name,shortName,color,textColor,region,kinds:[kind],website,languages:[lang],
              capabilities:{positions:"measured"|"estimated",delays:bool,alerts:bool,crowding:bool,body:bool},
              attribution:{text,url,license,datasetDate?},available:bool}
              available false = its timetable is not loaded
CarrierStatus {id,available,timetable?:{version,from,to},feeds:[{kind:"positions"|"tripUpdates"|"waitingTimes"|"alerts",feedTime?,fresh,refreshSeconds?}],vehicles}
              refreshSeconds = seconds between two readings at the present pace; null = not read at the moment,
              or recorded samples. See "Pace" in Operations
kind         "train" | "metro" | "tram" | "bus"
```

- `GET /v1/carriers/{id}` -> `CarrierStatus`. `GET /v1/carriers/{id}/tickets` -> `TicketOptions` of that carrier; `products` is empty when we have no checked price, and only the official link is given. `GET /v1/tickets/options` is replaced by it.
- One silent carrier never makes the others stale: `feedTime` of a mixed answer is the most recent one, `stale` is judged for each vehicle against its own feed. `readyz` is good while at least one carrier is fresh.

### Added fields

| Where | Added |
|---|---|
| `Route` | `carrierId`; `kind` may be `train` (`type` 2); `area?`: a short place name that tells apart lines of one carrier with the same number (TEC: Namur, Hainaut...), null when the carrier has none |
| `Stop` | `carrierId`; `kinds:[kind]` served there; `lines` is not included |
| `Vehicle`, `GET /v1/vehicles/{handle}` | `carrierId`, `kind`, `estimated:bool`; `tripId` null when the operator gives no trip |
| Binary record, byte 23 | bit 4 = estimated position. The carrier comes from the route index |
| `Departure` | `carrierId`, `platform?`; `source:"operator"\|"computed"\|"timetable"` says where `expected` comes from |
| `Alert` | `carrierId` |
| `ZoneHistory`, dashboard widgets with a zone | `carriers:[id]`, those whose positions are recorded (measured ones only) |
| Widgets about a route or a stop | `available:false` when the carrier publishes no delays; then `sample` 0 and `data` null |
| `GET /v1/config` | `attributions` has one entry per carrier (`network:<id>`), plus `addresses`; `map:{bounds:[w,s,e,n]}` |

- **Estimated** means: the operator gives no position, and this one is computed from the timetable and the last known delay. Only trips that the operator reports as running are shown. The app must say so on the vehicle, and draw it differently. Speed and "at stop" are never given. Crowding and body reports are refused for it with `409 no_vehicle`, except crowding for a carrier whose `capabilities.crowding` is true, which then is checked against a wider radius (1,000 m).
- Lists accept `carriers=` (ids separated by commas, empty = all): `GET /v1/vehicles`, `/v1/routes`, `/v1/stops`, `/v1/search`, `/v1/alerts`, `/v1/history`. They and the WebSocket accept `kinds=` likewise; `subscribe` takes `carriers:[...]` and `kinds:[...]`. An unknown value gives 400 (on the socket it matches nothing). On `GET /v1/stops`, `kinds=` also keeps its first meaning: `stop` and `station` select the type of stop, the four others the vehicles that serve it, and both can be combined (`kinds=station,train`).
- `GET /v1/search` finds a stop under its French, Dutch, German or English name.

### Itinerary

`POST /v1/plan` takes two more optional fields: `carriers:[id]` and `kinds:[kind]`, empty or absent = all.

```
leg          mode: "walk"|"bus"|"tram"|"metro"|"train"; ride legs add carrierId, from.platform?, to.platform?
Itinerary    adds carriers:[id] in travel order, and transfers as before
```

- Journeys change freely between carriers. A change on foot between two stops is a `walk` leg.
- The minimum time to change is 60 s between buses, trams and metros of one stop, and 240 s when a train is involved, or the operator's own figure when it publishes one, plus the walk.
- No price is computed: each carrier sells its own ticket, and the app links to those of the carriers used.

## Live vehicles

### `GET /v1/live` (WebSocket)

Client to server, JSON text frames:

```json
{"type":"subscribe","bbox":[4.3,50.4,4.6,50.6],"routes":["H2133-24291"]}
```

`bbox` is west,south,east,north. `routes` is optional and narrows the result. A new `subscribe` replaces the previous one. The server answers with a snapshot, then one delta per upstream refresh. A message holds at most 128 vehicles: what does not fit follows at once in more deltas, so a large area is complete after some messages. When the operator's feed stops, deltas still come at most about 18 s apart, whatever the pace, with an unchanged feed time, so that buses turn stale and then disappear. Until a trip's scheduled start, its bus is shown with delay 0 unless it has really left.

Limits per socket: 10 snapshots at once, then 2 per second. Faster subscriptions are not refused: only the last one is answered, as soon as possible. 60 messages of any kind (pings included) at once, then 10 per second; beyond that the socket is closed with code 1008. The snapshots sent to one address are also limited in volume, wide enough for many riders behind one mobile operator. A client that stops reading for 10 s is disconnected. At most 200 sockets per address (`MAX_SOCKETS_PER_IP`). When the server or its proxy has no room for one more, the request gets 503. The app must debounce map moves and wait a little before it reconnects.

Server to client, binary frames, little endian:

| Offset | Type | Field |
|---|---|---|
| 0 | u8 | format version = 1 |
| 1 | u8 | 0 = snapshot (replace all), 1 = delta (upsert) |
| 2 | u16 | number of vehicle records |
| 4 | u16 | number of removed handles |
| 6 | u16 | reserved = 0 |
| 8 | u32 | feed time, Unix seconds |

Vehicle record, 24 bytes:

| Offset | Type | Field |
|---|---|---|
| 0 | u32 | vehicle handle: random, one per `(tripId, startDate)`, never reused for another trip or service day |
| 4 | i32 | latitude x 1e5 |
| 8 | i32 | longitude x 1e5 |
| 12 | u16 | route index (see `GET /v1/routes`) |
| 14 | i16 | delay in seconds, `-32768` = unknown |
| 16 | u32 | position time, Unix seconds |
| 20 | u8 | bearing / 2 (0-179), 255 = unknown |
| 21 | u8 | speed in km/h, 255 = unknown |
| 22 | u8 | crowding: 0 unknown, 1 seats, 2 standing, 3 full (rider reports) |
| 23 | u8 | flags: bit 0 = at stop, bit 1 = position is stale, bits 2-3 = body (0 unknown, 1 standard, 2 articulated, 3 midi; rider reports) |

Removed handles follow as u32 each. A vehicle that leaves the subscribed area is sent as removed.

### `GET /v1/vehicles?bbox=&routes=`
Same data as JSON, for the list alternative to the map and for open data users.

### `GET /v1/vehicles/{handle}`
`{handle, routeId, tripId, headsign, lat, lon, bearing, speedKmh, delay, kind, body:{value,reports}, crowding:{level,reports,updatedAt,mixed,fullToConfirm}, nextStops:[{stopId,name,sequence,scheduled,expected,skipped}], feedTime}`

## Detours (v1.4)

Several vehicles of a line leave their planned route at the same place, follow about the same other way and come back at the same place. Observed by this service from the measured positions of the vehicles, for the carriers that publish measured positions and delays; only announced for the others. Public, without an account. Nothing tells which trips or vehicles were seen.

### `GET /v1/detours?bbox=&routes=&stops=&trips=&carriers=&kinds=&source=&lang=`

Every filter is optional, and they add up. `routes`, `stops` (platforms or stations) and `trips` take at most 50 ids. `source` = `all` (default), `observed` or `announced`. `lang` = `fr` (default), `nl`, `de` or `en`, for the texts of the operators. -> `{detours:[Detour],announced:[Announcement]}`

With `trips`, only the detours that these planned trips meet and that are not over, each with `passages`, and no announcement. The planner itself does not change its results: it is up to the client to warn.

### `GET /v1/detours/{id}?lang=`

-> `Detour`, without `passages`. 404 once it is forgotten.

```
Detour       {id,demo,state,confidence:"high"|"medium",since,lastSeen,ended?,vehicles,bounds:[w,s,e,n],
              ways:[{state,path,skipped,lines:[{routeId,direction,headsign}]}],
              stops:[{id,name,lat,lon,routeIds}],notices:[Notice],
              passages?:[{tripId,afterStopId?,beforeStopId?,missedStopIds}]}
Notice       {alertId,carrierId,header,description,language,url?,samePlace}
Announcement {notice:Notice,since?,routeIds,stops}
```

- **`state`**: `active`; `ending`, the last vehicles drove the planned route again; `over`, enough of them did, `ended` says when, kept 30 min; `unknown`, no vehicle passed for 2 h (night, end of service), which is **not** a return to normal.
- **`ways`**: one per way around and direction. `path` (the way taken) and `skipped` (the part left out) are encoded polylines, in the order of travel. `path` joins positions received 15 to 30 s apart: it is approximate and cuts corners.
- **`stops`**: probably not served, for the lines in `routeIds`.
- **`vehicles`**: different trips that went around. Three at least. `confidence` is `high` from five on, or when the operator announces it at the same place.
- **`notices`**: alerts of the operator on these lines. `samePlace: true` names a stop of the part left out; `false` may be about something else on the line.
- **Times** of an observed detour are rounded to 5 min.
- **`demo: true`**: made by the development tool, in a server in replay mode.
- **Caching**: `ETag`, `If-None-Match` -> 304, `Cache-Control: public, max-age=20`.
- **Errors**: 400 for an unknown filter value; 404 for an unknown detour. An older server answers 404 to both addresses: show nothing.

## Network

- `GET /v1/config` -> what the app needs at start-up (see the shapes below).
- `GET /v1/routes` -> `{version, items:[{index,id,shortName,longName,color,textColor,type,kind}]}`. Strong ETag; the app caches it by the ETag, which also changes when the shape of the answer does. `index` is valid for that `version` only.
- `GET /v1/names?lang=` -> `{language,names:{"Namur Gare":"Namen Station"}}`: the names of stops, of destinations and of lines that the operators write otherwise in this language (`nl`, `en`, `de`, and `fr` for the names that a feed first gives without accents or in Dutch). Every other answer keeps the name of the timetable, and a client replaces it when it shows it. A name that two operators translate in two ways is left out. Strong ETag.
- `GET /v1/routes/{id}` -> route, directions `[{directionId,headsign,shape?,stops:[...]}]` (`shape` is an encoded polyline, precision 5; null when the carrier publishes none: join the stops), active alerts, live vehicle count.
- `GET /v1/shapes?routes=` -> `{items:[{routeId,shapes:[polyline]}]}`: every variant of 1 to 20 lines, both directions, the most used first and at most 32 for a line, to move the vehicles along their street or their rails. For the trains, whose operator publishes no way, it is the shortest one on the tracks of Infrabel through the stations of the trip, straight only beyond the border. Empty for a line without any way; unknown lines are left out. An older server answers 404: the vehicles then go straight from one fix to the next.
- `GET /v1/stops?bbox=` (at most 500; `truncated:true` when cut) and `GET /v1/stops/{id}`.
- **One station per place**: the platforms of a carrier that have the same name, once "perron 7" or "Quai B" is taken off, and lie within 300 m of the next one, belong to one station. When the operator publishes none for the whole place, the server makes one, `<carrier>:place-<id of a member>`. `platform` then holds the "7" or the "B", and `name` no longer does. The ids of the former stations of a single platform remain valid in every path, but are not listed any more.
- TEC names are not in capitals: `Charleroi Gare Centrale`, `Liege Place St-Lambert`. Accents are those of the operator, who leaves them out in the names of towns.
- `GET /v1/stops/{id}/departures?limit=` -> `{feedTime,items:[{routeId,tripId,headsign,scheduled,expected,cancelled,live,vehicleHandle,stopId}]}`. For a station, departures of all its platforms are merged. `cancelled` is also true when only this stop is skipped; such an entry is sorted by its scheduled time and `expected` is null. A trip without a bus on the map leaves the list one minute after its expected time.
- `GET /v1/search?q=` -> routes and stops, accent-insensitive. When no stop matches every word as typed, words of 4 letters and more may hold one typing mistake, and those of 8 and more two; numbers never. The words `gare`, `station`, `train`, `trein`, `SNCB`, `NMBS`, `bahnhof`, `metro` and the like also tell the kind of stop, in any place in the query and with `de`, `du`, `d'` or `van` ignored: "gare de Mons" and "Mons SNCB" find the railway station "Mons", then the stops whose own name holds such a word. `POST /v1/geocode` and the tool `find_stop` follow the same rule. For equal words, railway stations come first, then the metro, then the stops where most vehicles call, there and within walking distance. A place appears once for each carrier. 503 `unavailable` when the server is busy.
- `GET /v1/alerts?routeId=&stopId=&state=active|upcoming|all&lang=&cursor=&limit=`, active alerts by default, 100 a page and 500 at most
- `Alert.language`: the language in which `header` and `description` really are. The operator may have written another one than the one asked for: say so to the reader, and set it on the text for a screen reader.
- `GET /v1/alerts/{id}?lang=` -> `Alert`, whatever its period. 404 once the operator has withdrawn it.
- `GET /v1/disruptions?routes=` -> `{feedTime,items:[{routeId,alerts,cancelled}]}`: number of alerts in force and of trips of today that are cancelled, for at most 50 routes. Unknown routes are left out. An older server answers 404: the state of the lines is then unknown, not calm.

## Network statistics (v1.3)

Punctuality of the network and of each line by day, ISO week, month and year, public and without an account. Built from trips observed by this service: nothing exists before its first whole day. Computed once a day, after midnight; a period in progress goes up to yesterday.

A **period** is written `2027-03-05`, `2027-W09` (ISO week), `2027-03` or `2027`, from 2020 on, in Brussels time.

### `GET /v1/statistics/range`

-> `{demo,from?,to?,collecting,latest?:{day,week,month,year},carriers:[{id,from,to}]}`. `from`, `to` (dates) and `latest` (periods) are null before the first whole day; `collecting` says that trips are being counted now. Carriers that publish no delay are not in the list.

### `GET /v1/statistics/network?period=&carrier=&kind=&days=&years=`

`carrier` and `kind` default to all; `days` = `all` (default), `working` (Monday to Friday without Belgian public holidays) or `resting`; `years` 1 to 10, default 5. -> `Report`.

### `GET /v1/statistics/lines/{routeId}?period=&days=&years=`

`Report` with `line`. `routeId` may be an id of an earlier timetable; `line.routeId` is the last known one. 404 when nothing was ever counted under this id.

### `GET /v1/statistics/lines?period=&carrier=&kind=&days=&order=&limit=`

Ranking. `order` = `late` (default, least punctual first), `punctual` or `cancelled`; `limit` 1 to 50, default 10. -> `{demo,period:Period,minimumTrips,ranked,tooSmall,items:[Line + Figures]}`. Only lines with `minimumTrips` measured trips are ranked (30 for a day or a week, 100 beyond); `tooSmall` counts the others.

```
Report     {demo,line?:Line,period:Period,navigation:{previous?,next?,units:{day,week,month,year}},
            figures?:Totals,parts:[{period,figures?:Totals}],hours?:[Figures + {hour:0..23}],
            previous?:Comparison,years:[Comparison]}
            figures null = nothing observed
            parts: days of a week or month, months of a year, those to come included; empty for a day
            hours: null for a line, except for whole months that are over with days=all; then only trips and onTimeShare
            navigation: null = no data that way; units = the periods of each length around this one
Period     {id,unit:"day"|"week"|"month"|"year",from,to,until?,complete}     dates; until = last counted day when not complete
Figures    {trips?,onTimeShare?,medianDelay?,p90Delay?,cancelled?,cancelledShare?}
Totals     Figures + {observedShare,observedDays,workingDays,carriers:[id]}
Comparison {period:Period,figures?:Totals,caveats:["coverage"|"carriers"|"days"|"sample"]}
Line       {routeId,carrierId,kind,shortName,longName}
```

- **A trip** counts once, when it passes the middle of its route, at the time it was observed. `trips` = measured trips, without the cancelled ones; `cancelledShare` = cancelled / (measured + cancelled). On time: less than 1 min early and less than 3 min late. Delays in seconds.
- **Rounding**: counts to the nearest 5, null under 5, zero included. Shares by steps of 0.05 under 100 trips, 0.01 under 1,000, 0.001 beyond. Median from 5 trips, `p90Delay` from 10. The sum of the parts may differ from the total.
- **A line**: its days with fewer than 5 trips are left out, and only join the total of a whole month once that month is over.
- **Coverage**: `observedShare` = part of the time during which delays were received, mean of `carriers`.
- **`previous`** = the period before; for a day, the same weekday a week earlier. **`years`** = the same month, week number or year, newest first; for a day, the same weekday of the same ISO week. The asked period is in the list. Week 53 only meets years that have one. When the asked period is not over, the others stop at the same point (`until`).
- **`caveats`**: `coverage` (observed shares more than 0.15 apart, or one under 0.5), `carriers` (not the same ones), `days` (share of weekends and holidays more than 0.1 apart), `sample` (no share can be given). With `coverage`, `carriers` or `sample`, do not show a difference. Ignore the difference too for a value you do not know.
- **Caching**: strong `ETag`, `If-None-Match` -> 304. `Cache-Control: public, max-age=86400` when every month behind the answer is over, else 600.
- **Errors**: 400 for an unknown period, carrier, kind or value; 404 for an unknown line; 429 beyond the limit (`Statistics`: 60 at once, 120 a minute, per address); 503 when the server is busy.
- `demo: true`: made-up figures of a server in replay mode; the app says so on every page.

## Road traffic seen from the buses (beta)

- `GET /v1/traffic?bbox=west,south,east,north&zoom=` -> `{time,demo,windowMinutes,area:{servedMeters,freeMeters,slowMeters,jammedMeters},items:[{id,state,line,ratio,trips,minutes,reference,from?,to?}]}`. Public. 404 `not_found` unless `TRAFFIC_ENABLED=true`; `trafficEnabled` of `GET /v1/config` tells it beforehand.
- An item is one direction of a piece of street, 200 to 500 m long. `state` is `free`, `slow` or `jammed`. **A street that is not in the list is unknown**, which is the usual case: never show it as free.
- It speaks of buses, not of cars. Only buses whose position is measured and given with a trip count. Trams, metros and trains do not.
- At least 3 different trips agree on a state within `windowMinutes`. `trips` is how many, `minutes` the time since the first of them.
- `ratio`: times slower than normal, to the nearest half, at most 4 (read it as "4 or more"). `reference`: what normal is, `usual` (time usually taken here at such an hour) or `timetable` (planned running time, coarser, until the usual one is learnt). No speed is given.
- `line`: encoded polyline, precision 5, in the direction of the buses. It is simplified for `zoom` (0 to 24, 16 when missing). `from` and `to`: names of the stops at both ends, left out below zoom 11.
- `area` is in metres, each direction apart. `servedMeters` is all streets with a bus, known or not.
- `time` is null until the first computation. States are computed at most once a minute. ETag; `Cache-Control: public, max-age=20`.
- `id` changes with the timetable. `demo:true`: computed from a recording.

## Address search

- `POST /v1/geocode` `{query,near?:{lat,lon},limit?}` -> `{items:[Place]}`, best first. `limit` is 8 by default, 20 at most. A query under 2 letters or digits gives an empty list, over 200 characters 400.
- `POST /v1/geocode/reverse` `{lat,lon}` -> `{item:Place|null}`: the nearest known address within 250 m.
- It runs on our own index, built offline from the BeSt Address register. No query is ever sent to a third party or logged: an address someone types is personal data. POST keeps it out of URLs.
- Accent- and typo-tolerant; understands "rue de fer 12 namur", "12 rue de fer", and French or German street names. The last word may be unfinished. `near` ranks half-typed streets by distance.
- Stops are part of the results (`kind:"stop"`, with `stopId`). When there are enough of both, half of the list is kept for addresses and a quarter for stops, so neither kind crowds out the other.
- Without an index on the server: 503 `unavailable`. Limit: 30 requests at once, then 120 per minute per address.
- The licences to show are in `attributions` of `GET /v1/config`: ids `network:<carrier>`, `addresses` and `rails`.

## Time travel

- `GET /v1/history/range` -> `{from,to,stepSeconds,demo,film}` that is actually available: `from` is the first recorded frame. Both are null before the first one. Outside this range `GET /v1/history` answers 200 with an empty body. `film` says who can be watched moving: `all`; `general` = `GET /v1/history` only, `zone/frames` gives 404; `none` (the default) = neither, both give 404. Only `none` prevents following one bus: with `general`, the caller can still filter the whole map. The app hides the player accordingly. The statistics do not depend on it.
- `GET /v1/history?from=&to=&bbox=&routes=` -> binary: a sequence of `u32 byteLength` + snapshot frame (same layout as live). At most 30 minutes per request. Optional `step=` (seconds) thins the frames for fast playback. Route indexes are those of the current `GET /v1/routes` version; 65535 = the route no longer exists. Handles are renumbered for each request. Retention is configurable, 30 days by default.
- History is coarser than the live map, already when it is written: one frame every 30 s at most (`stepSeconds`), positions rounded to 0.001 degree (about 110 m by 70 m), delay to the minute, bearing to 30 degrees, position time = frame time, "at stop" never set, speed always 255. Smooth the movement between frames and do not draw a bus as if it were exactly on its street.
- In live mode the history starts 15 minutes in the past (`history.delayMinutes` in `GET /v1/config`; 0 in replay).

### Inside a circle

- `POST /v1/history/zone` `{center:{lat,lon},radiusMeters,from,to,routes?}` -> `ZoneHistory` (shapes below). `radiusMeters` 100 to 5000; `from` <= `to`; at most the retention period plus one hour; at most 50 `routes`, empty = all. Otherwise 400. Works without an account. The circle is not logged, and not stored beyond the 10 minutes its answer is kept in memory.
- **The question is rounded, and the answer says to what.** `zone` holds the circle and the period that were really counted: **draw this circle and show these hours, not those of the user.** The centre goes to a grid of 0.00225 by 0.00353 degree (about 250 m; it moves by 177 m at most), the radius to the nearest 250 m (250 at least, 5000 at most), `from` down and `to` up to the whole hour. `to` never passes the last hour that is over, and the period has one hour at least.
- `POST /v1/history/zone/frames`, same body, at most 30 minutes -> same binary stream as `GET /v1/history`, limited to the circle. Handles are renumbered for each request. 404 before the first recording, or when `film` is not `all`. This one is not rounded: it shows positions that were public.
- **A passage** is one trip that is inside the circle at some time of the period, counted once, when it first is; its delay is the one at that moment. A trip that comes back is not counted again, unless 15 minutes or more of recording are missing in between.
- **Coverage.** `coverage.observedShare` is the recorded part of the period, 0 to 1. `to` is cut at the end of what can be shown. An hour or a day that is absent was not recorded; one with zero was recorded without a bus. `observedShare` of a day only counts the part of that day inside the requested period: a request that starts at 18:00 with full recording since then gives 1 for that day.
- **Hours** are hours of the day in Brussels, 0 to 23, summed over the period.
- **Counts are published by steps of five.** `passages` and `count`, for the zone, each hour, each day and each line, are the nearest multiple of 5, and **null when there were fewer than 5, zero included**: show "fewer than 5", never 0. A line with fewer than 5 passages is not listed. Because of the rounding, hours, days and lines do not add up exactly to the total.
- **Small samples.** Under 5 known delays, `medianDelay` and `onTimeShare` are null; under 10, `p90Delay` is null, because it would be the delay of one single bus. In zones `onTimeShare` goes by steps of 0.05. A quantile is the smallest value that enough passages do not exceed (nearest rank).
- **Accuracy.** Positions are rounded (at most about 66 m off) and joined by straight lines between frames 30 s apart, so a trip can be wrongly counted or missed at the edge. On synthetic trips in four cities, compared with exact positions: about 6 % missed and 6 % added at 100 m, 2 to 3 % either way from 250 m to 1 km, under 0.5 % at 2 km and more. Delays are whole minutes, so "on time" is here a rounded delay of 0 to 2 minutes.
- Vehicles without a known trip count in `passages`, not in `routes`.
- 503 `unavailable`, with `Retry-After`, when the server is busy; also, rarely, while the recent history is being indexed.
- No trip id, handle or list of passages is returned: only counts and quantiles.

Why these steps. Without them, two questions that differ by a few metres or minutes give two exact counts, and the difference describes one bus, hence one driver. On the grid, close questions are the same question; two different ones differ by a ring of 250 m or a whole hour, and counts by steps of five hide what one passage changes. This protects the **statistics** only: while the film is on, it shows each bus.

What this protects, and what it does not. A recorded bus cannot be looked up in the live map by its position and time, two answers cannot be linked by handles, and no speed can be computed for a stretch of road. It is **not anonymous**: route, place, time and delay are enough, with the public timetable, to tell which scheduled trip a recorded bus was serving, and whoever recorded the live map at that moment can match most buses in spite of the rounding (502 of 522 in our test). Neither gives a driver's name, but an employer or a colleague who knows the duty roster could make the link. The retention period and the information given to drivers must take this into account.

## Itinerary

- `POST /v1/plan` `{from:{lat,lon},to:{lat,lon},time,arriveBy,maxWalkMeters}` -> `{itineraries:[{departure,arrival,transfers,walkMeters,legs:[{mode,from,to,departure,arrival,carrierId,routeId,tripId,headsign,stops,shape?,delay}]}]}`; modes and carriers: "Several carriers"
  - Three to five journeys when the network allows it, the next departures included; none is beaten by another one in departure, arrival and number of changes at once.
  - The `from` and `to` of a walk to or from a stop carry `name`, `stopId` and `platform?`. A walk between two stops of the same name is a change of platform, and may last 0 seconds.

It is a POST so that coordinates never end up in URLs or access logs. They are not stored. With `arriveBy`, results that arrive more than 12 hours before the deadline are left out: an empty list means that no reasonable journey exists. Departures of the following day are proposed only when there is nothing sooner. The answer also carries `feedTime`, `walkingApproximate:true` (walking is straight-line distance x 1.3) and `ranking`, the public sort criterion.

## Accounts

- `POST /v1/auth/register` `{email,password,displayName,birthDate,termsVersion,kind?,language?}` (`language`: `fr`, the default, `nl` or `en`; `kind`: `user`, the default, or `merchant`; any other is refused with 400; `birthDate` is checked against the minimum age of 13, then discarded; the accepted terms version and date are stored), `POST /v1/auth/login`, `POST /v1/auth/refresh`, `POST /v1/auth/logout`
- `X-Device-Id` (random UUID made by the app, kept in its secure storage) should be sent with `register` and `login`: a device that already signed in is not slowed down while someone else guesses the password.
- `PATCH /v1/me` with `email` or `newPassword` needs `currentPassword`. A password change ends every session at once, access tokens included; the answer then holds a new `session` (same shape as `login`), which the app must store. `DELETE /v1/me` needs the body `{currentPassword}`. A wrong or missing current password gives **403** `invalid_credentials`, not 401: the access token is still good and must not be renewed. Wrong ones are counted per account and address (5, then 1 per minute), and per account from anywhere (20, then 1 every 5 minutes): the one that uses up this last count also ends its session. Signing in is not concerned, so nobody can shut the owner out.
- An access token belongs to its session: after `logout`, a password change or the reuse of a refresh token, it gives 401 at once.
- Wrong passwords are counted per account and address or /48 (5, then 1 per minute) and apart for each known device (10, then 2 per minute). Good ones are not counted. Past 100 failures for one account, all addresses together, a **new** device is not refused but waits 3 seconds for its answer: keep the button in its loading state.
- `weak_password` also covers common passwords (`password123`, `azertyuiop`, dates).
- `GET|PATCH|DELETE /v1/me`, `GET /v1/me/export` (data portability; also holds `lastActiveDate`, `knownDevices:[{lastSignInDate}]`, `sessions:[{expiresAt}]`, `notifications:[{key,subject,date,delayMinutes}]`, `recentConfirmations:[date]`, `zones:[Zone]`, `commutes:[Commute]`, `dashboard:[Widget]` or null, `moderationDecisions`, `boards`, `administrationRequest`, `commuteRules`, `commuteAlerts`, `accountDecisions`, `waitingEmails:[{kind,content,keptUntil}]`, and `adminActions`, what an admin did, without saying to whom)
- A suspended account: sign-in with the right password gives 403 `suspended`, everything else 401. `DELETE /v1/me` gives 409 `last_admin` to the last admin.
- `GET|PUT|DELETE /v1/me/favorites/{kind}/{id}` with `kind` = `route` or `stop`; `PUT` body `{notify:{alerts,delayMinutes,days,from,to}}`. When `from` equals `to`, the window lasts 24 hours from that time. With `alerts`, a favourite stop also announces a departure that will not serve it, within the hour (push data `{type:"skipped",routeId}`).
- `POST|DELETE /v1/me/devices` `{pushToken,platform}`. A phone belongs to the session that registered it and leaves with it: logout, revocation, expiry and password change remove it, so the app needs no `DELETE` at logout. **After a password change the app must `POST` its token again** with the new session. A token already known moves to the session that sends it.

### E-mails (v1.7)

`mailEnabled` of `GET /v1/config` tells whether the service sends e-mails. When it does not, the two routes that ask for one give 404 `feature_disabled`, no address can be confirmed, and nothing asks for it.

| Route | |
|---|---|
| `POST /v1/auth/password/forgotten` `{email}` | 202 without a body, whether an account has this address or not: the service looks for it later, when it sends. 503 `unavailable` when too many questions wait |
| `POST /v1/auth/password/link` `{token,key}` | Opens the link for one page: `{gives:"password"\|"address"}`. `token` is the secret of the e-mail and `key` 43 characters of base64url that the page draws at random and keeps in memory. The same pair may be sent again; another `key` gives 409 `link_opened` |
| `POST /v1/auth/password/reset` `{token,newPassword}` | `token` is the `key` of the opened link. A session, as `login`. Ends every other session, deletes the API tokens and forgets the devices that had signed in; televisions stay connected. 400 `weak_password` leaves the link usable; 409 `address_unproven` when the link gives `address` only |
| `POST /v1/auth/password/take-back` `{token}` | The same `key`. 204: the account that used this address has none any more, and the address is free |
| `POST /v1/me/email/send` | 202: sends the link of the address again. 409 `already_verified`, 429 when the mailbox received enough, 503 when no confirmation leaves any more today |
| `POST /v1/me/email/verify` `{token}` | `User`. Only with a session of the account that the link was sent for |

- A link is `<SITE_URL>/account/reset#<secret>` (30 minutes) or `<SITE_URL>/account/confirm#<secret>` (24 hours). What follows the `#` reaches no server, hence no log; the page puts it in the body of a POST and takes it out of the address. The browser keeps it in its history all the same: this is why a link for a password works for the page that opened it first, and for no other. The link of an address needs a session of its account, so it is not exchanged. A link works once. 404 `link_expired` answers a link that never was, was used, or is too old.
- `User.emailVerified`: false for every account made before this version, and after a change of address. Those accounts keep working. Only a request for an administration account needs a confirmed address.
- **An address registered by somebody else.** `gives` is `address` when nobody ever confirmed the address and `X-Device-Id` is not that of a device that signed in to the account: the service cannot tell who made it, so the link never opens it. The holder of the mailbox takes the address back, then signs up. The account stays with whoever made it, with an empty `email`, until they give another one.
- Send `X-Device-Id` with `forgotten`, `link` and `reset`, as with `login`. A device that signed in to the account has its own count of messages, which strangers cannot use up.
- One mailbox receives at most, whoever asks: a new password 3 an hour and 5 a day (as many again for known devices, and for an address that was not proved), a confirmation 3 an hour and 6 a day, never two of a kind within 50 seconds, and other notices 6 an hour and 10 a day. `ann+shop@` counts as `ann@`. What is beyond is dropped without a word.
- An account changes its address 3 times, then twice a day: 429 beyond. One network gets 10 first links, then one every 100 minutes: an account made beyond that exists, without a message, and `POST /v1/me/email/send` answers 429.
- Also sent: a notice when the password changes, and to the former address when it was proved and the account leaves it, the answer to a request for an administration account, a suspension, a reactivation and a deletion by an admin, and to the admins, once a day at most, the number of requests that wait. The reason of an admin is written only to a confirmed address.
- `User.language` (`fr`, `nl`, `en`): language of the e-mails and of the notifications, set with `PATCH /v1/me` `{language}`. The alerts of its commutes change with it.

### Kinds of accounts (v1.6)

`User.kind`: `user` (every account made before this version), `merchant`, `administration` or `admin`. It says nothing about `role`, which stays the word of the moderation: an admin is not a moderator unless `set-moderator` made him one, and the other way round. Each route checks the kind on the server. API tokens open none of these routes.

| | `user` | `merchant` | `administration` | `admin` |
|---|---|---|---|---|
| Chosen by the person | yes | yes | no: asked for, an admin decides | no: command of the server |
| Boards `departures` | | 5 | 20 in all | |
| Boards `watch` | | | yes | |
| `/v1/admin/*` | 403 | 403 | 403 | yes |

- `PUT /v1/me/kind` `{kind:"user"|"merchant"}` -> `User`. 403 for an administration or an admin, 409 `boards_left` when going back to `user` with boards left.
- `GET /v1/me/administration-request` -> `{request:AdministrationRequest|null,openFrom?}`; `openFrom` is the time from which the account may ask, three days after it was made: 403 `account_too_new` before. `PUT` `{organisation,position,email,reason}` (120, 120, an e-mail, 1,000 characters) -> the same, 409 `request_waiting` while one waits, 503 when 200 wait, 403 `email_unverified` when the service sends e-mails and the address of the account is not confirmed; `DELETE` -> 204. The answer is sent to the address of the account. The e-mail of the form is not verified and nothing is sent to it. Decided requests are deleted after 180 days, and so are those that nobody answered.
- `AdministrationRequest` = `{organisation,position,email,reason,createdAt,state:"new"|"accepted"|"refused",decidedAt?,answer}`.

### Boards and displays (v1.6)

A board is shown by a television connected with a short code (v1.7, next section), or through a link that opens it and nothing else. `Board` = `{id,name,content,createdAt,updatedAt,link?,televisions:[Television]}`.

- `GET /v1/me/boards` -> `{items:[Board],limit}`. `limit` 0: this kind has no boards; those it had are still listed and can be deleted, and their links show nothing.
- `POST /v1/me/boards` `{name,content}` -> 201 `Board`; `GET|PUT|DELETE /v1/me/boards/{id}`. 403 when the kind may not have this content, 409 `conflict` past the limit (also for the link of a board above it: an account that lost its kind only shows its oldest boards), 404 `unknown_line`, `unknown_stop`. Another person's board: 404.
- `POST /v1/me/boards/preview` `{content}` -> `{data:BoardData}`, nothing is saved.
- `POST /v1/me/boards/{id}/link` -> 201 `{secret,board}`: `dsp_` + 43 characters, given this once, kept as a hash. It replaces the former one, which stops at once. `DELETE` -> 204. A link that no screen used for 365 days is removed.
- `GET /v1/display` with `Authorization: Bearer <secret>` -> `{name,theme,language,data:BoardData}`. The secret is the one of a link (`dsp_`) or of a television (`tvd_`). 401 `link_ended`: unknown, replaced, cut, or its owner is suspended or may not have it any more. The page of the app takes the secret after the `#` of its address, which no browser sends to a server: it is in no address of a request, hence in no log. Ask every 15 seconds.
- `content` is one of
  - `{type:"departures",place,routeIds,kinds,theme}` with `place` = `{type:"stops",stopIds}` (1 to 8) or `{type:"area",name,lat,lon,radiusMeters}` (100 to 1,000 m, the 40 nearest platforms);
  - `{type:"watch",carriers,routeIds,stopIds,area?,widgets,theme}`: at least one carrier, line, stop or area; `area` 100 to 5,000 m; `widgets` 1 to 7 of `vehicles`, `delays`, `cancelled`, `detours`, `alerts`, `departures`, `punctuality`.
  - `routeIds` 60 at most, empty = every line; `theme`: `auto`, `light` or `dark`; `language`: `fr` (default), `nl`, `en`, or `turns` for a screen that shows the three one after the other.
- **A depot** is an `area` with a name, and the lines that the person picks. The open data of the four carriers link no line, trip or vehicle to a depot (GTFS archives of December 2026: some stops are named "Dépôt" or "Stelplaats", nothing more). The service does not guess.
- **Where an area is.** Everything about an `area` is measured from the middle of a square of about 50 m that holds its centre, and `distanceMeters` is a multiple of 50. Nothing in the answer depends on the exact centre, so a link that is spread does not give more than this square.
- `BoardData` = `{type,time,feedTime,demo,silentCarriers,missing,lines:[Route],stops:[{id,name,distanceMeters?}]}` + the parts asked for. `silentCarriers` have no fresh data: their times are those of the timetable. `missing` counts lines and stops that left the timetable.
  - `departures:[Departure]`, 20 at most.
  - `vehicles:{total,estimated,near?,byCarrier:[{carrierId,vehicles}]}`; `near`: inside the area.
  - `delays:{known,early,onTime,late,veryLate,lines:[{routeId,vehicles,late,medianDelay}]}`: under -60 s, up to 180 s, up to 600 s, beyond. 8 lines at most.
  - `cancelled:{count,items:[{routeId,headsign,from,scheduled}]}`, `detours:{count,items:[{id,since,routeIds,missedStops,missedCount}]}`, `alerts:{count,items:[{id,carrierId,header,language,headers?,routeIds}]}`, in the language of the board; `headers` = `{fr,nl,en}` only for `turns`, 8 items at most.
  - `punctuality:[{carrierId?,routeId?,from,to,onTimeShare?,medianDelay?}]`: the last 7 days counted, for the lines chosen (10 at most) or else the carriers.
  - No vehicle, no block and no driver: a board gives totals and lines.

### Televisions connected with a code (v1.7)

The television shows a code; the owner of a board types it, signed in elsewhere. The code opens nothing by itself: the secret of the display only goes to the television that asked for the code.

- `POST /v1/televisions` -> 201 `{code,secret,expiresIn}`. `code`: 8 characters among `23456789CFHJKMNPRTVWXY`, good for 10 minutes and one connection, to show in two groups of four. `secret`: `tvw_` + 43 characters, never to show. 503 when too many wait. After a restart of the server the codes are gone: `code_ended`, then another one.
- `GET /v1/televisions` with `Authorization: Bearer <tvw_…>` -> `{secret:null}` while nobody typed the code, then `{secret:"tvd_…"}`. Ask every 5 seconds. The answer can be lost: asking again gives another secret and ends the former one, until the first `GET /v1/display`, or for a day. 401 `code_ended`: ask for another code.
- `DELETE /v1/televisions` with the `tvd_` secret -> 204: the television lets go of its board.
- `POST /v1/me/televisions/code` `{code}` -> `{code,waitingSince,sameNetwork}`; connects nothing. `sameNetwork`: the television and the person have the same public address. To show before the person confirms, with the name of the board. Capitals, spaces and hyphens do not matter; `Z S G B U` are read as `2 5 6 8 V`. 404 `unknown_code`, the same answer for a code that never was, ran out or was used.
- `POST /v1/me/boards/{id}/televisions` `{code,name}` (name: 1 to 60 characters) -> 201 `Television`. 404 `unknown_code`; 409 `conflict` past the limit, and the code is still good. `DELETE …/{television}` -> 204.
- `Television` = `{id,name,createdAt,lastUsedDate?,on}`; `on`: it asked for its board less than a minute ago.
- A merchant has 10 televisions at most, an administration 60, all boards together. After a change of kind the oldest ones are shown.
- Each television has a secret of its own: replacing or cutting the link of the board changes nothing for the televisions, and disconnecting one changes nothing for the others. All stop with the board, the suspension of the account (they come back when it is lifted) and its deletion. A television that shows nothing for 365 days is removed.

### Administration of the accounts (v1.6)

Kind `admin` only. An admin never receives a password, a token, a favourite, a place, a commute or the content of a board.

- `POST /v1/admin/accounts/search` `{query?,kind?,suspended?,cursor?,limit?}` -> `{items:[AccountSummary],nextCursor}`, with masked e-mails (`so***@town.example`); `query` is part of an e-mail or of a name, or a whole id. A `POST`: an e-mail does not belong in an address.
- `GET /v1/admin/accounts/{id}` -> `{account:AccountSummary,log:[LogEntry]}`, with the whole e-mail. The log tells the day after how many accounts an admin opened: one line a day, `opened:12`, about no account.
- `PUT …/{id}/kind` `{kind,reason,currentPassword}` (`user`, `merchant`, `administration`), `PUT …/{id}/suspension` `{reason,currentPassword}`, `DELETE …/{id}/suspension` `{currentPassword}` -> the same; `DELETE …/{id}` `{reason,currentPassword}` -> 204. `currentPassword` is the password of the admin. 409 `last_admin`: the last working admin cannot be demoted, suspended or deleted, by himself neither. 403 `other_admin`: an admin does nothing to another one; only `set-admin <id> --revoke` on the server does, after which the account is a plain one. The admin is checked again where the change is written: a suspended one finishes nothing.
- Suspension ends at once the sessions, the phones, the API tokens (deleted) and the displays (their links work again after reactivation). `/v1/live` needs no account and is therefore not tied to one.
- `GET /v1/admin/requests?state=&cursor=&limit=` -> `{items:[AskedRequest],nextCursor,waiting}`; `POST …/{id}` `{decision:"accepted"|"refused",requestId,answer?,currentPassword?}` -> 204; `answer` is required to refuse, `currentPassword` to accept. `requestId` comes from the list: 409 `request_changed` when the person sent another request since. `POST /v1/admin/refusals` `{requestIds,answer}` (1 to 100) -> `{refused}`, the same answer to several; those that changed are left out.
- `GET /v1/admin/statistics?days=1..90` -> `{accounts:{total,byKind,suspended,moderators},waitingRequests,boards,displayLinks,televisions,apiTokens,liveConnections,displays,emails,days:[{date,newAccounts,activeAccounts,requests,errors,mostLiveConnections,mostDisplays}]}`. Totals only, kept 731 days, counted since the update to this version. The two last ones are read every 10 minutes. `emails` is null when the service sends none, else `[{name:"passwords"|"confirmations"|"notices",sent,most,isNearlyFull}]` for the last 24 hours. `activeAccounts` is null for today: watched as it moves, it would tell when somebody comes.
- `GET /v1/admin/log?cursor=` -> `{items:[LogEntry],nextCursor}`. No route changes it, and the database refuses to change a line; lines leave after 365 days.
- `AccountSummary` = `{id,email,displayName,kind,moderator,createdAt,suspendedAt?,boards}`; `LogEntry` = `{at,admin,adminName?,account,accountName?,action,reason}`; `admin` is `operator` for the command of the server, `adminName` the name the admin had at that time. `action`: `kind:…`, `suspended`, `reactivated`, `deleted`, `request:accepted`, `request:refused`, `password:refused` (a wrong password typed in a session of this admin), `opened:<number>`.
- The first admin: `bus-backend set-admin <account id> --confirm` on the server, for an account that exists. `--revoke` takes the kind away from an admin, and refuses any other account.

## Zones, commutes and dashboard

Account required; only the owner can read them (404 `not_found` for anyone else). They are typed in by the user, included in the export and deleted with the account. The server never records which trips a user takes.

- `GET|POST /v1/me/zones`, `PATCH|DELETE /v1/me/zones/{id}`: `Zone`, at most 10.
- `GET|POST /v1/me/commutes`, `PATCH|DELETE /v1/me/commutes/{id}`: `Commute`, at most 5. Unknown stops or routes, the same stop twice, or `between` not in order: 400.
- Lists are `{items:[...]}`. `POST` answers 201 with the item, `PATCH` takes any subset of the fields and answers the item, `DELETE` answers 204. `name` has 1 to 60 characters. A reached quota gives 409 `conflict`.
- `GET|PUT /v1/me/dashboard` `{widgets:[{id,type,params}]}`. At most 12, otherwise 409 `conflict`. `id` is chosen by the app: 1 to 100 bytes, different for each widget. `params` holds exactly the parameter of its type. Before the first `PUT`, the answer is built from the favourites: the first route gives `routePunctuality` and `routeByHour`, the first stop `stopReliability`, then always `disruptions` and `contributions`. An empty list is kept as it is.
- `GET /v1/me/dashboard/data?period=7d|30d|12m` -> `{feedTime,demo,widgets:[{id,type,coverage?,sample,data?}]}`, in the order of the dashboard. The period counts whole days in Brussels, today included; `12m` starts on the first day of a month. 503 `unavailable` when the server is busy.
- `data` is null when `sample` is under 5. A widget about a zone or a commute that does not exist (any more) has `sample` 0, `data` and `coverage` null.
- `demo:true`: the feeds are recorded samples and the figures are not real. Demonstration and real data are stored apart and never mix.

| Type | `params` | `sample` counts | `data` |
|---|---|---|---|
| `routePunctuality` | `routeId` | trips | `{onTimeShare,networkOnTimeShare?,days:[{date,passages,onTimeShare?,networkOnTimeShare?,observedShare}]}` |
| `routeByHour` | `routeId` | trips | `{hours:[{hour,passages,medianDelay?,p90Delay?}]}` |
| `stopReliability` | `stopId` | passages at the stop, all its platforms | `{medianDelay,p90Delay,onTimeShare,routes:[RouteDelay]}` |
| `commute` | `commuteId` | measured and cancelled arrivals of its departures | see below |
| `zoneActivity` | `zoneId` | passages | `{passages?,medianDelay?,hours:[HourCount],days:[DayCount],zone}`, at most the retention period; rounded and counted as in "Inside a circle" |
| `crowdingByHour` | `routeId` | rider reports with a checked position, one per rider and trip | `{hours:[{hour,reports,seats,standing,full}]}` |
| `disruptions` | none | trips of the favourite routes, cancelled ones included | `{cancelled,alerts,routes:[{routeId,cancelled,alerts}]}`: cancellations of the period, alerts in force now. An alert in force gives `data` whatever the sample |
| `contributions` | none | own reports | `{reports,confirmed,confirmations,points}`, always present; `coverage` null. Reports settled before version 1.1 are only counted when someone agreed |

- **What is measured.** Delays given by the operator at each stop, in seconds, rounded to 30 s. A trip counts once for its route: at its first measure from the middle of its way on. "On time" is less than 3 minutes late and less than 1 minute early, on the exact delay. Same threshold and quantiles as for zones.
- **`commute`** `{usualDelay?,cancelledShare?,departureFor90?,arriveBy,departureRouteId?,departureSample?,departureOnTimeShare?,departureDate?}`. `departureFor90` ("HH:MM") is the last direct departure inside `between` that reached the arrival stop by `arriveBy` (the end of `between`) at least 9 times out of 10, cancellations counting as failures. It is judged on the last 30 days whatever the period, on the chosen weekdays, from the arrivals of the same line at the same scheduled minute; `departureSample` is their number, at least 10, otherwise the departure is not proposed. Null = no departure is proven that reliable. `departureDate` is the day whose timetable was read: the next day of the commute, today only while one of its departures can still be taken; a day whose timetable was measured less than half as much as that of another day ahead, as on a holiday, is passed over. `usualDelay` is the median at arrival over all the departures of the window.
- **How long.** The counters of each day, and the detail by scheduled time that `commute` needs, are kept as long as the positions (30 days). After that a month is one block, kept 25 months: by line, by stop and by hour, without the cells of fewer than 5 passages, plus the daily total of each line and of the network. So no counter that describes one single passage is older than the positions, except in a month that is not over yet for all its days: at most 61 days. In `12m`, small lines can therefore show fewer passages than they had. No trip or vehicle id is kept, but a line, a stop and a scheduled minute are enough to tell which trip it was: the detail is never published.

## Cancelled journey alerts

"Your 07:42 bus is not running", with the next departure. The switch belongs to a commute; there is no other object to create. Account required, only the owner can read them, off until the person turns it on.

- `GET /v1/me/commute-alerts` -> `{demo,rules:[CommuteRule],items:[CommuteAlert]}`: the switches that are on, and the alerts of the last 48 hours, the latest first.
- `PUT /v1/me/commutes/{id}/alert` `{minutesBefore?,departure?,quiet?,showPlaces?,language?}` -> `CommuteRule`. Turns it on, or changes it: what is left out takes its default. `minutesBefore`: 10 to 120, default 30. `departure`: usual time, inside `between`, by default its start. `quiet`: `["22:00","06:30"]`, may cross midnight, null = none. `showPlaces`: the names of the two stops may be in the text of the notification, default false. `language`: `fr` (default), `nl` or `en`, for the text of the notification. `DELETE` turns it off and forgets its alerts: 204.
- `GET /v1/me/commute-alerts/{id}` -> `CommuteAlert`, its next departure searched now if it was not yet. `DELETE`: 204. Alerts leave by themselves after 48 hours.

What is watched: the first **direct** departure between the two stops at or after `departure`, on the chosen lines, in the timetable of that day (a holiday has its own). From `minutesBefore` until it leaves, the server looks at what the operator says of this trip:

- `cancelled`: the operator cancels the trip, or says that it does not serve one of the two stops (`reason`). Nothing else counts: a trip that disappears from the feed is not cancelled.
- `restored`: the operator speaks of the trip again and it runs. Silence is not enough either.
- When the last trip updates of the carrier are too old, nothing is told and nothing changes; `fresh` is then false.
- `next`: the journey that arrives first when leaving at the time of the cancelled departure or later, whatever the line and the carrier, changes and walks included, within three hours. `nextState`: `found`, `none` (nothing else was found), `pending` (not searched yet: ask for the alert alone). `next.unconfirmed`: carriers that do not say, or not now, whether a trip is cancelled.
- One notification for a journey and a day, then at most one of each kind: the next departure is cancelled too, the trip runs after all, it is cancelled again. During the quiet hours nothing is sent; the alert is in the list, and is sent when they end if the bus has not left.

`watch` of a rule: `on`; `silent`, the carrier usually says it but its feed is old at the moment; `notPublished`, this carrier never says which trips are cancelled (the STIB today); `noDirect`, no direct departure in the coming week.

Push data: `{type:"commute",alertId}`.

### Notifications in a browser

- `webPushKey` in `GET /v1/config`: public key to give to `pushManager.subscribe`, null when the server sends none.
- `POST /v1/me/devices` `{platform:"web",subscription:{endpoint,keys:{p256dh,auth}}}`, the JSON of the `PushSubscription`; `DELETE` with the same body. Only the push services of the browsers are accepted (Google, Mozilla, Apple, Microsoft), otherwise 400; 404 `feature_disabled` without a key. Same rules as a phone: at most 10 with the phones, leaves with its session. A session that nobody renews ends after 30 days, and its notifications too.
- What the service worker receives, encrypted: `{title,body,data}`, `data` as for a phone. Favourites are told the same way.

## Contributions

- `POST /v1/reports/crowding` `{vehicleHandle,level,lat,lon}`. The position is checked against the vehicle, then discarded. `lat`/`lon` may be omitted when the user refuses location: the report then weighs less. Works without an account if the app sends `X-Device-Id` (random UUID made by the app); such reports earn no points.
- `POST /v1/reports/body` `{vehicleHandle,body,lat,lon}` with `body` = `standard`, `articulated` or `midi`: same trust, proximity and limits as crowding, and the same allowance of reports. Votes last 4 hours; when riders disagree, or while no report has a checked position, the body is `unknown`. Buses only (400 otherwise). Earns no points. The upstream feeds carry no composition: the app draws `unknown` as a neutral bus and never guesses.
- **Who is believed.** The position of a bus is public, so a report proves nothing by itself: the app speaks of reports, not of facts. One vote per rider and trip; the last one counts. A vote weighs 1 x the trust of the account (0.3 to 1), 0.6 for an account younger than 7 days or without an account, and 0.4 times that without a checked position. Riders without an established account who share an address count together as one source, and weigh 1.8 at most in total for one level: one person behind one address cannot make a bus full, whatever the number of devices. Someone who controls three separate networks still can, until an established account contradicts them. Votes keep their weight for 3 minutes, then fade until 10 minutes.
- **"Full" (level 3)** is shown only with a weight of 1.5 or more from at least two independent sources and without strong contradiction. Until then the level is 2 and `fullToConfirm` is true: the app can say "reported full, to be confirmed" and ask the other riders. `reports` is the number of independent sources, not of people.
- Points and trust are settled the next morning. Accounts younger than 7 days earn nothing between themselves and cannot lower the trust of others; a rider loses 0.2 a day at most, never below 0.3.
- `POST /v1/photos` (multipart: `image`, `routeId`, optional `vehicleModel`, `licenseVersion`, `openDataConsent`) -> `{id,status:"pending"}`. Metadata (EXIF, GPS) is stripped. The licence version and acceptance date are stored. At most 16 megapixels and 64 MB once decoded (16-bit images are therefore refused, 415). At most 20 photos waiting for review per account, then 409 `too_many_pending`. 503 `unavailable` when too many photos arrive together or the disk is nearly full: try again later.
- `GET /v1/photos?routeId=&vehicleModel=` returns approved photos only, with the month taken and never the exact time. Photos are never linked to a live or past vehicle: the feed has no physical vehicle id, and such a link would identify drivers.
- `POST /v1/photos/{id}/flag` `{reason,explanation,contactName,contactEmail,goodFaith}` -> `{noticeId}`, without an account (DSA article 16). `GET /v1/notices/{noticeId}` returns its status and the reasoned decision. The reasons `me`, `person` and `plate` are handled first. One network can have 3 open notices per photo, then 429. Moderators see one notice of each network before the second of any.
- Photos ship behind the `PHOTOS_ENABLED` flag, off by default until a moderator is appointed.
- `GET /v1/moderation/photos`, `POST /v1/moderation/photos/{id}` `{decision:"approve"|"reject",reason,blur:[{x,y,width,height}]}` (moderator role; `blur` rectangles are fractions of the image, 0 to 1)
- `GET /v1/moderation/notices`, `POST /v1/moderation/notices/{noticeId}` `{decision:"remove"|"keep",reason,wholePhoto?}` (moderator role). `remove` closes every open notice about the photo; `keep` does so with `wholePhoto:true`.
- `GET /v1/me/photos` (own photos with status and reason), `DELETE /v1/photos/{id}` (author), images at `GET /v1/photos/{id}/1280.webp` and `/320.webp`
- `GET /v1/me/progress` -> `{points,level,badges}`. Discovered routes stay on the device; the server never receives them.

## Tickets

- `GET /v1/carriers/{id}/tickets` -> official products and the official purchase link of one carrier. The app hands the purchase over to the operator; no payment passes through this service. A product with a `validFrom` in the future is announced, not in force: the app shows it apart. The prices of the TEC until 31 January 2027 come from the press release of LETEC of 23 October 2025 (`presse.groupe.letec.be`), the next ones from `source`.

## Open data

- `GET /v1/open/stats` -> live network figures (vehicles, punctuality, cancelled trips).
- `GET /v1/open/datasets` -> downloadable aggregates (per route, stop and hour) with licence, attribution and period. A month is published once, from the second day of the next month: successive versions of a month in progress would reveal single passages. Raw position history is not published.
- `GET /v1/openapi.json`

## Access for developers and AI agents (v1.4)

Guide for users, with the units, limits and measures: `developers.md`.

- **API tokens** (`trj_` + 43 characters) read public data only, on the routes that `GET /v1/developers` lists. Every other route answers 403 `forbidden`. They are not session tokens: neither kind works in the place of the other. Unknown, expired, revoked or malformed: 401 with `WWW-Authenticate: Bearer`.
- `GET /v1/developers` (public) -> `{enabled,unitsPerMinute,unitsPerDay,tokensPerAccount,tokenDays:[int],endpoints:[{method,path,units}]}`. `enabled:false`: the server offers no tokens, and the routes below give 404 `feature_disabled`.
- `GET /v1/me/api-tokens` (session) -> `{items:[ApiToken],usage:{today,perDay,perMinute,resetsAt}}`, in units.
- `POST /v1/me/api-tokens` `{name,days,currentPassword}` -> 201 `ApiToken` + `token`, the only time that the secret is given. `name` 1 to 60 characters, `days` one of `tokenDays`. Wrong password: 403 `invalid_credentials`. Already `tokensPerAccount` active: 409 `conflict`.
- `DELETE /v1/me/api-tokens/{id}` -> 204, at once.
- `ApiToken` = `{id,name,prefix,createdAt,expiresAt,expired,lastUsedDate?}`. An expired token stays in the list for 30 days.
- A change of password and the deletion of the account remove every token. `GET /v1/me/export` holds `apiAccess:{tokens:[ApiToken],usage:{date,units}?}`, never a secret.
- Limits are per account, in units: 60 per minute and 5,000 per day by default, plus 600 per minute for all the accounts (503 `unavailable`). They come on top of the limits per address, which a token does not raise. Headers on every answer to a token: `X-RateLimit-Limit|Remaining|Reset`, `X-RateLimit-Day-Limit|Remaining|Reset`, `X-Data-License`, `X-Data-Attribution`.
- `POST /v1/mcp`: Model Context Protocol, "Streamable HTTP" without stream or session, API token required. Revisions 2026-07-28, 2025-11-25 and 2025-06-18. An `Origin` header must be one of `CORS_ORIGINS`, else 403. `GET` and `DELETE`: 405.

## Pages for search engines (`/pages/*`)

HTML, not JSON. Read by the web server of the site, which shows them on its own origin without `/pages`; apps do not use them. No account. Details: `docs/pages.md`.

| Address | Answer |
|---|---|
| `GET /pages/{language}/…` | an HTML page. `301` to its present address, `404` unknown, `410` gone |
| `GET /pages/preview/stop/{id}` | lines of `<head>` for the page of a shared stop; `404`, empty, when it is unknown |
| `GET /pages/robots.txt` | rules for the robots, from `SITE_URL` and `ROBOTS_*` |
| `GET /pages/sitemap.xml`, `GET /pages/sitemaps/{part}.xml` | list of the pages; `404` when the site may not be indexed |
| `GET /pages/llms.txt` | short guide for assistants; `404` likewise |
| `GET /robots.txt` | rules for the origin of the API itself: `/pages/` is closed |

`Cache-Control: public, max-age=3600` and an `ETag`; `304` with `If-None-Match`. `X-Robots-Tag: noindex` when a page may not be indexed. Links go to the app with its own addresses: `/`, `/stop/{stopId}`, `/line/{routeId}`, `/trip`, `/network/statistics`, `/network/data`.

In production the API is under `/api` on the origin of the app (`https://trajeo.be/api/v1/…`, WebSocket included): the front proxy removes `/api`. Paths in answers stay relative to the address of the API (`/v1/…`).

## Taking part in the project (v1.5)

Requests of people and institutions, sent from the page "Participer" of the site that presents the project. Off by default: without `CONTRIBUTIONS_ENABLED=true` and `PROJECT_URL`, `POST /v1/contributions` gives 404 `feature_disabled`. A person reads each request. The service answers nobody, sends no e-mail, invites nobody and asks nothing of GitHub.

- `POST /v1/contributions`, without account. Fields, the same in both forms of body:
  - `kind`: `person` or `institution`; `lang` (language of the form): `fr`, `nl` or `en`, `fr` otherwise; `message`: 1 to 2,000 characters; `leaveEmpty`: hidden from people, must stay empty.
  - `person`: `github` (letters, digits, single hyphens between them, 39 at most; an `@` before it is dropped), `wishes` (any of `code`, `translation`, `design`, `testing`, `data`, `documentation`, `other`), `languages` spoken (any of `fr`, `nl`, `de`, `en`, `other`), `email` optional.
  - `institution`: `organisation` (1 to 120), `sector` (`transport`, `municipality`, `university`, `press`, `association`, `other`), `contact` (1 to 80), `email`, `request` (`source`, `audit`, `data`, `partnership`, `other`).
  - `application/json`: `wishes` and `languages` are arrays. 201 `{received:true}`, or an error of the usual shape: 400 `invalid_field`, 403 `forbidden`, 413, 415, 429, 503.
  - `application/x-www-form-urlencoded`: `wishes` and `languages` repeat. Always 303 to a page of `PROJECT_URL`: thanks, or "not sent" with the subject of the refusal after `#` (`github`, `email`, `message`, `organisation`, `contact`, `choice`, `leaveEmpty`, `later`, `form`). The address holds nothing that was typed.
  - The header `Origin` is required for a form, and must be `PROJECT_URL`, `SITE_URL` or one of `CORS_ORIGINS`. Without it, JSON is accepted: only a browser sends it.
  - Control characters, and those that hide or reorder a text, are removed.
  - Limits: 3 at once then 3 an hour for each address, 4 for each block of neighbours (IPv4 /24, IPv6 /48), 30 at once then 30 an hour for all, 500 waiting at most (503). When they are full, the oldest one that repeats an earlier one (same name or same text) leaves first. A request that is already waiting is accepted once more without being kept twice.
- `GET /v1/moderation/contributions?state=&cursor=&limit=` (moderator role) -> `{items:[ContributionSummary],nextCursor,waiting}`, the newest first. `state`: `new`, `answered`, `accepted` or `refused`. `waiting` counts the new ones whatever the filter.
- `GET /v1/moderation/contributions/{id}` -> `Contribution`.
- `PATCH /v1/moderation/contributions/{id}` `{state?,note?}` -> `Contribution`. `note`: 2,000 characters at most, `""` erases it. The person concerned may ask to read it.
- `DELETE /v1/moderation/contributions/{id}` -> 204, at once and for good.
- `ContributionSummary` = `{id,kind,name,state,createdAt}`; `name` is the GitHub username or the organisation.
- `Contribution` = `ContributionSummary` + `{language,email?,message,decidedAt?,expiresAt,note}` + `{github,wishes,languages}` or `{organisation,sector,contact,request}`.
- **How long.** Deleted by itself at `expiresAt`: 12 months after the last change of state, 6 months after it was sent when nobody answered. The address of the network is not kept with it. The moderation log keeps the id, the decision and the moderator.
- Not in the open data, and closed to API tokens and to the MCP server.
- On the server: `bus-backend contributions list [state]`, `export [state]` (one JSON object a line), `delete <id>`.

## Operations

- `GET /healthz` (process up), `GET /readyz` (timetable loaded and at least one carrier fresh; with an allowance too small to read the feeds all day, only the timetable counts).

### Pace

`GET /v1/config` has `refresh:[{carrierId,positionsSeconds?}]`, one entry for each carrier with measured positions; the other feeds are in `feeds[].refreshSeconds` of `GET /v1/carriers/{id}`. It is the usual number of seconds between two readings now, a whole number. Null = not read at the moment: nobody looks and the allowance is small, it is used up, or the samples are recorded.

- The value changes while the service runs: faster when somebody looks, slower at night or when the allowance is short. It is brought up to date every 30 s at most, and at once when somebody starts to look at a carrier. The answer of `/v1/config` that an app read at its start may therefore show the slow pace, usually 60: read it again after a minute on the map, then every few minutes.
- It tells how often this service reads, not how old a position is: that is `positionTime`.
- A position leaves the map 300 s after its date, or one period and a minute, up to 600 s. The flag `stale` comes after 60 s, or two and a half periods, up to 180 s.

## Upstream feeds

- Host `https://api.belgianmobility.io/api/`, header `bmc-partner-key`, read from the `BMC_PARTNER_KEY` environment variable. The key is never committed, logged or sent to the app.
- The key is optional. Without it the header is not sent and the service keeps to 95 requests a day (the platform accepts 100), spent while somebody looks. Development and tests run on recorded samples.
- One poller per deployment, one shared budget for all the carriers, with the pace of `architecture.md` section 5; the timetables hourly, once a day without a key, with `If-None-Match`.
- `scheduleRelationship`: trip 3 = cancelled; stop 1 = skipped, 2 = no data. `startTime` of cancelled trips is unreliable and is ignored.
- Attribution shown in the app: one entry per carrier in `attributions` of `GET /v1/config`, for example `Source: LETEC – Open Data – <dataset date>` (CC BY 4.0).

## Exact response shapes

`?` marks a field that can be null. `level` is always the number used in the binary frame (0 unknown, 1 seats, 2 standing, 3 full). Colours have no `#`. `type` is the GTFS `route_type` (0 tram, 1 metro, 2 train, 3 bus).

```
Route      {index,id,shortName,longName,color,textColor,type,kind:"bus"|"tram"|"metro"|"train"}
Stop       {id,name,lat,lon,kind:"stop"|"station",parentId?,wheelchair:0|1|2,platform?}
Alert      {id,header,description,url?,cause,effect,active,periods:[{start?,end?}],routeIds,stopIds,tripIds}
            cause/effect are GTFS-realtime numbers; end null = no known end
Vehicle    {handle,routeId?,tripId,headsign?,lat,lon,bearing?,speedKmh?,delay?,crowding,atStop,stale,positionTime}
            in GET /v1/vehicles, crowding is the level number
User       {id,email,displayName,role:"user"|"moderator",kind:"user"|"merchant"|"administration"|"admin",createdAt,termsVersion,gamification,
            emailVerified:bool,language:"fr"|"nl"|"en"}      email is empty when its owner took it back
Notify     {alerts:bool,delayMinutes:int|null,days:[1..7],from:"HH:MM"|null,to:"HH:MM"|null}
            days: 1 = Monday; from/to in Europe/Brussels, may cross midnight
Place      {kind:"address"|"street"|"place"|"stop",label,municipality?,postalCode?,lat,lon,stopId?}
            stopId only for a stop; municipality and postalCode only for the others
Coverage   {from,to,observedShare}
ZoneHistory {demo,zone:ZoneArea,coverage:Coverage,passages?,medianDelay?,vehiclesPerHour:[HourCount],routes:[RouteDelay],days:[DayCount]}
            routes: the most passages first
ZoneArea   {center:{lat,lon},radiusMeters,from,to}     what was really counted, after rounding
HourCount  {hour:0..23,count?,medianDelay?}            count null = fewer than 5, zero included
DayCount   {date,passages?,medianDelay?,observedShare} idem
RouteDelay {routeId,passages,medianDelay?,p90Delay?,onTimeShare?}
Zone       {id,name,center:{lat,lon},radiusMeters}     stored to 5 decimals and to the metre
Commute    {id,name,fromStopId,toStopId,routeIds:[id],days:[1..7],between:["HH:MM","HH:MM"]}
            routeIds empty = every line, at most 200, otherwise 400; those that do not serve both
            stops in this order are kept but count for nothing; a station stands for all its platforms
CommuteRule {commuteId,minutesBefore,departure:"HH:MM",quiet:["HH:MM","HH:MM"]?,showPlaces,language,watch:"on"|"silent"|"notPublished"|"noDirect",
            next?:{departure,arrival,kind,carrierId,routeId,line,headsign}}     next: the coming departure that is watched
CommuteAlert {id,commuteId,state:"cancelled"|"restored",reason:"trip"|"boarding"|"alighting",departure,arrival,kind,carrierId,routeId,line,
            headsign,from,to,fresh,nextState:"found"|"none"|"pending",next?:Way,createdAt,updatedAt}     from and to: names of the stops
Way        {departure,arrival,transfers,walkMeters,unconfirmed:[carrierId],rides:[{kind,carrierId,routeId,tripId,line,headsign,departure,arrival,
            from:{stopId,name,platform?},to:{stopId,name,platform?}}]}
Photo      {id,routeId,vehicleModel?,month:"YYYY-MM",credit,url,thumbUrl}
```

| Endpoint | Response |
|---|---|
| `GET /v1/config` | `{serverTime,feedMode:"live"\|"replay",photosEnabled,trafficEnabled,mailEnabled,history:{retentionDays,stepSeconds,delayMinutes},termsVersion,photoLicenseVersion,minimumAge,mapStyleUrl?,webPushKey?,attribution:{text,url,license,datasetDate},attributions:[{id,text,url,license,datasetDate?}],timetable:{version,from,to}}` |
| `GET /v1/vehicles` | `{feedTime,items:[Vehicle]}` |
| `GET /v1/vehicles/{handle}` | the fields of the section above, plus `directionId`, `startDate`, `positionTime`, `stale`, `atStop`, `shape?`; `nextStops[].{lat,lon}` |
| `GET /v1/routes/{id}` | `{feedTime,route:Route,directions:[{directionId,headsign,shape?,stops:[Stop + sequence]}],alerts:[Alert],liveVehicles}`. One entry per direction: the variant with the most trips. |
| `GET /v1/stops` | `{items:[Stop],truncated}`; `kinds=stop,station` filters, both by default |
| `GET /v1/stops/{id}` | `{feedTime,stop:Stop,platforms:[Stop],routes:[Route],alerts:[Alert]}` |
| `GET /v1/search` | `{routes:[Route],stops:[Stop]}`; stops are stations |
| `GET /v1/alerts` | `{feedTime,items:[Alert],nextCursor}` |
| `GET /v1/alerts/{id}` | `Alert` |
| `POST /v1/plan` leg `from`/`to` | `{name?,stopId?,lat,lon}`; `stops`: `[{stopId,name,lat,lon,scheduled,expected?}]`, empty for a walk; `shape?` encoded polyline, null when the carrier publishes none; `delay?`; `scheduledDeparture`/`scheduledArrival` for a ride. `maxWalkMeters` defaults to 1000, at most 3000; `time` defaults to now |
| `POST /v1/auth/register` (201), `login`, `refresh` | `{accessToken,refreshToken,expiresIn,user:User}`; `refresh` and `logout` take `{refreshToken}` |
| `PATCH /v1/me` | `{displayName,gamification,language,email,currentPassword,newPassword}`, all optional -> `User`, plus `session` after a password change |
| `DELETE /v1/me` | body `{currentPassword}` -> 204 |
| `GET /v1/me/favorites` | `{items:[{kind,id,notify:Notify,createdAt}]}`; `PUT` returns one item |
| `POST /v1/reports/crowding` | `{vehicleHandle,crowding:{level,reports,updatedAt?,mixed,fullToConfirm},positionChecked}`; `mixed` = riders disagree |
| `POST /v1/reports/body` | `{vehicleHandle,body:{value:"unknown"\|"standard"\|"articulated"\|"midi",reports},positionChecked}` |
| `GET /v1/photos`, `GET /v1/me/photos` | `{items:[Photo],nextCursor}`; own photos add `status:"pending"\|"approved"\|"rejected"\|"removed"` and `reason?` |
| `GET /v1/moderation/photos` | `{items:[Photo + createdAt],nextCursor}`; `url` and `thumbUrl` point to `/v1/moderation/photos/{id}/...` and need the moderator token |
| `GET /v1/moderation/notices` | `{items:[{noticeId,photoId,reason,explanation,contactName?,contactEmail?,receivedAt,urgent,openForPhoto}],nextCursor}`, urgent ones first, then the oldest. At most 3 per photo; `openForPhoto` is the real number |
| `GET /v1/notices/{id}` | `{noticeId,photoId,status:"open"\|"decided",receivedAt,decision?,reason?,decidedAt?}` |
| `GET /v1/me/progress` | `{points,level,nextLevelAt?,badges:[key]}`; `level` is `passenger`, `regular`, `landmark`, `connector` or `lookout` |
| `GET /v1/carriers/{id}/tickets` | `{officialOnly:true,notice,purchase:{website,ios?,android?},products:[{name,network,priceCents,validFrom,validTo?}],source,sourceDate}` |
| `GET /v1/open/stats` | `{feedTime,vehicles,measured,onTime,late,early,onTimeDefinitionSeconds,cancelledTrips,activeRoutes}` |
| `GET /v1/open/datasets` | `{items:[{id,kind,title,period,format,bytes,updatedAt,url,license,attribution,method}]}`; `title` and `method` are French texts, `kind` is a stable key (`punctuality`) for an app that has its own. `bytes` is the size of the compressed file, the one that travels |

Refresh tokens rotate: each one works once. Using one twice revokes the whole session, so the app must run one refresh at a time.

`conflict` (409) also answers a favourite past the 100th, a phone past the 10th, and a decision of a moderator that was already taken.

Error codes: `bad_request`, `unauthorized`, `invalid_credentials`, `forbidden`, `not_found`, `conflict`, `too_many_pending`, `email_taken`, `underage`, `weak_password`, `terms_required`, `too_far`, `no_vehicle`, `feature_disabled`, `suspended`, `last_admin`, `other_admin`, `account_too_new`, `email_unverified`, `already_verified`, `address_unproven`, `link_expired`, `request_changed`, `boards_left`, `request_waiting`, `invalid_field`, `unknown_line`, `unknown_stop`, `unknown_code`, `code_ended`, `link_ended`, `payload_too_large`, `unsupported_media`, `rate_limited` (with `Retry-After`), `unavailable`, `internal`.
