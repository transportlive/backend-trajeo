//! Request extractors whose failures follow the error format of the contract.

use std::collections::HashSet;

use axum::extract::rejection::{JsonRejection, QueryRejection};
use axum::extract::{FromRequest, FromRequestParts, Request};
use axum::http::StatusCode;
use axum::http::request::Parts;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::error::{ApiError, ApiResult};
use crate::core::context::Core;
use crate::core::geo::BBox;
use crate::core::limits::rate::Rule;

pub struct Json<T>(pub T);

impl<T: DeserializeOwned, S: Send + Sync> FromRequest<S> for Json<T> {
    type Rejection = ApiError;

    async fn from_request(request: Request, state: &S) -> Result<Self, ApiError> {
        match axum::Json::<T>::from_request(request, state).await {
            Ok(axum::Json(value)) => Ok(Self(value)),
            Err(JsonRejection::BytesRejection(_)) => Err(ApiError::too_large()),
            Err(JsonRejection::MissingJsonContentType(_)) => Err(ApiError::new(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "unsupported_media",
                "expected application/json",
            )),
            // The details can quote the body, which may hold a password.
            Err(_) => Err(ApiError::bad_request("the JSON body does not match the contract")),
        }
    }
}

pub struct Query<T>(pub T);

impl<T: DeserializeOwned, S: Send + Sync> FromRequestParts<S> for Query<T> {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, ApiError> {
        match axum::extract::Query::<T>::from_request_parts(parts, state).await {
            Ok(axum::extract::Query(value)) => Ok(Self(value)),
            Err(QueryRejection::FailedToDeserializeQueryString(_)) | Err(_) => {
                Err(ApiError::bad_request("invalid query parameters"))
            }
        }
    }
}

/// Where the client is, set by the guard middleware. Used as limiter keys.
#[derive(Clone)]
pub struct Client {
    /// IPv4 address or IPv6 /64.
    pub network: String,
    /// The whole /48 for IPv6.
    pub site: String,
}

impl<S: Send + Sync> FromRequestParts<S> for Client {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, ApiError> {
        parts
            .extensions
            .get::<Self>()
            .cloned()
            .ok_or_else(|| ApiError::internal("no client address"))
    }
}

impl Client {
    /// An IPv6 site that holds many networks; an IPv4 address stands alone.
    fn has_site(&self) -> bool {
        self.site != self.network
    }

    /// Takes one request from the allowance of the network, and one from the
    /// wider allowance of its site.
    pub fn check(&self, core: &Core, rule: Rule) -> Result<(), ApiError> {
        core.limiter.check(rule, &self.network).map_err(ApiError::rate_limited)?;
        if self.has_site() {
            core.limiter.check_site(rule, &self.site).map_err(ApiError::rate_limited)?;
        }
        Ok(())
    }

    /// Is something left? Takes nothing.
    pub fn ready(&self, core: &Core, rule: Rule) -> Result<(), ApiError> {
        core.limiter.ready(rule, &self.network).map_err(ApiError::rate_limited)?;
        if self.has_site() {
            core.limiter.ready_site(rule, &self.site).map_err(ApiError::rate_limited)?;
        }
        Ok(())
    }

    /// Takes something after the fact; a negative cost gives it back.
    pub fn charge(&self, core: &Core, rule: Rule, cost: f64) {
        core.limiter.charge(rule, &self.network, cost);
        if self.has_site() {
            core.limiter.charge_site(rule, &self.site, cost);
        }
    }
}

/// Random identifier of an installation, chosen by the app. It proves nothing.
pub struct DeviceId(pub Option<String>);

impl<S: Send + Sync> FromRequestParts<S> for DeviceId {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, ApiError> {
        let id = parts.headers.get(super::DEVICE_ID).and_then(|v| v.to_str().ok());
        let plausible = |id: &&str| {
            (16..=64).contains(&id.len())
                && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        };
        Ok(Self(id.filter(plausible).map(str::to_owned)))
    }
}

pub fn parse_bbox(text: Option<&str>) -> Result<Option<BBox>, ApiError> {
    text.map(|t| {
        BBox::parse(t).ok_or_else(|| ApiError::bad_request("bbox must be west,south,east,north"))
    })
    .transpose()
}

/// Comma separated ids; at most 50.
pub fn parse_ids(text: Option<&str>) -> Result<Vec<String>, ApiError> {
    let ids: Vec<String> = text
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .collect();
    if ids.len() > 50 { Err(ApiError::bad_request("at most 50 ids")) } else { Ok(ids) }
}

/// Cursors are offsets. They are opaque for clients.
pub fn parse_cursor(cursor: Option<&str>) -> Result<u32, ApiError> {
    cursor
        .filter(|c| !c.is_empty())
        .map_or(Ok(0), |c| c.parse().map_err(|_| ApiError::bad_request("invalid cursor")))
}

#[derive(Clone, Copy, Deserialize, Serialize)]
pub struct Position {
    pub lat: f64,
    pub lon: f64,
}

impl Position {
    pub fn check(self) -> ApiResult<Self> {
        let valid = (-90.0..=90.0).contains(&self.lat) && (-180.0..=180.0).contains(&self.lon);
        if valid { Ok(self) } else { Err(ApiError::bad_request("invalid coordinates")) }
    }
}

pub fn clock_text(minute: Option<u16>) -> Option<String> {
    minute.map(|m| format!("{:02}:{:02}", m / 60, m % 60))
}

pub fn parse_clock(text: Option<&str>) -> ApiResult<Option<u16>> {
    let parse = |text: &str| -> Option<u16> {
        let (hours, minutes) = text.split_once(':')?;
        let two_digits = |t: &str| t.len() == 2 && t.bytes().all(|b| b.is_ascii_digit());
        if !two_digits(hours) || !two_digits(minutes) {
            return None;
        }
        let (hours, minutes): (u16, u16) = (hours.parse().ok()?, minutes.parse().ok()?);
        (hours < 24 && minutes < 60).then_some(hours * 60 + minutes)
    };
    match text {
        None => Ok(None),
        Some(text) => {
            parse(text).map(Some).ok_or_else(|| ApiError::bad_request("times are written HH:MM"))
        }
    }
}

/// The name that a user gives to something of theirs.
pub fn clean_label(text: &str) -> ApiResult<String> {
    let name = text.trim();
    let valid = (1..=60).contains(&name.chars().count()) && !name.chars().any(char::is_control);
    valid
        .then(|| name.to_owned())
        .ok_or_else(|| ApiError::bad_request("name must have 1 to 60 characters"))
}

/// Days of the week from their bits: 1 = Monday, bit 0.
pub fn week_days(bits: u8) -> Vec<u8> {
    (1..=7).filter(|day| bits >> (day - 1) & 1 == 1).collect()
}

/// Distinct ids, for lists that come from a client.
pub fn distinct(ids: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    ids.iter().filter(|id| seen.insert(id.as_str())).cloned().collect()
}

/// Part of a list: where to start, and how many.
#[derive(Deserialize)]
pub struct Page {
    cursor: Option<String>,
    limit: Option<u32>,
}

impl Page {
    pub fn check(&self) -> ApiResult<(u32, u32)> {
        page_bounds(self.cursor.as_deref(), self.limit)
    }
}

/// Offset and limit.
pub fn page_bounds(cursor: Option<&str>, limit: Option<u32>) -> ApiResult<(u32, u32)> {
    Ok((parse_cursor(cursor)?, limit.unwrap_or(30).clamp(1, 100)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_times() {
        assert_eq!(parse_clock(Some("07:30")).unwrap(), Some(450));
        assert_eq!(clock_text(Some(450)).as_deref(), Some("07:30"));
        for bad in ["24:00", "7:30", "07:60", "0730", "+1:00"] {
            assert!(parse_clock(Some(bad)).is_err(), "{bad}");
        }
    }
}
