//! OpenAPI description, generated from one table. A test in `tests/network.rs`
//! checks that every operation listed here is really served.

use std::sync::LazyLock;

use axum::http::header::CONTENT_TYPE;
use axum::response::IntoResponse;
use serde_json::{Value, json};

use crate::modules::api_tokens::model::units;

#[derive(Clone, Copy, PartialEq)]
enum Access {
    Public,
    User,
    Moderator,
    Admin,
    /// The kinds of account that have boards.
    Owner,
    /// The secret of a display link.
    Link,
    /// An API token, and nothing else.
    Token,
}
use Access::{Admin, Link, Moderator, Owner, Public, Token, User};

struct Operation {
    method: &'static str,
    path: &'static str,
    access: Access,
    summary: &'static str,
    /// Query parameters; a leading `!` marks a required one.
    query: &'static str,
    /// Fields of the JSON body, same convention.
    body: &'static str,
}

const fn op(
    method: &'static str,
    path: &'static str,
    access: Access,
    summary: &'static str,
    query: &'static str,
    body: &'static str,
) -> Operation {
    Operation { method, path, access, summary, query, body }
}

const OPERATIONS: &[Operation] = &[
    op("get", "/v1/config", Public, "Server settings the app needs at start", "", ""),
    op("get", "/v1/carriers", Public, "Carriers in service", "", ""),
    op("get", "/v1/carriers/{id}", Public, "Timetable and feeds of a carrier", "", ""),
    op("get", "/v1/carriers/{id}/tickets", Public, "Official ways to buy a ticket", "", ""),
    op("get", "/v1/vehicles", Public, "Vehicles on the road", "bbox routes carriers kinds", ""),
    op("get", "/v1/vehicles/{handle}", Public, "One vehicle, its shape and next stops", "", ""),
    op(
        "get",
        "/v1/detours",
        Public,
        "Detours observed or announced",
        "bbox routes stops trips carriers kinds source lang",
        "",
    ),
    op("get", "/v1/detours/{id}", Public, "One detour", "lang", ""),
    op("get", "/v1/live", Public, "WebSocket with binary live frames", "", ""),
    op("get", "/v1/routes", Public, "All routes, in index order", "carriers kinds", ""),
    op("get", "/v1/routes/{id}", Public, "One route: shapes, stops, alerts", "lang", ""),
    op("get", "/v1/stops", Public, "Stops in an area", "!bbox carriers kinds", ""),
    op("get", "/v1/stops/{id}", Public, "One stop or station", "lang", ""),
    op("get", "/v1/stops/{id}/departures", Public, "Next departures", "limit", ""),
    op("get", "/v1/search", Public, "Search routes and stops", "!q carriers kinds", ""),
    op("post", "/v1/geocode", Public, "Search addresses and stops", "", "!query near limit"),
    op("post", "/v1/geocode/reverse", Public, "Address at a point", "", "!lat !lon"),
    op(
        "get",
        "/v1/alerts",
        Public,
        "Service alerts",
        "routeId stopId state carriers kinds lang cursor limit",
        "",
    ),
    op("get", "/v1/alerts/{id}", Public, "One service alert", "lang", ""),
    op(
        "get",
        "/v1/disruptions",
        Public,
        "Alerts in force and cancelled trips of some routes",
        "!routes",
        "",
    ),
    op("get", "/v1/history/range", Public, "Period that can be replayed", "", ""),
    op(
        "get",
        "/v1/history",
        Public,
        "Recorded positions, binary",
        "!from !to step bbox routes carriers kinds",
        "",
    ),
    op(
        "post",
        "/v1/history/zone",
        Public,
        "Statistics of the passages through a circle, rounded to 250 m and whole hours",
        "",
        "!center !radiusMeters !from !to routes",
    ),
    op(
        "post",
        "/v1/history/zone/frames",
        Public,
        "Recorded positions inside a circle, binary; 404 unless `film` is `all`",
        "",
        "!center !radiusMeters !from !to routes",
    ),
    op(
        "post",
        "/v1/plan",
        Public,
        "Itineraries that may combine carriers",
        "",
        "!from !to time arriveBy maxWalkMeters carriers kinds",
    ),
    op(
        "post",
        "/v1/auth/register",
        Public,
        "Create an account",
        "",
        "!email !password !displayName !birthDate !termsVersion kind language",
    ),
    op("post", "/v1/auth/login", Public, "Sign in", "", "!email !password"),
    op("post", "/v1/auth/refresh", Public, "Rotate the refresh token", "", "!refreshToken"),
    op("post", "/v1/auth/logout", Public, "End the session", "", "!refreshToken"),
    op("post", "/v1/auth/password/forgotten", Public, "Ask for a link by e-mail", "", "!email"),
    op("post", "/v1/auth/password/link", Public, "What a link gives", "", "!token"),
    op("post", "/v1/auth/password/reset", Public, "New password", "", "!token !newPassword"),
    op("post", "/v1/auth/password/take-back", Public, "Free an own address", "", "!token"),
    op("post", "/v1/me/email/send", User, "Send the link of the address again", "", ""),
    op("post", "/v1/me/email/verify", User, "Confirm the address", "", "!token"),
    op("get", "/v1/me", User, "Own account", "", ""),
    op(
        "patch",
        "/v1/me",
        User,
        "Change the account",
        "",
        "displayName gamification language email currentPassword newPassword",
    ),
    op("delete", "/v1/me", User, "Delete the account and its data", "", "!currentPassword"),
    op("get", "/v1/me/export", User, "All personal data", "", ""),
    op("get", "/v1/me/favorites", User, "Favourites", "", ""),
    op("get", "/v1/me/favorites/{kind}/{id}", User, "One favourite", "", ""),
    op("put", "/v1/me/favorites/{kind}/{id}", User, "Add or change a favourite", "", "notify"),
    op("delete", "/v1/me/favorites/{kind}/{id}", User, "Remove a favourite", "", ""),
    op("post", "/v1/me/devices", User, "Register a push token", "", "!pushToken !platform"),
    op("delete", "/v1/me/devices", User, "Forget a push token", "", "!pushToken"),
    op("get", "/v1/me/progress", User, "Points, level and badges", "", ""),
    op("get", "/v1/me/photos", User, "Own photos with their status", "cursor limit", ""),
    op("get", "/v1/me/zones", User, "Saved zones", "", ""),
    op("post", "/v1/me/zones", User, "Save a zone", "", "!name !center !radiusMeters"),
    op("patch", "/v1/me/zones/{id}", User, "Change a zone", "", "name center radiusMeters"),
    op("delete", "/v1/me/zones/{id}", User, "Delete a zone", "", ""),
    op("get", "/v1/me/commutes", User, "Saved commutes", "", ""),
    op(
        "post",
        "/v1/me/commutes",
        User,
        "Save a commute",
        "",
        "!name !fromStopId !toStopId routeIds !days !between",
    ),
    op(
        "patch",
        "/v1/me/commutes/{id}",
        User,
        "Change a commute",
        "",
        "name fromStopId toStopId routeIds days between",
    ),
    op("delete", "/v1/me/commutes/{id}", User, "Delete a commute", "", ""),
    op("get", "/v1/me/dashboard", User, "Widgets of the dashboard", "", ""),
    op("put", "/v1/me/dashboard", User, "Arrange the dashboard", "", "!widgets"),
    op("get", "/v1/me/dashboard/data", User, "Figures of the dashboard", "!period", ""),
    op(
        "post",
        "/v1/reports/crowding",
        Public,
        "Say how full a bus is",
        "",
        "!vehicleHandle !level lat lon",
    ),
    op(
        "post",
        "/v1/reports/body",
        Public,
        "Say which body a bus has",
        "",
        "!vehicleHandle !body lat lon",
    ),
    op("get", "/v1/photos", Public, "Published photos", "routeId vehicleModel cursor limit", ""),
    op("post", "/v1/photos", User, "Send a photo (multipart/form-data)", "", ""),
    op("delete", "/v1/photos/{id}", User, "Delete one's own photo", "", ""),
    op("get", "/v1/photos/{id}/{file}", Public, "Image: 1280.webp or 320.webp", "", ""),
    op(
        "post",
        "/v1/photos/{id}/flag",
        Public,
        "Report a photo",
        "",
        "!reason !explanation contactName contactEmail !goodFaith",
    ),
    op("get", "/v1/notices/{id}", Public, "Follow a report", "", ""),
    op(
        "get",
        "/v1/moderation/photos",
        Moderator,
        "Photos waiting for a decision",
        "cursor limit",
        "",
    ),
    op(
        "post",
        "/v1/moderation/photos/{id}",
        Moderator,
        "Approve or reject",
        "",
        "!decision reason blur",
    ),
    op("get", "/v1/moderation/photos/{id}/{file}", Moderator, "Image of a waiting photo", "", ""),
    op("get", "/v1/moderation/notices", Moderator, "Open reports about photos", "cursor limit", ""),
    op(
        "post",
        "/v1/moderation/notices/{id}",
        Moderator,
        "Remove or keep the photo",
        "",
        "!decision !reason wholePhoto",
    ),
    op(
        "post",
        "/v1/contributions",
        Public,
        "Ask to take part in the project (JSON, or the form of its site)",
        "",
        "!kind lang github wishes languages organisation sector contact request email !message",
    ),
    op(
        "get",
        "/v1/moderation/contributions",
        Moderator,
        "Requests to take part in the project",
        "state cursor limit",
        "",
    ),
    op("get", "/v1/moderation/contributions/{id}", Moderator, "One request", "", ""),
    op("patch", "/v1/moderation/contributions/{id}", Moderator, "Settle it", "", "state note"),
    op("delete", "/v1/moderation/contributions/{id}", Moderator, "Delete it for good", "", ""),
    op("get", "/v1/developers", Public, "What API tokens open, and their limits", "", ""),
    op("get", "/v1/me/api-tokens", User, "Own API tokens, and what they used today", "", ""),
    op(
        "post",
        "/v1/me/api-tokens",
        User,
        "Create an API token; the answer is the only one that holds it",
        "",
        "!name !days !currentPassword",
    ),
    op("delete", "/v1/me/api-tokens/{id}", User, "Revoke an API token", "", ""),
    op(
        "post",
        "/v1/mcp",
        Token,
        "Model Context Protocol: one JSON-RPC message, see docs/developers.md",
        "",
        "!jsonrpc id !method params",
    ),
    op("put", "/v1/me/kind", User, "Become a merchant, or a plain account again", "", "!kind"),
    op("get", "/v1/me/administration-request", User, "Own request, or null", "", ""),
    op(
        "put",
        "/v1/me/administration-request",
        User,
        "Ask for the account of an administration: an admin decides",
        "",
        "!organisation !position !email !reason",
    ),
    op("delete", "/v1/me/administration-request", User, "Withdraw it", "", ""),
    op("get", "/v1/me/boards", User, "Own boards", "", ""),
    op("post", "/v1/me/boards", Owner, "Make a board", "", "!name !content"),
    op("post", "/v1/me/boards/preview", Owner, "Data of a board not saved yet", "", "!content"),
    op("get", "/v1/me/boards/{id}", User, "One board", "", ""),
    op("put", "/v1/me/boards/{id}", Owner, "Change a board", "", "!name !content"),
    op("delete", "/v1/me/boards/{id}", User, "Delete a board, with its link", "", ""),
    op(
        "post",
        "/v1/me/boards/{id}/link",
        Owner,
        "Make its display link, or another one; the answer is the only one that holds the secret",
        "",
        "",
    ),
    op("delete", "/v1/me/boards/{id}/link", User, "Revoke its display link", "", ""),
    op("get", "/v1/display", Link, "What a screen shows", "", ""),
    op("post", "/v1/televisions", Public, "A code for a television without a board", "", ""),
    op("get", "/v1/televisions", Link, "Secret of the display, once the code is typed", "", ""),
    op("delete", "/v1/televisions", Link, "Let go of the board of this television", "", ""),
    op("post", "/v1/me/televisions/code", Owner, "What shows this code", "", "!code"),
    op("post", "/v1/me/boards/{id}/televisions", Owner, "Connect a television", "", "!code !name"),
    op("delete", "/v1/me/boards/{id}/televisions/{television}", User, "Disconnect one", "", ""),
    op(
        "post",
        "/v1/admin/accounts/search",
        Admin,
        "Accounts, the newest first",
        "",
        "query kind suspended cursor limit",
    ),
    op("get", "/v1/admin/accounts/{id}", Admin, "One account, and what was done to it", "", ""),
    op(
        "delete",
        "/v1/admin/accounts/{id}",
        Admin,
        "Delete an account and its data",
        "",
        "!reason !currentPassword",
    ),
    op(
        "put",
        "/v1/admin/accounts/{id}/kind",
        Admin,
        "Change the kind of an account",
        "",
        "!kind !reason !currentPassword",
    ),
    op(
        "put",
        "/v1/admin/accounts/{id}/suspension",
        Admin,
        "Suspend: sessions, API tokens and screens stop at once",
        "",
        "!reason !currentPassword",
    ),
    op("delete", "/v1/admin/accounts/{id}/suspension", Admin, "Reactivate", "", "!currentPassword"),
    op("get", "/v1/admin/requests", Admin, "Requests of administrations", "state cursor limit", ""),
    op(
        "post",
        "/v1/admin/requests/{id}",
        Admin,
        "Accept, with the password, or refuse",
        "",
        "!decision !requestId answer currentPassword",
    ),
    op("post", "/v1/admin/refusals", Admin, "Refuse several requests", "", "!requestIds !answer"),
    op("get", "/v1/admin/statistics", Admin, "Use of the service, totals only", "days", ""),
    op("get", "/v1/admin/log", Admin, "What the admins did", "cursor limit", ""),
    op("get", "/v1/traffic", Public, "The road seen from the buses (beta)", "!bbox zoom", ""),
    op("get", "/v1/statistics/range", Public, "What the network statistics cover", "", ""),
    op(
        "get",
        "/v1/statistics/network",
        Public,
        "The network over a day, week, month or year",
        "!period carrier kind days years",
        "",
    ),
    op(
        "get",
        "/v1/statistics/lines",
        Public,
        "Lines in the order of a figure",
        "!period carrier kind days order limit",
        "",
    ),
    op(
        "get",
        "/v1/statistics/lines/{id}",
        Public,
        "One line over a day, week, month or year",
        "!period days years",
        "",
    ),
    op("get", "/v1/open/stats", Public, "Punctuality now", "", ""),
    op("get", "/v1/open/datasets", Public, "Open data files", "", ""),
    op("get", "/v1/open/datasets/{file}", Public, "One CSV file", "", ""),
    op("get", "/v1/openapi.json", Public, "This document", "", ""),
    op("get", "/healthz", Public, "The process is alive", "", ""),
    op("get", "/readyz", Public, "Timetable and feed are usable", "", ""),
];

/// Splits "!a b" into (name, required).
fn fields(list: &'static str) -> impl Iterator<Item = (&'static str, bool)> {
    list.split_whitespace().map(|f| (f.trim_start_matches('!'), f.starts_with('!')))
}

fn describe(operation: &Operation) -> Value {
    let in_path = operation.path.split('{').skip(1).filter_map(|p| p.split('}').next());
    let mut parameters: Vec<Value> = in_path
        .map(|name| json!({"name": name, "in": "path", "required": true, "schema": {"type": "string"}}))
        .collect();
    parameters.extend(fields(operation.query).map(|(name, required)| {
        json!({"name": name, "in": "query", "required": required, "schema": {"type": "string"}})
    }));
    let mut value = json!({
        "summary": operation.summary,
        "parameters": parameters,
        "responses": {
            "2XX": {"description": "Success"},
            "default": {
                "description": "Error",
                "content": {"application/json": {"schema": {"$ref": "#/components/schemas/Error"}}},
            },
        },
    });
    let units = units(&operation.method.to_uppercase(), operation.path);
    if let Some(units) = units {
        value["x-units"] = json!(units);
    }
    match operation.access {
        // The empty choice: an API token may come with the request, or nothing.
        Public if units.is_some() => value["security"] = json!([{}, {"apiToken": []}]),
        Public => {}
        User | Moderator | Admin | Owner => value["security"] = json!([{"bearer": []}]),
        Link => value["security"] = json!([{"displayLink": []}]),
        Token => value["security"] = json!([{"apiToken": []}]),
    }
    let who = match operation.access {
        Moderator => "Moderators only.",
        Admin => "Admins only.",
        Owner => "Merchants and administrations only.",
        _ => "",
    };
    if !who.is_empty() {
        value["description"] = json!(who);
    }
    if !operation.body.is_empty() {
        let properties: serde_json::Map<String, Value> =
            fields(operation.body).map(|(name, _)| (name.to_owned(), json!({}))).collect();
        let required: Vec<&str> =
            fields(operation.body).filter(|f| f.1).map(|(name, _)| name).collect();
        let mut schema = json!({"type": "object", "properties": properties});
        if !required.is_empty() {
            schema["required"] = json!(required);
        }
        value["requestBody"] =
            json!({"required": true, "content": {"application/json": {"schema": schema}}});
    }
    value
}

static DOCUMENT: LazyLock<String> = LazyLock::new(|| {
    let mut paths = serde_json::Map::new();
    for operation in OPERATIONS {
        paths.entry(operation.path).or_insert_with(|| json!({}))[operation.method] =
            describe(operation);
    }
    json!({
        "openapi": "3.1.0",
        "info": {
            "title": "Trajeo API",
            "version": env!("CARGO_PKG_VERSION"),
            "description": "Live map of the buses, trams, metros and trains of Belgium. Response shapes and binary frames are described in docs/api-contract.md. Operations with `x-units` accept an API token, created in an account, and take that many units from its allowance; the others refuse it. Data under CC BY 4.0: see /v1/carriers for the credits.",
        },
        "paths": paths,
        "components": {
            "securitySchemes": {
                "bearer": {"type": "http", "scheme": "bearer", "bearerFormat": "JWT",
                    "description": "Session of the app"},
                "apiToken": {"type": "http", "scheme": "bearer", "bearerFormat": "trj_...",
                    "description": "API token: read-only, public data"},
                "displayLink": {"type": "http", "scheme": "bearer", "bearerFormat": "dsp_...",
                    "description": "Secret of a display link (dsp_) or of a television (tvd_): one board. A television that waits has another one (tvw_), which only opens /v1/televisions"},
            },
            "schemas": {"Error": {
                "type": "object",
                "required": ["error"],
                "properties": {"error": {
                    "type": "object",
                    "required": ["code", "message"],
                    "properties": {"code": {"type": "string"}, "message": {"type": "string"}},
                }},
            }},
        },
    })
    .to_string()
});

pub async fn document() -> impl IntoResponse {
    ([(CONTENT_TYPE, "application/json")], DOCUMENT.as_str())
}
