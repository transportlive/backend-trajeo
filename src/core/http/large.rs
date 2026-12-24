//! Room for the answers in flight; see `transfers`. Two layers around the
//! compression: inside, the size of the answer is known; outside, it is seen
//! until its last byte has gone.

use std::io::Read;
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::header::CONTENT_ENCODING;
use axum::middleware::Next;
use axum::response::{IntoResponse, IntoResponseParts, Response};
use bytes::Bytes;
use hyper::body::Body as _;

use super::PATIENCE;
use super::error::{ApiError, ApiResult};
use super::extract::Client;
use crate::core::context::Core;
use crate::core::limits::transfers::{Metered, Place, SMALL};

/// Memory of the compressor of one answer.
const COMPRESSOR: usize = 300 << 10;

/// Read from the disk at once.
const PIECE: usize = 64 << 10;
/// Room of a download, whatever the size of the file: a piece being read, one
/// being sent, and the compressor for the few clients that need another one.
pub const DOWNLOAD: usize = 2 * PIECE + COMPRESSOR;

/// Bytes of an answer before its compression, and whether it was compressed
/// already: the same bytes for everyone, without a compressor of its own.
#[derive(Clone, Copy, Default)]
struct Size {
    bytes: usize,
    is_packed: bool,
}

#[derive(Clone)]
struct Taken(Arc<Mutex<Option<Place>>>);

/// Waits for the room of a large answer.
async fn reserve(core: &Core, client: &Client, bytes: usize) -> ApiResult<Place> {
    core.transfers.reserve(&client.site, bytes, PATIENCE).await.ok_or_else(ApiError::busy)
}

/// Leaves the room to the answer, once its size is known.
fn with_place(mut response: Response, mut place: Place, size: usize) -> Response {
    place.shrink(size + COMPRESSOR);
    response.extensions_mut().insert(Taken(Arc::new(Mutex::new(Some(place)))));
    response
}

pub async fn measure(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    let size = response.body().size_hint().lower() as usize;
    let is_packed = response.headers().contains_key(CONTENT_ENCODING);
    response.extensions_mut().insert(Size { bytes: size, is_packed });
    response
}

/// Room for an answer that is already built. It may wait, but what waits is
/// bounded too.
async fn place_for(core: &Core, client: &Client, bytes: usize) -> Option<Place> {
    if let Some(place) = core.transfers.try_reserve(&client.site, bytes) {
        return Some(place);
    }
    let _waiting = core.queue.try_reserve(&client.site, bytes)?;
    core.transfers.reserve(&client.site, bytes, PATIENCE).await
}

pub async fn meter(
    State(core): State<Arc<Core>>,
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
            let Size { bytes: size, is_packed } =
                response.extensions().get().copied().unwrap_or_default();
            let compressed = !is_packed && response.headers().contains_key(CONTENT_ENCODING);
            let bytes =
                if size >= SMALL { size } else { 0 } + if compressed { COMPRESSOR } else { 0 };
            if bytes == 0 {
                return response;
            }
            match place_for(&core, &client, bytes).await {
                Some(place) => place,
                None => return ApiError::busy().into_response(),
            }
        }
    };
    response.map(|body| Metered::body(body, place))
}

/// Takes the room of a large answer before building it: what waits then costs
/// nothing. `bytes` is the most it can hold.
pub async fn send<W>(
    core: &Core,
    client: &Client,
    bytes: usize,
    headers: impl IntoResponseParts,
    work: W,
) -> ApiResult<Response>
where
    W: FnOnce() -> anyhow::Result<Bytes> + Send + 'static,
{
    let place = reserve(core, client, bytes).await?;
    let body = core.bulk_slots.run(work).await?.map_err(ApiError::internal)?;
    let size = body.len();
    Ok(with_place((headers, body).into_response(), place, size))
}

/// Sends a file while it is read. Its place does not depend on its size.
pub async fn stream(
    core: &Core,
    client: &Client,
    headers: impl IntoResponseParts,
    source: impl Read + Send + 'static,
) -> ApiResult<Response> {
    let place = core.downloads.reserve(&client.site, DOWNLOAD, PATIENCE).await;
    let place = place.ok_or_else(ApiError::busy)?;
    let pieces = futures_util::stream::try_unfold(source, async |mut source| {
        // On a thread of its own: a disk can be slow.
        tokio::task::spawn_blocking(move || {
            let mut piece = Vec::with_capacity(PIECE);
            (&mut source).take(PIECE as u64).read_to_end(&mut piece)?;
            Ok::<_, std::io::Error>((!piece.is_empty()).then(|| (Bytes::from(piece), source)))
        })
        .await
        .map_err(std::io::Error::other)?
    });
    let mut response = (headers, Body::from_stream(pieces)).into_response();
    response.extensions_mut().insert(Taken(Arc::new(Mutex::new(Some(place)))));
    Ok(response)
}
