//! Room for the answers in flight; see `transfers`. Two layers around the
//! compression: inside, the size of the answer is known; outside, it is seen
//! until its last byte has gone.

use std::sync::{Arc, Mutex};

use axum::extract::{Request, State};
use axum::http::header::CONTENT_ENCODING;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use hyper::body::Body as _;

use super::error::{ApiError, ApiResult};
use super::extract::Client;
use super::zones::PATIENCE;
use crate::app::App;
use crate::transfers::{Metered, Place, SMALL};

/// Memory of the compressor of one answer.
const COMPRESSOR: usize = 300 << 10;

/// Bytes of an answer before its compression.
#[derive(Clone, Copy)]
struct Size(usize);

#[derive(Clone)]
struct Taken(Arc<Mutex<Option<Place>>>);

/// Waits for the room of a large answer.
pub async fn reserve(app: &App, client: &Client, bytes: usize) -> ApiResult<Place> {
    app.transfers.reserve(&client.site, bytes, PATIENCE).await.ok_or_else(ApiError::busy)
}

/// Leaves the room to the answer, once its size is known.
pub fn with_place(mut response: Response, mut place: Place, size: usize) -> Response {
    place.shrink(size + COMPRESSOR);
    response.extensions_mut().insert(Taken(Arc::new(Mutex::new(Some(place)))));
    response
}

pub async fn measure(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    let size = response.body().size_hint().lower() as usize;
    response.extensions_mut().insert(Size(size));
    response
}

/// Room for an answer that is already built. It may wait, but what waits is
/// bounded too.
async fn place_for(app: &App, client: &Client, bytes: usize) -> Option<Place> {
    if let Some(place) = app.transfers.try_reserve(&client.site, bytes) {
        return Some(place);
    }
    let _waiting = app.queue.try_reserve(&client.site, bytes)?;
    app.transfers.reserve(&client.site, bytes, PATIENCE).await
}

pub async fn meter(
    State(app): State<Arc<App>>,
    client: Client,
    request: Request,
    next: Next,
) -> Response {
    let mut response = next.run(request).await;
    let taken = response.extensions_mut().remove::<Taken>();
    let taken = taken.and_then(|t| t.0.lock().unwrap_or_else(|e| e.into_inner()).take());
    let place = match taken {
        Some(place) => place,
        None => {
            let size = response.extensions().get::<Size>().map_or(0, |s| s.0);
            let compressed = response.headers().contains_key(CONTENT_ENCODING);
            let bytes =
                if size >= SMALL { size } else { 0 } + if compressed { COMPRESSOR } else { 0 };
            if bytes == 0 {
                return response;
            }
            match place_for(&app, &client, bytes).await {
                Some(place) => place,
                None => return ApiError::busy().into_response(),
            }
        }
    };
    response.map(|body| Metered::body(body, place))
}
