//! From a method of the protocol to its result.

use std::sync::Arc;

use serde_json::Value;

use super::model::{Era, Fault, METHOD_NOT_FOUND, ToolError};
use super::protocol::Request;
use super::{catalog, resources, response, tools};
use crate::app::App;
use crate::core::http::extract::Client;
use crate::modules::api_tokens::model::DataAccess;
use crate::modules::api_tokens::service as allowance;

/// Who asks: the account that pays, and the address behind the usual limits.
pub struct Caller {
    pub access: DataAccess,
    pub client: Client,
}

/// Every list of a tool is bounded; this catches what was not foreseen.
const MAX_ANSWER: usize = 32 * 1024;

pub async fn handle(app: &Arc<App>, caller: &Caller, request: &Request) -> Result<Value, Fault> {
    let params = &request.params;
    let text = |name: &str| params.get(name).and_then(Value::as_str);
    match (request.method.as_str(), request.era) {
        ("initialize", Era::Legacy) => Ok(response::initialized(text("protocolVersion"))),
        ("ping", Era::Legacy) => Ok(Value::Object(serde_json::Map::new())),
        ("server/discover", Era::Modern) => Ok(response::discovered()),
        ("tools/list", _) => Ok(response::tools(catalog::TOOLS)),
        ("resources/list", _) => Ok(response::resources(resources::LIST)),
        ("resources/templates/list", _) => Ok(response::no_templates()),
        ("resources/read", _) => {
            let uri = text("uri").ok_or_else(|| Fault::parameters("uri is missing"))?;
            let content = resources::read(app, uri)?;
            Ok(response::resource(uri, &content))
        }
        ("tools/call", _) => {
            let name = text("name").ok_or_else(|| Fault::parameters("name is missing"))?;
            let arguments = params.get("arguments").cloned().unwrap_or_default();
            call(app, caller, name, arguments).await
        }
        (_, era) => {
            // An older client takes a 404 for the end of a session.
            let status = if era == Era::Modern { 404 } else { 200 };
            Err(Fault::new(status, METHOD_NOT_FOUND, "method not found"))
        }
    }
}

async fn call(
    app: &Arc<App>,
    caller: &Caller,
    name: &str,
    arguments: Value,
) -> Result<Value, Fault> {
    let Some(tool) = catalog::TOOLS.iter().find(|tool| tool.name == name) else {
        let known: Vec<&str> = catalog::TOOLS.iter().map(|tool| tool.name).collect();
        return Err(Fault::parameters(format!("unknown tool; there are {}", known.join(", "))));
    };
    let work = async {
        // The request itself has already paid one.
        allowance::spend(app, &caller.access, tool.units - 1).await?;
        let _place = allowance::place(app, &caller.access, tool.units).await?;
        tools::run(app, &caller.client, name, arguments).await
    };
    let result = work.await.and_then(|value| {
        let is_small = value.to_string().len() <= MAX_ANSWER;
        let error = || ToolError("the answer is too long: ask for less".to_owned());
        is_small.then_some(value).ok_or_else(error)
    });
    Ok(response::tool_result(&result))
}
