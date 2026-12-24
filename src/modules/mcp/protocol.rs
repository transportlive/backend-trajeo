//! Reads a message, and checks it against the headers that repeat it.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Map, Value};

use super::model::{
    Era, Fault, INVALID_PARAMS, LEGACY, MODERN, PARSE_ERROR, SUPPORTED, UNSUPPORTED_VERSION,
};
use super::response::unsupported;

const VERSION_KEY: &str = "io.modelcontextprotocol/protocolVersion";
const CAPABILITIES_KEY: &str = "io.modelcontextprotocol/clientCapabilities";
const MAX_ID: usize = 200;

/// The headers of the transport; `Err` when one cannot be read.
#[derive(Default)]
pub struct Headers<'a> {
    pub version: Option<&'a str>,
    pub method: Option<&'a str>,
    pub name: Option<&'a str>,
}

#[derive(Debug, PartialEq)]
pub struct Request {
    pub id: Value,
    pub method: String,
    pub params: Map<String, Value>,
    pub era: Era,
}

#[derive(Debug, PartialEq)]
pub enum Message {
    Request(Request),
    /// Expects no answer.
    Notification,
}

/// The id to answer with, `Null` when there is none, and what is wrong.
type Rejected = (Value, Fault);

pub fn read(body: &[u8], headers: &Headers) -> Result<Message, Rejected> {
    let nobody = |fault| (Value::Null, fault);
    // The parser refuses more than 128 levels.
    let message: Value = serde_json::from_slice(body)
        .map_err(|_| nobody(Fault::new(400, PARSE_ERROR, "the body is not valid JSON")))?;
    let mut message = match message {
        Value::Object(message) => message,
        Value::Array(_) => {
            return Err(nobody(Fault::invalid("batches are not supported: send one message")));
        }
        _ => return Err(nobody(Fault::invalid("a JSON-RPC message is an object"))),
    };
    let id = message.remove("id");
    let is_valid_id = |id: &Value| match id {
        Value::String(text) => text.len() <= MAX_ID,
        Value::Number(number) => number.is_i64() || number.is_u64(),
        _ => false,
    };
    if id.as_ref().is_some_and(|id| !is_valid_id(id)) {
        return Err(nobody(Fault::invalid("id must be a string or an integer")));
    }
    let answer_to = id.clone().unwrap_or_default();
    let rejected = |fault| (answer_to.clone(), fault);
    if message.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Err(rejected(Fault::invalid("jsonrpc must be \"2.0\"")));
    }
    let Some(Value::String(method)) = message.remove("method") else {
        return Err(rejected(Fault::invalid("method is missing")));
    };
    let Some(id) = id else { return Ok(Message::Notification) };
    let params = match message.remove("params") {
        None => Map::new(),
        Some(Value::Object(params)) => params,
        Some(_) => return Err(rejected(Fault::invalid("params must be an object"))),
    };
    let era = era(&method, &params, headers).map_err(rejected)?;
    Ok(Message::Request(Request { id, method, params, era }))
}

fn era(method: &str, params: &Map<String, Value>, headers: &Headers) -> Result<Era, Fault> {
    let meta = params.get("_meta").and_then(Value::as_object);
    let declared = meta.and_then(|m| m.get(VERSION_KEY)).map(|v| v.as_str().unwrap_or_default());
    let Some(declared) = declared else {
        return match headers.version {
            // Opens the older versions, before any version is agreed on.
            _ if method == "initialize" => Ok(Era::Legacy),
            Some(version) if LEGACY.contains(&version) => Ok(Era::Legacy),
            Some(MODERN) => {
                let missing = format!("params._meta must hold {VERSION_KEY}");
                Err(Fault::new(400, INVALID_PARAMS, missing))
            }
            Some(version) => Err(refused_version(version)),
            None => Err(Fault::mismatch(format!(
                "the MCP-Protocol-Version header is missing; supported: {}",
                SUPPORTED.join(", ")
            ))),
        };
    };
    if headers.version != Some(declared) {
        return Err(Fault::mismatch("MCP-Protocol-Version does not match the body"));
    }
    if declared != MODERN {
        return Err(refused_version(declared));
    }
    if !meta.and_then(|m| m.get(CAPABILITIES_KEY)).is_some_and(Value::is_object) {
        let missing = format!("params._meta must hold {CAPABILITIES_KEY}");
        return Err(Fault::new(400, INVALID_PARAMS, missing));
    }
    if headers.method != Some(method) {
        return Err(Fault::mismatch("Mcp-Method is missing or does not match the body"));
    }
    let named = match method {
        "tools/call" | "prompts/get" => params.get("name"),
        "resources/read" => params.get("uri"),
        _ => return Ok(Era::Modern),
    };
    let sent = headers.name.and_then(decoded);
    if sent.is_none() || sent.as_deref() != named.and_then(Value::as_str) {
        return Err(Fault::mismatch("Mcp-Name is missing or does not match the body"));
    }
    Ok(Era::Modern)
}

fn refused_version(requested: &str) -> Fault {
    let requested: String = requested.chars().take(40).collect();
    let fault = Fault::new(400, UNSUPPORTED_VERSION, "unsupported protocol version");
    Fault { data: Some(unsupported(&requested)), ..fault }
}

/// A header value, plain or as `=?base64?...?=`.
fn decoded(value: &str) -> Option<String> {
    let inner = value.strip_prefix("=?base64?").and_then(|v| v.strip_suffix("?="));
    match inner {
        Some(inner) => String::from_utf8(STANDARD.decode(inner).ok()?).ok(),
        None => Some(value.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn code(body: &str, headers: &Headers) -> i32 {
        read(body.as_bytes(), headers).unwrap_err().1.code
    }

    fn modern(method: &str, extra: Value) -> String {
        let mut params = json!({"_meta": {VERSION_KEY: MODERN, CAPABILITIES_KEY: {}}});
        params.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}).to_string()
    }

    #[test]
    fn malformed_messages() {
        let none = Headers::default();
        assert_eq!(code("{", &none), PARSE_ERROR);
        assert_eq!(code("\u{0}", &none), PARSE_ERROR);
        assert_eq!(code(&"[".repeat(10_000), &none), PARSE_ERROR, "too deep");
        let deep = format!("{}1{}", "{\"a\":".repeat(3_000), "}".repeat(3_000));
        assert_eq!(code(&deep, &none), PARSE_ERROR);
        for body in [
            "[]",
            r#"[{"jsonrpc":"2.0","id":1,"method":"ping"}]"#,
            "1",
            "null",
            r#"{"id":1,"method":"ping"}"#,
            r#"{"jsonrpc":"1.0","id":1,"method":"ping"}"#,
            r#"{"jsonrpc":"2.0","id":null,"method":"ping"}"#,
            r#"{"jsonrpc":"2.0","id":1.5,"method":"ping"}"#,
            r#"{"jsonrpc":"2.0","id":{},"method":"ping"}"#,
            r#"{"jsonrpc":"2.0","id":1}"#,
            r#"{"jsonrpc":"2.0","id":1,"result":{}}"#,
            r#"{"jsonrpc":"2.0","id":1,"method":5}"#,
            r#"{"jsonrpc":"2.0","id":1,"method":"ping","params":[]}"#,
        ] {
            assert_eq!(code(body, &none), super::super::model::INVALID_REQUEST, "{body}");
        }
    }

    #[test]
    fn the_headers_must_repeat_the_body() {
        let mismatch = super::super::model::HEADER_MISMATCH;
        let headers = |version, method, name| Headers { version, method, name };
        let list = modern("tools/list", json!({}));
        let good = headers(Some(MODERN), Some("tools/list"), None);
        let Message::Request(request) = read(list.as_bytes(), &good).unwrap() else { panic!() };
        assert_eq!((request.era, request.id), (Era::Modern, json!(1)));
        assert_eq!(code(&list, &headers(None, Some("tools/list"), None)), mismatch);
        assert_eq!(code(&list, &headers(Some(LEGACY[0]), Some("tools/list"), None)), mismatch);
        assert_eq!(code(&list, &headers(Some(MODERN), None, None)), mismatch);
        assert_eq!(code(&list, &headers(Some(MODERN), Some("tools/call"), None)), mismatch);

        let call = modern("tools/call", json!({"name": "é"}));
        let named = |name| headers(Some(MODERN), Some("tools/call"), name);
        assert!(read(call.as_bytes(), &named(Some("=?base64?w6k=?="))).is_ok());
        for wrong in [None, Some("e"), Some("=?base64?!?="), Some("=?base64?/w==?=")] {
            assert_eq!(code(&call, &named(wrong)), mismatch, "{wrong:?}");
        }
        assert_eq!(code(&modern("tools/call", json!({})), &named(None)), mismatch);
    }

    #[test]
    fn versions() {
        let version = |version| Headers { version, ..Headers::default() };
        let plain = |method| format!(r#"{{"jsonrpc":"2.0","id":"a","method":"{method}"}}"#);
        for (method, header) in
            [("initialize", None), ("ping", Some(LEGACY[0])), ("tools/list", Some(LEGACY[1]))]
        {
            let read = read(plain(method).as_bytes(), &version(header)).unwrap();
            assert!(matches!(read, Message::Request(Request { era: Era::Legacy, .. })));
        }
        let unknown = version(Some("1900-01-01"));
        let (id, fault) = read(plain("ping").as_bytes(), &unknown).unwrap_err();
        assert_eq!((id, fault.status, fault.code), (json!("a"), 400, UNSUPPORTED_VERSION));
        assert_eq!(fault.data.unwrap()["supported"], json!(SUPPORTED));
        assert_eq!(code(&plain("ping"), &version(Some(MODERN))), INVALID_PARAMS);
        assert_eq!(code(&plain("ping"), &version(None)), super::super::model::HEADER_MISMATCH);
        let no_capabilities = json!({"jsonrpc": "2.0", "id": 1, "method": "ping",
            "params": {"_meta": {VERSION_KEY: MODERN}}});
        assert_eq!(code(&no_capabilities.to_string(), &version(Some(MODERN))), INVALID_PARAMS);
        let notification = br#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
        assert_eq!(read(notification, &version(None)).unwrap(), Message::Notification);
    }
}
