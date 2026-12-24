//! `POST /v1/mcp`, the only endpoint of the protocol.

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{Extension, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use serde_json::Value;

use super::model::Fault;
use super::protocol::{Headers, Message, read};
use super::response::{failure, success};
use super::service::{Caller, handle};
use crate::app::App;
use crate::core::http::extract::Client;
use crate::modules::api_tokens::model::{DataAccess, MCP};
use crate::modules::api_tokens::service::unauthorized;

/// The other methods answer 405: there is no stream to open and no session to
/// close.
pub fn routes() -> Router<Arc<App>> {
    Router::new().route(MCP, post(message))
}

fn refusal(id: &Value, fault: &Fault) -> Response {
    let status = StatusCode::from_u16(fault.status).unwrap_or(StatusCode::BAD_REQUEST);
    (status, Json(failure(id, fault))).into_response()
}

/// A page of another site must not use this server through the browser of a
/// visitor. Programs send no origin.
fn is_allowed(origin: Option<&HeaderValue>, allowed: &[HeaderValue]) -> bool {
    origin.is_none_or(|origin| allowed.contains(origin))
}

async fn message(
    State(app): State<Arc<App>>,
    client: Client,
    access: Option<Extension<DataAccess>>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    if !is_allowed(headers.get(header::ORIGIN), &app.config.cors_origins) {
        return refusal(&Value::Null, &Fault { status: 403, ..Fault::invalid("origin refused") });
    }
    // Set by the gate, which has checked the token.
    let Some(Extension(access)) = access else {
        let challenge = [(header::WWW_AUTHENTICATE, "Bearer")];
        return (challenge, unauthorized()).into_response();
    };
    let Ok(body) = body else {
        let fault = Fault { status: 413, ..Fault::invalid("the message is too large") };
        return refusal(&Value::Null, &fault);
    };
    let is_json = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.split(';').next().is_some_and(|t| t.trim() == "application/json"));
    if !is_json {
        let fault = Fault { status: 415, ..Fault::invalid("send application/json") };
        return refusal(&Value::Null, &fault);
    }
    let read_header = |name: &str| match headers.get(name).map(HeaderValue::to_str) {
        None => Ok(None),
        Some(Ok(text)) => Ok(Some(text.trim())),
        Some(Err(_)) => Err(Fault::mismatch(format!("{name} is not plain text"))),
    };
    let known = || {
        Ok(Headers {
            version: read_header("mcp-protocol-version")?,
            method: read_header("mcp-method")?,
            name: read_header("mcp-name")?,
        })
    };
    let request = match known().map_err(|fault| (Value::Null, fault)).and_then(|h| read(&body, &h))
    {
        Ok(Message::Request(request)) => request,
        Ok(Message::Notification) => return StatusCode::ACCEPTED.into_response(),
        Err((id, fault)) => return refusal(&id, &fault),
    };
    match handle(&app, &Caller { access, client }, &request).await {
        Ok(result) => Json(success(&request.id, request.era, result)).into_response(),
        Err(fault) => refusal(&request.id, &fault),
    }
}
