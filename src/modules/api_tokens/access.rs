//! Runs around every request: recognises the tokens for the data, and keeps them
//! to what they open. Session tokens go through untouched; the two kinds are
//! never taken for one another.

use std::sync::Arc;

use axum::extract::{MatchedPath, Request, State};
use axum::http::header::{AUTHORIZATION, CACHE_CONTROL, WWW_AUTHENTICATE};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use super::model::{DataAccess, MCP, PREFIX, units};
use super::service;
use crate::app::App;
use crate::core::http::{ApiError, ApiResult};

const MINUTE_LIMIT: HeaderName = HeaderName::from_static("x-ratelimit-limit");
const MINUTE_LEFT: HeaderName = HeaderName::from_static("x-ratelimit-remaining");
const MINUTE_RESET: HeaderName = HeaderName::from_static("x-ratelimit-reset");
const DAY_LIMIT: HeaderName = HeaderName::from_static("x-ratelimit-day-limit");
const DAY_LEFT: HeaderName = HeaderName::from_static("x-ratelimit-day-remaining");
const DAY_RESET: HeaderName = HeaderName::from_static("x-ratelimit-day-reset");
const LICENCE: HeaderName = HeaderName::from_static("x-data-license");
const ATTRIBUTION: HeaderName = HeaderName::from_static("x-data-attribution");

/// What the `Authorization` headers hold.
#[derive(Debug, PartialEq, Eq)]
enum Presented {
    /// Nothing for this layer: no header, or a session token.
    Other,
    Token(String),
    /// A token for the data, but not in the only accepted form.
    Malformed,
}

fn presented(headers: &HeaderMap) -> Presented {
    let values: Vec<&[u8]> = headers.get_all(AUTHORIZATION).iter().map(|v| v.as_bytes()).collect();
    let words = |value: &[u8]| -> Vec<Vec<u8>> {
        let parts = value.split(|b| b.is_ascii_whitespace() || matches!(b, b',' | b'"' | b'='));
        parts.filter(|w| !w.is_empty()).map(<[u8]>::to_vec).collect()
    };
    if !values.iter().flat_map(|v| words(v)).any(|w| w.starts_with(PREFIX.as_bytes())) {
        return Presented::Other;
    }
    let [value] = values[..] else { return Presented::Malformed };
    let parts = std::str::from_utf8(value).ok().and_then(|v| v.split_once(' '));
    match parts {
        Some((scheme, token)) if scheme.eq_ignore_ascii_case("bearer") => {
            Presented::Token(token.trim().to_owned())
        }
        _ => Presented::Malformed,
    }
}

fn unauthorized() -> Response {
    let mut response = service::unauthorized().into_response();
    response.headers_mut().insert(WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
    response
}

/// Checks the token, the route and the allowance, then lets the request through
/// without its secret.
pub async fn gate(State(app): State<Arc<App>>, request: Request, next: Next) -> Response {
    let secret = match presented(request.headers()) {
        Presented::Other => return next.run(request).await,
        Presented::Malformed => return unauthorized(),
        Presented::Token(secret) => secret,
    };
    if let Err(error) = service::check_enabled(&app) {
        return error.into_response();
    }
    let access = match service::recognise(&app, &secret).await {
        Ok(Some(access)) => access,
        Ok(None) => return unauthorized(),
        Err(error) => return error.into_response(),
    };
    let mut response = match serve(&app, &access, request, next).await {
        Ok(response) => response,
        Err(error) => error.into_response(),
    };
    describe(&app, &access, &mut response);
    response
}

async fn serve(
    app: &App,
    access: &DataAccess,
    mut request: Request,
    next: Next,
) -> ApiResult<Response> {
    let route = request.extensions().get::<MatchedPath>().map(|p| p.as_str().to_owned());
    // Unknown paths answer 404 as usual.
    let Some(route) = route else { return Ok(next.run(request).await) };
    let units = match units(request.method().as_str(), &route) {
        Some(units) => units,
        // MCP clients try GET, and only a 405 tells them that there is no stream.
        None if route == MCP => 1,
        None => {
            let text = "API tokens only read public data: see /v1/developers for the list";
            return Err(ApiError::forbidden(text));
        }
    };
    service::spend(app, access, units).await?;
    let _place = service::place(app, access, units).await?;
    // From here on, nothing can write the token anywhere.
    request.headers_mut().remove(AUTHORIZATION);
    request.extensions_mut().insert(access.clone());
    Ok(next.run(request).await)
}

/// What is left, and the terms of the data.
fn describe(app: &App, access: &DataAccess, response: &mut Response) {
    let is_ok = response.status().is_success() || response.status() == StatusCode::NOT_MODIFIED;
    let headers = response.headers_mut();
    if let Some(standing) = service::standing(app, &access.user_id) {
        let per_day = app.config.api_units_per_day;
        headers.insert(MINUTE_LIMIT, app.config.api_units_per_minute.into());
        headers.insert(MINUTE_LEFT, standing.minute_left.into());
        headers.insert(MINUTE_RESET, standing.minute_reset.into());
        headers.insert(DAY_LIMIT, per_day.into());
        headers.insert(DAY_LEFT, per_day.saturating_sub(standing.used_today).into());
        headers.insert(DAY_RESET, service::until_midnight().into());
    }
    // Shared caches must not hand the answer of an account to others.
    if let Some(cache) = headers.get(CACHE_CONTROL).and_then(|v| v.to_str().ok()) {
        let private = cache.replace("public", "private");
        if let Ok(value) = private.parse() {
            headers.insert(CACHE_CONTROL, value);
        }
    }
    if is_ok {
        let (licence, credit) = service::terms(app);
        for (name, text) in [(LICENCE, licence), (ATTRIBUTION, credit)] {
            if let Ok(value) = HeaderValue::from_str(&text) {
                headers.insert(name, value);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_form_is_accepted() {
        let read = |values: &[&str]| {
            let mut headers = HeaderMap::new();
            for value in values {
                headers.append(AUTHORIZATION, value.parse().unwrap());
            }
            presented(&headers)
        };
        let token = |text: &str| Presented::Token(text.to_owned());
        assert_eq!(read(&[]), Presented::Other);
        assert_eq!(read(&["Bearer eyJ0.nvb_.x"]), Presented::Other, "a session token");
        assert_eq!(read(&["Bearer nvb_abc"]), token("nvb_abc"));
        assert_eq!(read(&["bearer  nvb_abc"]), token("nvb_abc"));
        for wrong in [
            &["nvb_abc"][..],
            &["Basic nvb_abc"],
            &["Bearer eyJ0", "Bearer nvb_abc"],
            &["Bearer nvb_abc", "Bearer nvb_abc"],
            &["token=\"nvb_abc\""],
        ] {
            assert_eq!(read(wrong), Presented::Malformed, "{wrong:?}");
        }
        assert_eq!(read(&["Bearer eyJ0, nvb_abc"]), token("eyJ0, nvb_abc"), "refused later");
    }
}
