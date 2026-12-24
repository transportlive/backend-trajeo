# Reusing Trajeo's data: API tokens and the MCP server

Anyone with an account can read the public data of Trajeo from a program, or connect an AI agent to it. The app has the same guide in French, under « API et agents IA ». The public address is `https://trajeo.be/api/v1`, on the origin of the app; questions: contact@trajeo.be.

## 1. Tokens

Create one in the app: « Gérer mon compte », « API et agents IA », « Gérer mes jetons ». It is shown once.

- It starts with `trj_`, followed by 256 random bits. The server only keeps its SHA-256 hash and its first ten characters.
- It lasts 30, 90 or 365 days. At most 5 are active per account. Creating one needs the current password.
- It reads public data and nothing else. It never opens the account, reports, photos, moderation, the film of the past or the live socket: those answer 403. The session tokens of the app do not open the MCP server either.
- Revoking works at once. A change of password and the deletion of the account remove all the tokens: whoever knew the old password may have made one.
- Send it only as `Authorization: Bearer <token>`, never in an address. It is meant for programs and servers: in the code of a web page, every visitor could read it.

## 2. API

```sh
curl -H "Authorization: Bearer $TRAJEO_TOKEN" 'https://trajeo.be/api/v1/search?q=Namur%20gare'
```

```js
const response = await fetch('https://trajeo.be/api/v1/search?q=Namur%20gare', {
  headers: { Authorization: `Bearer ${process.env.TRAJEO_TOKEN}` },
});
```

```python
import json, os, urllib.request

request = urllib.request.Request(
    "https://trajeo.be/api/v1/search?q=Namur%20gare",
    headers={"Authorization": "Bearer " + os.environ["TRAJEO_TOKEN"]},
)
print(json.load(urllib.request.urlopen(request)))
```

`GET /v1/openapi.json` describes every operation; those open to tokens carry `x-units`. `GET /v1/developers` gives the same list with the limits in force. The shapes of the answers are in `api-contract.md`.

For large quantities, take the monthly files of `GET /v1/open/datasets` instead of repeating requests. There is no raw history of positions, on purpose: it would allow following a driver.

## 3. Limits

They count **units**, per account, all its tokens together.

| | Default | Setting |
|---|---|---|
| Per minute | 60 at once, then 1 per second | `API_UNITS_PER_MINUTE` |
| Per day, from midnight in Brussels | 5,000 | `API_UNITS_PER_DAY` (0 closes the whole access) |
| All accounts together | 600 per minute | `API_GLOBAL_UNITS_PER_MINUTE` |

| Units | Requests |
|---|---|
| 1 | most of them: departures, one stop, one line, one vehicle, one detour, alerts, carriers |
| 2 | `stops`, `search`, `geocode`, `detours` |
| 3 | `traffic`, `statistics/network`, `statistics/lines`, `statistics/lines/{id}` |
| 5 | `vehicles`, `routes`, a file of `open/datasets` |
| 10 | `plan`, `history/zone` |

Why these figures, measured on 2,599 vehicles of four carriers with 2 processors and 512 MB:

| Request | Processor | Answer |
|---|---|---|
| departures, one stop, one vehicle | 0.1 to 0.3 ms | small |
| search | 3.8 ms | small |
| all vehicles | 7.3 ms | 801 kB before compression |
| geocode | 12 ms | small |
| plan, across the country | 138 ms, 303 ms of waiting at the 95th percentile | small |

A journey is by far the costliest. One account can ask for six a minute, which is 0.8 s of processor per minute, and all the tokens together for sixty, about 7 % of the two processors. Requests of 10 units go one at a time for all the tokens: the planner has two places, and the other one stays for the riders of the app.

**Does a token raise the limits per address?** No. They protect the server from any one address and apply with or without a token; see "Limits" in `api-contract.md`. A token gives access to the MCP server and an allowance of your own that you can watch. It does not make requests faster.

Every answer to a token says what is left:

| Header | Meaning |
|---|---|
| `X-RateLimit-Limit`, `-Remaining`, `-Reset` | units per minute, units left, seconds until it is full again |
| `X-RateLimit-Day-Limit`, `-Day-Remaining`, `-Day-Reset` | the same for the day |
| `X-Data-License`, `X-Data-Attribution` | terms of the data and the credit to show |

| Status | Meaning | What to do |
|---|---|---|
| 401 | token unknown, expired or revoked | make a new one |
| 403 | tokens do not open this route | see the list |
| 429 | your allowance, or the limit of your address | wait for `Retry-After` seconds |
| 503 | ceiling of all the tokens, or no place for a heavy request | wait for `Retry-After` seconds |

The count of the day is kept in memory and reserved in the database by blocks of 100, so it survives a restart without a write per request. After a crash, at most 100 units are counted that were not used.

## 4. MCP server

`POST https://trajeo.be/api/v1/mcp`, transport "Streamable HTTP", read-only, stateless, with the same token. It speaks the revision 2026-07-28 of the protocol, and 2025-11-25 and 2025-06-18 for the clients that begin with a handshake. It has no stream and no session: `GET` and `DELETE` answer 405. Batches are refused.

### Clients

Claude Code, in `.mcp.json` (or `claude mcp add --transport http trajeo <address> --header "Authorization: Bearer <token>"`):

```json
{ "mcpServers": { "trajeo": { "type": "http", "url": "https://trajeo.be/api/v1/mcp",
  "headers": { "Authorization": "Bearer ${TRAJEO_TOKEN}" } } } }
```

VS Code, in `.vscode/mcp.json`; it asks for the token and keeps it:

```json
{ "inputs": [{ "type": "promptString", "id": "trajeo-token", "description": "Trajeo token", "password": true }],
  "servers": { "trajeo": { "type": "http", "url": "https://trajeo.be/api/v1/mcp",
    "headers": { "Authorization": "Bearer ${input:trajeo-token}" } } } }
```

Codex, in `~/.codex/config.toml`:

```toml
[mcp_servers.trajeo]
url = "https://trajeo.be/api/v1/mcp"
bearer_token_env_var = "TRAJEO_TOKEN"
```

Gemini CLI (writes the token in its settings):

```sh
gemini mcp add --transport http --header "Authorization: Bearer $TRAJEO_TOKEN" trajeo https://trajeo.be/api/v1/mcp
```

State on 2026-12-24:

| Client | State |
|---|---|
| Claude Code 2.1.347 | connected to this server |
| Official TypeScript SDK, 1.32.3 and 2.6.0 | whole sessions run against this server, both ways of starting |
| VS Code, Codex, Gemini CLI | from their documentation, not run |
| Custom connectors of claude.ai | from their documentation (a request header), not run; they connect from Anthropic's addresses, whose limits per address they share |
| ChatGPT | not possible: its documentation only offers OAuth or no authentication |

Any other client works if it lets you add a request header. OAuth is not offered.

### Tools

| Tool | Units | Gives |
|---|---|---|
| `find_stop` | 2 | stops and stations by name |
| `find_place` | 2 | addresses, streets and towns |
| `next_departures` | 1 | next departures from a stop, with who gives the time |
| `plan_trip` | 10 | at most three journeys, by all carriers |
| `live_vehicles` | 2 | vehicles on a line or around a point; no speed, no trip, no stable id |
| `line_info` | 2 | a line, its directions and stops |
| `alerts` | 1 | disruptions |
| `network_status` | 1 | the network now |
| `punctuality_statistics` | 3 | a day, week, month or year, and the ranking of the lines |

The other messages (`tools/list`, `ping`...) cost 1 unit. Two resources: `trajeo://carriers` and `trajeo://licence`.

- An answer is at most 32 KB of JSON. Times are local, with their offset. `estimated` and `source` say what is computed, `demo` that the server plays a recording.
- Mistakes come back as the result of the tool, with what to do about them, so that a model can correct itself.
- Names and alerts are written by the operators. They are length-limited, cleaned of invisible characters and only ever returned as JSON values. An agent must treat them as data, not as instructions.

## 5. Licence and fair use

- The data comes from the carriers under the licences given by `GET /v1/carriers` (CC BY 4.0 on 2026-12-24). Show the credit of each carrier you use, with its date, and say that Trajeo modified the data: delays, estimated positions, journeys and statistics are computed. Do not use the logos of the carriers.
- Do not ask for the vehicles more than once every 10 seconds: the feeds are not faster.
- Do not use the data to follow or assess a driver.
- Do not share a token. If someone saw it, revoke it.
