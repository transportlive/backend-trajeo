//! Each tool asks the service of a module, as the app does, and keeps what a
//! model needs.

mod lines;
mod plan;
mod statistics;
mod stops;
mod vehicles;

use std::sync::Arc;

use serde_json::{Value, json};

use super::model::{ToolError, ToolResult};
use super::text::local_time;
use crate::app::App;
use crate::core::http::ApiError;
use crate::core::http::extract::Client;
use crate::modules::carriers::service::credits;

pub async fn run(app: &Arc<App>, client: &Client, name: &str, arguments: Value) -> ToolResult {
    match name {
        "find_stop" => stops::find_stop(app, client, arguments).await,
        "find_place" => stops::find_place(app, client, arguments).await,
        "next_departures" => stops::next_departures(app, client, arguments).await,
        "plan_trip" => plan::plan_trip(app, client, arguments).await,
        "live_vehicles" => vehicles::live_vehicles(app, arguments),
        "line_info" => lines::line_info(app, client, arguments).await,
        "alerts" => lines::service_alerts(app, arguments),
        "network_status" => vehicles::network_status(app, arguments),
        "punctuality_statistics" => statistics::punctuality(app, client, arguments).await,
        _ => Err(ToolError("this tool does not answer yet".to_owned())),
    }
}

impl From<ApiError> for ToolError {
    fn from(error: ApiError) -> Self {
        let (_, message, wait) = error.parts();
        Self(match wait {
            Some(seconds) => format!("{message}; try again in {seconds} seconds"),
            None => message.to_owned(),
        })
    }
}

fn mistake(message: &str) -> ToolError {
    ToolError(message.to_owned())
}

/// An answer of a service, as the API would write it.
fn plain(value: impl serde::Serialize) -> ToolResult {
    serde_json::to_value(value).map_err(|error| ApiError::internal(error).into())
}

fn items(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn at(value: &Value) -> Option<String> {
    value.as_i64().map(local_time)
}

/// Adds what every answer carries: its time, and the credit that the licences ask.
fn answer(app: &App, mut value: Value) -> Value {
    let credits: Vec<String> = credits(app).into_iter().map(|(_, credit)| credit.text).collect();
    value["asOf"] = json!(local_time(app.clock.now()));
    value["attribution"] = json!(format!("{} (modified data)", credits.join("; ")));
    if app.config.is_demo() {
        value["demo"] = json!("recorded samples, not the present situation");
    }
    value
}
