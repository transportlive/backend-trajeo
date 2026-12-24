//! `/v1/statistics/*`.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};

use super::dto::{LineQuery, NetworkQuery, RankingQuery};
use super::report::Subject;
use super::response::RangeView;
use super::service::{self, Question};
use crate::app::App;
use crate::core::http::ApiResult;
use crate::core::http::extract::{Client, Query};

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/v1/statistics/range", get(range))
        .route("/v1/statistics/network", get(network))
        .route("/v1/statistics/lines", get(ranking))
        .route("/v1/statistics/lines/{id}", get(line))
}

async fn range(State(app): State<Arc<App>>) -> Json<RangeView> {
    Json(service::range(&app))
}

async fn network(
    State(app): State<Arc<App>>,
    client: Client,
    headers: HeaderMap,
    Query(query): Query<NetworkQuery>,
) -> ApiResult<Response> {
    let (period, scope, years) = query.check()?;
    let question = Question::Report { subject: Subject::Network, scope, period, years };
    answer(&app, &client, &headers, question).await
}

async fn line(
    State(app): State<Arc<App>>,
    client: Client,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<LineQuery>,
) -> ApiResult<Response> {
    let (period, scope, years) = query.check()?;
    let question = Question::Report { subject: service::line(&app, &id)?, scope, period, years };
    answer(&app, &client, &headers, question).await
}

async fn ranking(
    State(app): State<Arc<App>>,
    client: Client,
    headers: HeaderMap,
    Query(query): Query<RankingQuery>,
) -> ApiResult<Response> {
    let (period, scope, order, limit) = query.check()?;
    answer(&app, &client, &headers, Question::Ranking { scope, period, order, limit }).await
}

/// Compression marks the tag as weak on the way out: compared without the mark.
fn holds(tags: &str, tag: &str) -> bool {
    let plain = |tag: &str| tag.trim().trim_start_matches("W/").trim_matches('"').to_owned();
    tags.split(',').map(plain).any(|known| known == "*" || known == tag)
}

async fn answer(
    app: &Arc<App>,
    client: &Client,
    headers: &HeaderMap,
    question: Question,
) -> ApiResult<Response> {
    let known = headers.get(header::IF_NONE_MATCH).and_then(|value| value.to_str().ok());
    let is_known = |tag: &str| known.is_some_and(|tags| holds(tags, tag));
    let answer = service::answer(app, client, question, is_known).await?;
    // A month that is over never changes; another year may join the comparison.
    let age = if answer.is_final { 86_400 } else { 600 };
    let validators = [
        (header::ETAG, format!("\"{}\"", answer.tag)),
        (header::CACHE_CONTROL, format!("public, max-age={age}")),
    ];
    Ok(match answer.body {
        None => (StatusCode::NOT_MODIFIED, validators).into_response(),
        Some(body) => {
            let json = [(header::CONTENT_TYPE, "application/json")];
            (validators, json, body.as_ref().clone()).into_response()
        }
    })
}
