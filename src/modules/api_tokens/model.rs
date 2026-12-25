//! Tokens, and what they open. They only read public data: whatever is not in
//! `OPEN` refuses them.

use crate::core::time::Day;

/// Makes a token easy to recognise, for people and for the tools that look for
/// leaked secrets.
pub const PREFIX: &str = "trj_";
/// The prefix, then 32 random bytes in URL-safe base64.
pub const LENGTH: usize = PREFIX.len() + 43;
/// Characters that the owner still sees afterwards.
pub const SHOWN: usize = PREFIX.len() + 6;

pub const MAX_TOKENS: i64 = 5;
pub const DURATIONS: [u32; 3] = [30, 90, 365];
/// An expired token stays in the list for a while, to say why it fails.
pub const KEEP_EXPIRED: i64 = 30 * 86_400;

/// One of these at a time: the planner has two places, the other is for the app.
pub const HEAVY: u32 = 10;

#[derive(Clone, Debug)]
pub struct ApiToken {
    pub id: String,
    pub name: String,
    pub prefix: String,
    pub created_at: i64,
    pub expires_at: i64,
    pub last_used: Option<Day>,
}

/// Whose token came with the request. Its presence says that the request may
/// only read public data.
#[derive(Clone, Debug)]
pub struct DataAccess {
    pub token_id: String,
    pub user_id: String,
    pub last_used: Option<Day>,
}

/// Where AI agents connect.
pub const MCP: &str = "/v1/mcp";

/// Method, route and units. One unit is about ten milliseconds of processor at
/// most, or 100 kB of answer; the measures are in `docs/developers.md`.
pub const OPEN: &[(&str, &str, u32)] = &[
    ("GET", "/v1/config", 1),
    ("GET", "/v1/carriers", 1),
    ("GET", "/v1/carriers/{id}", 1),
    ("GET", "/v1/carriers/{id}/tickets", 1),
    ("GET", "/v1/vehicles", 5),
    ("GET", "/v1/vehicles/{handle}", 1),
    ("GET", "/v1/names", 1),
    ("GET", "/v1/routes", 5),
    ("GET", "/v1/routes/{id}", 1),
    ("GET", "/v1/shapes", 2),
    ("GET", "/v1/stops", 2),
    ("GET", "/v1/stops/{id}", 1),
    ("GET", "/v1/stops/{id}/departures", 1),
    ("GET", "/v1/search", 2),
    ("POST", "/v1/geocode", 2),
    ("POST", "/v1/geocode/reverse", 1),
    ("GET", "/v1/alerts", 1),
    ("GET", "/v1/alerts/{id}", 1),
    ("GET", "/v1/disruptions", 1),
    ("GET", "/v1/detours", 2),
    ("GET", "/v1/detours/{id}", 1),
    ("GET", "/v1/traffic", 3),
    ("GET", "/v1/history/range", 1),
    ("POST", "/v1/history/zone", 10),
    ("POST", "/v1/plan", 10),
    ("GET", "/v1/statistics/range", 1),
    ("GET", "/v1/statistics/network", 3),
    ("GET", "/v1/statistics/lines", 3),
    ("GET", "/v1/statistics/lines/{id}", 3),
    ("GET", "/v1/open/stats", 1),
    ("GET", "/v1/open/datasets", 1),
    ("GET", "/v1/open/datasets/{file}", 5),
    ("GET", "/v1/developers", 1),
    ("GET", "/v1/openapi.json", 1),
    // A call of a tool adds its own units.
    ("POST", MCP, 1),
];

/// Units of a request, or `None` when tokens do not open this route.
pub fn units(method: &str, route: &str) -> Option<u32> {
    // The server answers HEAD wherever it answers GET, with the same work.
    let method = if method == "HEAD" { "GET" } else { method };
    OPEN.iter().find(|(m, r, _)| (*m, *r) == (method, route)).map(|(.., units)| *units)
}

/// What an account used on a day.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Usage {
    pub day: Day,
    pub used: u32,
}
