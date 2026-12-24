//! Request extractors whose failures follow the error format of the contract.

use std::sync::Arc;

use axum::extract::rejection::{JsonRejection, QueryRejection};
use axum::extract::{FromRequest, FromRequestParts, Request};
use axum::http::StatusCode;
use axum::http::header::AUTHORIZATION;
use axum::http::request::Parts;
use serde::de::DeserializeOwned;

use super::error::ApiError;
use crate::app::App;
use crate::geo::BBox;
use crate::ratelimit::Rule;
use crate::store::User;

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
    pub fn check(&self, app: &App, rule: Rule) -> Result<(), ApiError> {
        app.limiter.check(rule, &self.network).map_err(ApiError::rate_limited)?;
        if self.has_site() {
            app.limiter.check_site(rule, &self.site).map_err(ApiError::rate_limited)?;
        }
        Ok(())
    }

    /// Is something left? Takes nothing.
    pub fn ready(&self, app: &App, rule: Rule) -> Result<(), ApiError> {
        app.limiter.ready(rule, &self.network).map_err(ApiError::rate_limited)?;
        if self.has_site() {
            app.limiter.ready_site(rule, &self.site).map_err(ApiError::rate_limited)?;
        }
        Ok(())
    }

    /// Takes something after the fact; a negative cost gives it back.
    pub fn charge(&self, app: &App, rule: Rule, cost: f64) {
        app.limiter.charge(rule, &self.network, cost);
        if self.has_site() {
            app.limiter.charge_site(rule, &self.site, cost);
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

/// The signed-in user, read from the database with the session: a deleted
/// account, a removed role, a sign-out or a new password take effect at once,
/// before the access token expires.
pub struct Auth(pub User);

impl FromRequestParts<Arc<App>> for Auth {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, app: &Arc<App>) -> Result<Self, ApiError> {
        let claims = parts
            .headers
            .get(AUTHORIZATION)
            .and_then(|v| v.to_str().ok()?.strip_prefix("Bearer "))
            .and_then(|token| app.tokens.verify(token))
            .ok_or_else(ApiError::unauthorized)?;
        let now = crate::clock::real_now();
        app.store(move |s| s.session_user(&claims.sub, &claims.sid, now))
            .await?
            .map(Self)
            .ok_or_else(ApiError::unauthorized)
    }
}

/// `None` without a token. An invalid token is still an error.
pub struct MaybeAuth(pub Option<User>);

impl FromRequestParts<Arc<App>> for MaybeAuth {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, app: &Arc<App>) -> Result<Self, ApiError> {
        if parts.headers.contains_key(AUTHORIZATION) {
            Auth::from_request_parts(parts, app).await.map(|a| Self(Some(a.0)))
        } else {
            Ok(Self(None))
        }
    }
}

pub struct Moderator(pub User);

impl FromRequestParts<Arc<App>> for Moderator {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, app: &Arc<App>) -> Result<Self, ApiError> {
        let Auth(user) = Auth::from_request_parts(parts, app).await?;
        if user.moderator { Ok(Self(user)) } else { Err(ApiError::forbidden("moderators only")) }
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
