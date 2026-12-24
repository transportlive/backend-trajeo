//! The tools as an agent discovers them, always in the same order.

use serde_json::{Value, json};

use super::model::Tool;

fn text(description: &str) -> Value {
    json!({"type": "string", "description": description})
}

fn limit(default: usize, most: usize) -> Value {
    json!({"type": "integer", "minimum": 1, "maximum": most, "default": default})
}

fn carriers() -> Value {
    json!({"type": "array", "items": {"type": "string"},
        "description": "Only these carriers, by id as in navibee://carriers; all by default"})
}

fn kinds() -> Value {
    json!({"type": "array", "items": {"type": "string", "enum": ["train", "metro", "tram", "bus"]},
        "description": "Only these kinds of vehicles; all by default"})
}

fn object(properties: Value, required: &[&str]) -> Value {
    json!({"type": "object", "properties": properties, "required": required,
        "additionalProperties": false})
}

pub const TOOLS: &[Tool] = &[
    Tool {
        name: "find_stop",
        title: "Find a stop",
        description: "Finds stops and stations by name; accents and small mistakes are \
            tolerated. Returns the ids that next_departures, plan_trip and alerts take. A \
            station stands for all its platforms.",
        units: 2,
        schema: || {
            object(
                json!({"query": text("Name, with the town if known, e.g. \"Namur gare\""),
                    "carriers": carriers(), "kinds": kinds(), "limit": limit(5, 20)}),
                &["query"],
            )
        },
    },
    Tool {
        name: "find_place",
        title: "Find an address",
        description: "Finds addresses, streets and towns in Belgium, with their coordinates \
            (`point`), which plan_trip and live_vehicles take. Use find_stop for a stop.",
        units: 2,
        schema: || {
            object(
                json!({"query": text("Address, street or town, e.g. \"rue de Fer 12 Namur\""),
                    "limit": limit(5, 10)}),
                &["query"],
            )
        },
    },
    Tool {
        name: "next_departures",
        title: "Next departures",
        description: "Next departures from a stop or a station, delays included. `source` says \
            who gives the expected time: operator, computed (from the last known delay) or \
            timetable (nothing known in real time).",
        units: 1,
        schema: || {
            object(
                json!({"stopId": text("Id from find_stop"),
                    "lineId": text("Only this line, by id from line_info"),
                    "limit": limit(8, 20)}),
                &["stopId"],
            )
        },
    },
    Tool {
        name: "plan_trip",
        title: "Plan a journey",
        description: "Journeys between two places, by all carriers together, walks included. \
            Returns at most three. The walks are estimated in a straight line. The costliest \
            tool: call it once per question.",
        units: 10,
        schema: || {
            object(
                json!({"from": text("Stop id from find_stop, or \"lat,lon\" from find_place"),
                    "to": text("Stop id from find_stop, or \"lat,lon\" from find_place"),
                    "time": text("Local time in ISO 8601, e.g. 2027-03-05T08:30; now by default"),
                    "arriveBy": {"type": "boolean", "default": false,
                        "description": "`time` is the latest arrival, not the departure"},
                    "maxWalkMeters": {"type": "integer", "minimum": 0},
                    "carriers": carriers(), "kinds": kinds()}),
                &["from", "to"],
            )
        },
    },
    Tool {
        name: "live_vehicles",
        title: "Vehicles on the road",
        description: "Vehicles on the road now, on a line or around a point: give lineId, near \
            or both. `estimated: true` = the operator publishes no position, it is computed \
            from the timetable and the last known delay.",
        units: 2,
        schema: || {
            object(
                json!({"lineId": text("Id from line_info"),
                    "near": text("\"lat,lon\", the closest vehicles first"),
                    "radiusMeters": {"type": "number", "minimum": 100, "maximum": 5000,
                        "default": 1000},
                    "limit": limit(20, 50)}),
                &[],
            )
        },
    },
    Tool {
        name: "line_info",
        title: "A line",
        description: "A line by its id: directions with their stops, alerts, vehicles on the \
            road. With `query` instead of `lineId`: the ids of the lines with this number or \
            name.",
        units: 2,
        schema: || {
            object(
                json!({"lineId": text("Id of the line"),
                    "query": text("Number or name, e.g. \"51\""), "carriers": carriers()}),
                &[],
            )
        },
    },
    Tool {
        name: "alerts",
        title: "Service alerts",
        description: "Disruptions announced by the operators, the latest first, for a line, a \
            stop, a carrier or everything.",
        units: 1,
        schema: || {
            object(
                json!({"lineId": text("Id from line_info"), "stopId": text("Id from find_stop"),
                    "carrier": text("Id as in navibee://carriers"),
                    "upcoming": {"type": "boolean", "default": false,
                        "description": "Announced for later, instead of now"},
                    "language": {"type": "string", "enum": ["fr", "nl", "en", "de"],
                        "default": "fr"},
                    "limit": limit(10, 20)}),
                &[],
            )
        },
    },
    Tool {
        name: "network_status",
        title: "The network now",
        description: "The whole network at this moment: vehicles on the road, how many are on \
            time, cancelled trips, and whether the feed of each carrier is up to date.",
        units: 1,
        schema: || object(json!({}), &[]),
    },
    Tool {
        name: "punctuality_statistics",
        title: "Punctuality over time",
        description: "Punctuality and cancellations over a past day, week, month or year, for \
            the network, a carrier, a kind of vehicle or a line, compared with the period \
            before and with other years; or, with `ranking`, the lines in order. Small numbers \
            are withheld (null).",
        units: 3,
        schema: || {
            object(
                json!({"period": text("2027-03-05, 2027-W09, 2027-03 or 2027; the last month \
                        with figures by default"),
                    "lineId": text("Id from line_info; excludes carrier, kind and ranking"),
                    "carrier": text("Id as in navibee://carriers"),
                    "kind": {"type": "string", "enum": ["train", "metro", "tram", "bus"]},
                    "days": {"type": "string", "enum": ["all", "working", "resting"],
                        "default": "all"},
                    "ranking": {"type": "string", "enum": ["late", "punctual", "cancelled"],
                        "description": "Lines with the most of it first"},
                    "limit": limit(10, 20)}),
                &[],
            )
        },
    },
];
