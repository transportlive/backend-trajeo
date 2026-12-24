//! The Model Context Protocol server, as its clients use it.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use axum::body::Body;
use axum::http::{Method, Request, header};
use common::{Answer, Bench, passphrase};
use serde_json::{Value, json};

const MODERN: &str = "2026-07-28";
const TOOLS: [&str; 9] = [
    "find_stop",
    "find_place",
    "next_departures",
    "plan_trip",
    "live_vehicles",
    "line_info",
    "alerts",
    "network_status",
    "punctuality_statistics",
];

struct Agent {
    bench: Bench,
    token: String,
}

impl Agent {
    async fn new(settings: &[(&str, &str)]) -> Self {
        let bench = Bench::populated_with(settings);
        let session = bench.token("ada").await;
        let body = json!({"name": "agent", "days": 30, "currentPassword": passphrase("ada")});
        let created = bench.post_as(&session, "/v1/me/api-tokens", body).await.expect(201);
        let token = created["token"].as_str().unwrap().to_owned();
        Self { bench, token }
    }

    async fn wide() -> Self {
        Self::new(&[
            ("API_UNITS_PER_MINUTE", "100000"),
            ("API_UNITS_PER_DAY", "1000000"),
            ("API_GLOBAL_UNITS_PER_MINUTE", "1000000"),
        ])
        .await
    }

    async fn raw(&self, body: impl Into<Body>, headers: &[(&str, &str)]) -> Answer {
        let mut request = Request::post("/v1/mcp")
            .header(header::AUTHORIZATION, format!("Bearer {}", self.token))
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::ACCEPT, "application/json, text/event-stream");
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        self.bench.send(request.body(body.into()).unwrap()).await
    }

    /// A request of the current version, with the headers that it needs.
    async fn ask(&self, method: &str, mut params: Value) -> Answer {
        params["_meta"] = json!({
            "io.modelcontextprotocol/protocolVersion": MODERN,
            "io.modelcontextprotocol/clientCapabilities": {},
        });
        let name = params["name"].as_str().or(params["uri"].as_str()).map(str::to_owned);
        let mut headers = vec![("mcp-protocol-version", MODERN), ("mcp-method", method)];
        headers.extend(name.as_deref().map(|name| ("mcp-name", name)));
        let body = json!({"jsonrpc": "2.0", "id": 7, "method": method, "params": params});
        self.raw(body.to_string(), &headers).await
    }

    /// Text of a tool, and whether it is an error.
    async fn tool(&self, name: &str, arguments: Value) -> (String, bool) {
        let params = json!({"name": name, "arguments": arguments});
        let answer = self.ask("tools/call", params).await.expect(200);
        let result = &answer["result"];
        assert_eq!(result["resultType"], "complete", "{answer}");
        let text = result["content"][0]["text"].as_str().unwrap().to_owned();
        (text, result["isError"].as_bool().unwrap())
    }

    #[track_caller]
    fn parsed((text, is_error): (String, bool)) -> Value {
        assert!(!is_error, "{text}");
        serde_json::from_str(&text).unwrap()
    }
}

#[tokio::test]
async fn a_session_of_the_current_version() {
    let agent = Agent::wide().await;
    let found = agent.ask("server/discover", json!({})).await.expect(200);
    assert_eq!((&found["id"], &found["jsonrpc"]), (&json!(7), &json!("2.0")));
    let result = &found["result"];
    assert_eq!(result["supportedVersions"][0], MODERN);
    assert_eq!(result["_meta"]["io.modelcontextprotocol/serverInfo"]["name"], "navibee");
    let list = agent.ask("tools/list", json!({})).await.expect(200);
    let tools = list["result"]["tools"].as_array().unwrap();
    let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, TOOLS);
    for tool in tools {
        assert_eq!(tool["inputSchema"]["type"], "object");
        assert_eq!(tool["annotations"]["readOnlyHint"], true);
        assert!(tool["description"].as_str().unwrap().len() < 500);
    }
    for (method, field) in
        [("resources/list", "resources"), ("resources/templates/list", "resourceTemplates")]
    {
        let list = agent.ask(method, json!({})).await.expect(200);
        assert!(list["result"][field].is_array() && list["result"]["ttlMs"].is_u64());
    }
    for uri in ["navibee://carriers", "navibee://licence"] {
        let read = agent.ask("resources/read", json!({"uri": uri})).await.expect(200);
        let text = read["result"]["contents"][0]["text"].as_str().unwrap();
        assert!(serde_json::from_str::<Value>(text).unwrap().is_object());
        assert_eq!(read["result"]["cacheScope"], "public");
    }
}

#[tokio::test]
async fn older_clients_begin_with_a_handshake() {
    let agent = Agent::wide().await;
    let message = |method: &str, params: Value| {
        json!({"jsonrpc": "2.0", "id": "a", "method": method, "params": params}).to_string()
    };
    for (asked, given) in
        [("2025-06-18", "2025-06-18"), ("2025-11-25", "2025-11-25"), ("2024-11-05", "2025-11-25")]
    {
        let hello = json!({"protocolVersion": asked, "capabilities": {},
            "clientInfo": {"name": "t", "version": "1"}});
        let answer = agent.raw(message("initialize", hello), &[]).await;
        assert!(!answer.headers.contains_key("mcp-session-id"));
        let result = answer.expect(200)["result"].clone();
        assert_eq!(result["protocolVersion"], given);
        assert_eq!(result["serverInfo"]["name"], "navibee");
        assert!(result.get("resultType").is_none(), "a word of the later version");
    }
    let version = [("mcp-protocol-version", "2025-06-18")];
    let ready = json!({"jsonrpc": "2.0", "method": "notifications/initialized"}).to_string();
    let answer = agent.raw(ready, &version).await;
    assert_eq!((answer.status.as_u16(), answer.body.len()), (202, 0));
    let pong = agent.raw(message("ping", json!({})), &version).await.expect(200);
    assert_eq!(pong["result"], json!({}));
    let list = agent.raw(message("tools/list", json!({})), &version).await.expect(200);
    assert_eq!(list["result"]["tools"].as_array().unwrap().len(), TOOLS.len());
    let call = json!({"name": "network_status"});
    let status = agent.raw(message("tools/call", call), &version).await.expect(200);
    assert_eq!(status["result"]["isError"], false);
    let unknown = agent.raw(message("prompts/list", json!({})), &version).await.expect(200);
    assert_eq!(unknown["error"]["code"], -32601);
}

#[tokio::test]
async fn wrong_messages_get_the_errors_of_the_protocol() {
    let agent = Agent::wide().await;
    let error = |answer: Answer, status: u16| {
        let body = answer.expect(status);
        (body["error"]["code"].as_i64().unwrap(), body)
    };
    assert_eq!(error(agent.raw("{", &[]).await, 400).0, -32700);
    let batch = json!([{"jsonrpc": "2.0", "id": 1, "method": "ping"}]).to_string();
    let (code, body) = error(agent.raw(batch, &[]).await, 400);
    assert!(code == -32600 && body.get("id").is_none());
    let deep = format!(r#"{{"jsonrpc":"2.0","id":1,"method":{}"#, "[".repeat(8_000));
    assert_eq!(error(agent.raw(deep, &[]).await, 400).0, -32700);
    assert_eq!(error(agent.raw(vec![b' '; 40_000], &[]).await, 413).0, -32600);
    let ping = json!({"jsonrpc": "2.0", "id": 1, "method": "ping"}).to_string();
    let old = [("mcp-protocol-version", "1900-01-01")];
    let (code, body) = error(agent.raw(ping.clone(), &old).await, 400);
    assert_eq!((code, &body["error"]["data"]["supported"][0]), (-32022, &json!(MODERN)));
    assert_eq!(error(agent.raw(ping, &[]).await, 400).0, -32020);
    assert_eq!(error(agent.ask("prompts/list", json!({})).await, 404).0, -32601);
    assert_eq!(error(agent.ask("ping", json!({})).await, 404).0, -32601, "gone since 2026-07-28");
    let unknown = agent.ask("tools/call", json!({"name": "drop_tables"})).await;
    assert_eq!(error(unknown, 200).0, -32602);
    let unknown = agent.ask("resources/read", json!({"uri": "file:///etc/passwd"})).await;
    assert_eq!(error(unknown, 200).0, -32602);
    for method in [Method::GET, Method::DELETE] {
        for token in [None, Some(agent.token.as_str())] {
            let answer = agent.bench.call(method.clone(), "/v1/mcp", token, None).await;
            assert_eq!(answer.status, 405, "no stream and no session");
        }
    }
}

#[tokio::test]
async fn who_may_connect() {
    let agent = Agent::new(&[("CORS_ORIGINS", "https://app.example.org")]).await;
    let list = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}).to_string();
    let version = ("mcp-protocol-version", "2025-11-25");
    for (origin, status) in [
        ("https://app.example.org", 200),
        ("https://evil.example", 403),
        ("null", 403),
        ("http://localhost:1234", 403),
    ] {
        let answer = agent.raw(list.clone(), &[version, ("origin", origin)]).await;
        assert_eq!(answer.status, status, "{origin}");
    }
    let answer = agent.bench.post("/v1/mcp", json!({})).await;
    assert_eq!((answer.status.as_u16(), answer.code().as_str()), (401, "unauthorized"));
    assert_eq!(answer.headers[header::WWW_AUTHENTICATE], "Bearer");
    let request = Request::post("/v1/mcp")
        .header(header::AUTHORIZATION, format!("Bearer {}", agent.token))
        .header(header::CONTENT_TYPE, "text/plain");
    let answer = agent.bench.send(request.body(Body::from("{}")).unwrap()).await;
    assert_eq!(answer.status, 415, "a form of another site cannot send this type");
}

#[tokio::test]
async fn the_tools_answer_what_the_app_shows() {
    let agent = Agent::wide().await;
    let found = Agent::parsed(agent.tool("find_stop", json!({"query": "b"})).await);
    assert!(found["attribution"].as_str().unwrap().contains("LETEC"));
    let line = Agent::parsed(agent.tool("line_info", json!({"lineId": "tec:R1"})).await);
    assert_eq!(line["line"]["lineId"], "tec:R1");
    assert_eq!((&line["vehiclesOnTheRoad"], &line["alertCount"]), (&json!(1), &json!(1)));
    let number = line["line"]["number"].as_str().unwrap();
    let search = Agent::parsed(agent.tool("line_info", json!({"query": number})).await);
    assert_eq!(search["lines"][0]["lineId"], "tec:R1");

    let stop = json!({"stopId": "tec:B"});
    let next = Agent::parsed(agent.tool("next_departures", stop).await);
    let first = &next["departures"][0];
    let time = first["scheduled"].as_str().unwrap();
    assert!(time.starts_with("2026-12-23T") && time.ends_with("+01:00"), "{time}");
    let only = json!({"stopId": "tec:B", "lineId": "tec:R1", "limit": 1});
    let only = Agent::parsed(agent.tool("next_departures", only).await);
    assert_eq!(only["departures"].as_array().unwrap().len(), 1);

    let trip = json!({"from": "tec:A", "to": "tec:C", "time": "2026-12-23T07:50"});
    let trip = Agent::parsed(agent.tool("plan_trip", trip).await);
    assert!(trip["journeys"].as_array().unwrap().len() <= 3);
    assert_eq!(trip["walksEstimated"], true);

    let live = Agent::parsed(agent.tool("live_vehicles", json!({"lineId": "tec:R1"})).await);
    let vehicle = &live["vehicles"][0];
    assert_eq!((&live["total"], &vehicle["estimated"]), (&json!(1), &json!(false)));
    for private in ["speedKmh", "tripId", "handle", "bearing"] {
        assert!(vehicle.get(private).is_none(), "{private}");
    }
    let near = json!({"near": "50.0,4.014", "radiusMeters": 200});
    let near = Agent::parsed(agent.tool("live_vehicles", near).await);
    assert_eq!((&near["total"], &near["vehicles"][0]["lineId"]), (&json!(1), &json!("tec:R1")));

    let alerts = Agent::parsed(agent.tool("alerts", json!({"language": "en"})).await);
    assert_eq!(alerts["alerts"][0]["header"], "Works");
    assert_eq!(alerts["alerts"][0]["url"], Value::Null, "not a web address");
    let status = Agent::parsed(agent.tool("network_status", json!({})).await);
    assert_eq!(
        (&status["vehicles"], &status["carriers"][0]["upToDate"]),
        (&json!(2), &json!(true))
    );
    let figures = json!({"period": "2026-12", "carrier": "tec"});
    let figures = Agent::parsed(agent.tool("punctuality_statistics", figures).await);
    assert_eq!(figures["period"]["id"], "2026-12");
}

#[tokio::test]
async fn a_model_can_correct_its_mistakes() {
    let agent = Agent::wide().await;
    for (tool, arguments, hint) in [
        ("find_stop", json!({}), "query"),
        ("find_stop", json!({"query": "a", "town": "b"}), "unknown field `town`"),
        ("find_stop", json!({"query": "a", "carriers": ["sbb"]}), "unknown carrier"),
        ("find_stop", json!({"query": "x".repeat(201)}), "200"),
        ("find_place", json!({"query": "Namur"}), "not installed"),
        ("next_departures", json!({"stopId": "B"}), "find_stop"),
        ("next_departures", json!({"stopId": "tec:B", "lineId": "9"}), "line_info"),
        ("plan_trip", json!({"from": "here", "to": "tec:C"}), "find_stop"),
        ("plan_trip", json!({"from": "tec:A", "to": "91,4"}), "find_place"),
        ("plan_trip", json!({"from": "tec:A", "to": "tec:C", "time": "8am"}), "T08:30"),
        (
            "plan_trip",
            json!({"from": "tec:A", "to": "tec:C", "time": "2031-01-01T08:00"}),
            "outside",
        ),
        ("live_vehicles", json!({}), "lineId"),
        ("live_vehicles", json!({"near": "50,4", "radiusMeters": 90_000}), "5000"),
        ("line_info", json!({}), "query"),
        ("alerts", json!({"stopId": "nowhere"}), "unknown stop"),
        ("alerts", json!([1]), "invalid arguments"),
        ("network_status", json!({"x": 1}), "unknown field"),
        ("punctuality_statistics", json!({}), "no figures yet"),
        ("punctuality_statistics", json!({"period": "yesterday"}), "2027-W09"),
        ("punctuality_statistics", json!({"period": "2026", "ranking": "best"}), "punctual"),
        ("punctuality_statistics", json!({"period": "2026", "lineId": "a", "kind": "bus"}), "only"),
    ] {
        let (text, is_error) = agent.tool(tool, arguments).await;
        assert!(is_error && text.contains(hint) && text.len() < 400, "{tool}: {text}");
    }
}

#[tokio::test]
async fn tools_cost_what_the_limit_says() {
    let agent = Agent::new(&[]).await;
    let left = |answer: &Answer| -> i64 {
        answer.headers["x-ratelimit-remaining"].to_str().unwrap().parse().unwrap()
    };
    let trip = json!({"name": "plan_trip", "arguments": {"from": "tec:A", "to": "tec:C"}});
    let answer = agent.ask("tools/call", trip.clone()).await;
    assert_eq!(left(&answer), 50);
    // Leaves nine: enough for the request, not for the tool.
    agent.ask("tools/list", json!({})).await;
    let mut refused = None;
    for _ in 0..6 {
        let answer = agent.ask("tools/call", trip.clone()).await;
        if answer.status == 200 && answer.json()["result"]["isError"] == true {
            refused = Some(answer.json()["result"]["content"][0]["text"].clone());
        }
    }
    let refused = refused.unwrap();
    let text = refused.as_str().unwrap();
    assert!(text.contains("allowance") && text.contains("try again in"), "{text}");
    for _ in 0..12 {
        agent.ask("tools/list", json!({})).await;
    }
    assert_eq!(agent.ask("tools/list", json!({})).await.status, 429);
}
