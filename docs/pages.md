# Pages for search engines and assistants

The app is drawn by JavaScript: a robot that does not run it saw one empty page, the same for every address. The module `pages` writes small HTML pages from the timetable. What the owner has to do is in `docs/visibility.md` of the app.

## Links to the app

A page in Dutch or English opens the app with `?lang=nl` or `?lang=en`. The app keeps it for this visit only: the page of a stop is in the language of its operator, which is not always that of its reader. What the reader chose in the app wins.

The first page of the site, `/`, is the app: the web image serves it in the language of the browser. It is the `x-default` of `/fr/`, `/nl/` and `/en/`; the other pages keep English there.

## 1. Why here, and not in the app

| Way | Why not, or why |
|---|---|
| Static rendering by Expo | The content (6,000 stops and lines) is only known here and changes with each timetable. Each page would still load 770 kB of JavaScript. |
| Rendering the app for robots only | Two versions of a page; a browser on the server costs more than the whole service. |
| **HTML from the timetable in memory** | No new package, nothing stored but the days of change, 1 ms per page, 11 kB, no script at all. |

## 2. Path of a request

`https://trajeo.be/fr/ville/namur` → front proxy → web container → `GET /pages/fr/ville/namur` here, on the private network. The web container keeps each page for an hour in 16 MB of memory, and serves the old one while this service does not answer. It is one client for this service: its limit of 300 requests a minute (120 at once) is the most that all the robots together can cost. One page is made at a time (`PageBook::slot`), away from the threads of the riders.

`/api/v1/` of the same origin comes here too, but not `/pages/`.

Measured with the four real timetables: 16 MB more once the first page was asked, 35 MB more after every page was read once. The list is made in 0.2 s, then after each change of timetable. All 6,787 pages were read in 4 s; with 300 sockets open and 16 robots without a limit, half of the journeys took 77 ms instead of 50.

## 3. Which pages

| Page | Address | Languages |
|---|---|---|
| Fixed: home, planner, real time, statistics, open data, API, help | `/fr/temps-reel`, `/nl/realtime`, `/en/real-time` | fr, nl, en |
| Carrier | `/fr/transporteur/stib-mivb` | fr, nl, en |
| Town (30, in `towns.rs`) | `/fr/ville/namur` | fr, nl, en |
| Lists of the lines and stops of a carrier | `/fr/transporteur/tec/lignes`, `…/arrets-a` | that of the carrier |
| Line | `/fr/ligne/tec-1-…-x54ns01v` | that of the carrier |
| Stop or station | `/nl/halte/gent-…-d57hb9qg` | that of the carrier |

Stops and lines exist once, in the first language of the carrier. The same names and hours in three languages would be the same page three times. Both sides of a road are one page: the timetable already groups them.

**Indexed or not.** Every stop and line has a page; only those worth reading may be indexed (`build.rs`):

- a stop: a train or metro station, or 3 lines, or 120 departures on a working day. Of two with the same name and lines, one;
- a line: 10 trips on a working day, and a number (`IC` or `P` is a kind of train, not a line);
- once chosen it stays for as long as it is served: school holidays must not take it away and bring it back.

With the timetables of 2026-12-24: 5,656 stops of 35,222, 908 lines of 2,747, 223 other pages: 6,787. The others ask `noindex` and are linked from nowhere.

**Addresses.** The end is a key made from the id of the carrier; the rest is for people. A changed name, a wrong language or a missing slash gives 301. A line whose id changed is found by its readable part. A page that existed in the past year gives 410, an unknown one 404.

**`lastmod`** is the day on which what the page says changed, kept in `recorded/pages.bin` (24 bytes a page). It is never the day of the request.

## 4. When nothing may be indexed

`SITE_URL` missing, `APP_ENV` not `production`, `FEED_MODE` not `live`, or `ROBOTS_SEARCH=refuse`: every page has `X-Robots-Tag: noindex` and the same `<meta>`, no canonical address, no sitemap, and `robots.txt` closes the site. A robot that obeys `robots.txt` does not see the `noindex`: to take out a site that is **already** indexed, first allow the robots and keep the `noindex` until the pages are gone.

## 5. Robots

`robots.txt` has three groups, each with its setting. Names read on 2026-12-24 in the documents of their owners.

| Group | Default | Names |
|---|---|---|
| Search engines and everyone else | allow | `*` (Googlebot, Bingbot, Applebot, DuckDuckBot…) |
| Assistants that answer and link | allow | OAI-SearchBot, ChatGPT-User, Claude-SearchBot, Claude-User, PerplexityBot, Perplexity-User, MistralAI-Index, MistralAI-User, Amzn-SearchBot, Amzn-User, meta-webindexer, meta-externalfetcher, DuckAssistBot |
| Training of models | refuse | GPTBot, ClaudeBot, Google-Extended, Applebot-Extended, meta-externalagent, Amazonbot, MistralAI-Training, CCBot |

Why refuse training by default: it can be opened later, while what was learnt is not given back, and the owners of these robots present training and search as separate controls. The price: models that answer without searching will know the site less. The choice belongs to the owner.

- `robots.txt` is a request. OpenAI, Perplexity and Meta say that the robots sent by a user (`ChatGPT-User`, `Perplexity-User`, `meta-externalfetcher`) may not follow it.
- Google has no separate robot for its AI answers: they follow the rules of its search.
- Microsoft is changing how a site refuses AI answers and training in Bing; until then the group "training" does not concern it.
- Bytespider is left out: no document of its owner was found.

Sources: [OpenAI](https://developers.openai.com/api/docs/bots), [Anthropic](https://support.claude.com/en/articles/8896518), [Perplexity](https://docs.perplexity.ai/guides/bots), [Google](https://developers.google.com/crawling/docs/crawlers-fetchers/google-common-crawlers), [Apple](https://support.apple.com/en-us/119829), [Mistral](https://docs.mistral.ai/robots), [Amazon](https://developer.amazon.com/amazonbot), [DuckDuckGo](https://duckduckgo.com/duckduckgo-help-pages/results/duckassistbot).

`llms.txt` exists because it costs nothing: a proposal, not a standard. Google Search says that it ignores it, and no owner of an assistant was found that promises to read it.

## 6. Structured data

| Type | Where | Visible result at Google |
|---|---|---|
| `BreadcrumbList` | every page but the first of each language | yes, on computers |
| `Dataset` | open data, once a file exists | in Dataset Search |
| `Organization`, `WebSite` | `/` of the app | name and logo of the site, at best |
| `WebApplication` | first page of each language | none: Google asks for ratings, and we have none |
| `TrainStation`, `SubwayStation`, `BusStop` | stops | none; describes the place |
| `FAQPage` | not used | Google stopped it in May 2026 |

## 7. Safety and honesty

- Names in the feeds are not trusted: `escape.rs` for HTML, attributes, XML, JSON-LD and addresses; `tests/pages.rs` feeds it a hostile station.
- No script, no cookie, no outside address. The policy only allows the style of the page, by its hash.
- The pages hold planned hours, never a position, a vehicle or a trip.
- Carriers are named to describe, without logo. Each of their pages says that the app is independent and links to the official site. What a page says of positions and delays follows the *capabilities*.
- The name of the app is `APP_NAME` in `model.rs`.

## 8. Changing the texts

`content/<language>/*.html`: title, short name, description and day of update, a line `---`, then HTML with `{{names}}` filled by `content.rs`. Change `updated` when the text says something new, and only then.

## 9. Preview of a shared stop

« Partager cet arrêt » gives the address of the app, `/stop/{id}`: it opens the next departures. Messaging apps do not run JavaScript, so this page needs its own title.

`GET /pages/preview/stop/{id}` gives a few lines of `<head>`: title, description, `og:*`. The web server puts them in the page of the app (`deploy/image/preview.conf` there). Kept for an hour; an unknown stop, a late answer or no answer leaves the words of the app.

| Other way | Why not |
|---|---|
| Share the page `/fr/arret/…` | Planned hours, no live departure: one more touch before what the reader came for. |
| Another page for the robots of messaging apps, chosen by their name | Two versions of one address, a list of names to maintain, and search engines call it cloaking. |
| A short address that redirects | One more thing to store or to explain, and robots stop at different steps. |

The page keeps `noindex`: the one for search engines stays `/fr/arret/…`. The title is in the first language of the carrier, like that page; in Brussels, a stop of the STIB or a station has both its names, `Bourse / Beurs`, when the carrier gives them and they stay short. It holds no hour: messaging apps keep a preview for days.
