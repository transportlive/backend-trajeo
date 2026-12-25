//! Who is asking: extractors for the handlers of every module.

use std::sync::Arc;

use axum::extract::FromRequestParts;
use axum::http::header::AUTHORIZATION;
use axum::http::request::Parts;

use super::model::{Kind, User};
use crate::app::App;
use crate::core::clock::real_now;
use crate::core::http::ApiError;

/// The signed-in user, read from the database with the session: a deleted
/// account, a removed role, a sign-out or a new password take effect at once,
/// before the access token expires.
pub struct Auth(pub User);

impl FromRequestParts<Arc<App>> for Auth {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, app: &Arc<App>) -> Result<Self, ApiError> {
        AuthSession::from_request_parts(parts, app).await.map(|asked| Self(asked.user))
    }
}

/// The same, for what belongs to the session and leaves with it.
pub struct AuthSession {
    pub user: User,
    pub session: String,
}

impl FromRequestParts<Arc<App>> for AuthSession {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, app: &Arc<App>) -> Result<Self, ApiError> {
        let claims = parts
            .headers
            .get(AUTHORIZATION)
            .and_then(|v| v.to_str().ok()?.strip_prefix("Bearer "))
            .and_then(|token| app.tokens.verify(token))
            .ok_or_else(ApiError::unauthorized)?;
        let now = real_now();
        let session = claims.sid.clone();
        let user = app.store(move |s| s.session_user(&claims.sub, &claims.sid, now)).await?;
        user.map(|user| Self { user, session }).ok_or_else(ApiError::unauthorized)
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

/// Manages the accounts.
pub struct Admin(pub User);

impl FromRequestParts<Arc<App>> for Admin {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, app: &Arc<App>) -> Result<Self, ApiError> {
        let Auth(user) = Auth::from_request_parts(parts, app).await?;
        if user.kind == Kind::Admin {
            Ok(Self(user))
        } else {
            Err(ApiError::forbidden("admins only"))
        }
    }
}

/// A merchant or an administration: the kinds that have boards.
pub struct BoardOwner(pub User);

impl FromRequestParts<Arc<App>> for BoardOwner {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, app: &Arc<App>) -> Result<Self, ApiError> {
        let Auth(user) = Auth::from_request_parts(parts, app).await?;
        match user.kind {
            Kind::Merchant | Kind::Administration => Ok(Self(user)),
            Kind::User | Kind::Admin => {
                Err(ApiError::forbidden("merchants and administrations only"))
            }
        }
    }
}
