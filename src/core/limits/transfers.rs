//! Bytes of the answers that are being sent. An answer built in memory stays
//! there until its reader has taken it: without a total, some hundreds of slow
//! readers would hold more than the server has.

use std::collections::HashMap;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::{Context, Poll, ready};
use std::time::Duration;

use axum::body::Body;
use bytes::Bytes;
use hyper::body::{Body as HttpBody, Frame, SizeHint};
use tokio::sync::{Notify, Semaphore};

/// One client can take this part of the total.
const SHARES: usize = 4;
/// Answers below this fit in the buffers of the kernel.
pub const SMALL: usize = 64 << 10;
/// Answers that can wait for room together. Each one holds its request.
const WAITING: usize = 128;
/// Handed to the connection at once.
const PIECE: usize = 32 << 10;

#[derive(Default)]
struct Used {
    total: usize,
    clients: HashMap<String, usize>,
}

struct Shared {
    limit: usize,
    used: Mutex<Used>,
    released: Notify,
    waiting: Semaphore,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Used> {
        self.used.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn release(&self, client: &str, bytes: usize) {
        let mut used = self.lock();
        used.total -= bytes;
        if let Some(own) = used.clients.get_mut(client) {
            *own -= bytes;
            if *own == 0 {
                used.clients.remove(client);
            }
        }
        drop(used);
        self.released.notify_waiters();
    }
}

#[derive(Clone)]
pub struct Transfers(Arc<Shared>);

/// Room taken by one answer, given back when it is dropped.
pub struct Place {
    shared: Arc<Shared>,
    client: String,
    bytes: usize,
}

impl Place {
    /// Gives back what the answer does not need after all.
    pub fn shrink(&mut self, bytes: usize) {
        let extra = self.bytes.saturating_sub(bytes);
        self.bytes -= extra;
        self.shared.release(&self.client, extra);
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        self.shared.release(&self.client, self.bytes);
    }
}

impl Transfers {
    pub fn new(limit: usize) -> Self {
        Self(Arc::new(Shared {
            limit,
            used: Mutex::default(),
            released: Notify::new(),
            waiting: Semaphore::new(WAITING),
        }))
    }

    pub fn try_reserve(&self, client: &str, bytes: usize) -> Option<Place> {
        let mut used = self.0.lock();
        let own = used.clients.get(client).copied().unwrap_or(0);
        // An answer larger than a share can still go when its client has no other.
        // One larger than the total never goes: it would keep all the others out
        // until its reader has taken it.
        let limit = self.0.limit;
        if used.total + bytes > limit || own + bytes > (limit / SHARES).max(bytes) {
            return None;
        }
        used.total += bytes;
        *used.clients.entry(client.to_owned()).or_default() += bytes;
        Some(Place { shared: self.0.clone(), client: client.to_owned(), bytes })
    }

    /// Waits until there is room. `None` after `patience`, or when too many
    /// others wait already.
    pub async fn reserve(&self, client: &str, bytes: usize, patience: Duration) -> Option<Place> {
        if let Some(place) = self.try_reserve(client, bytes) {
            return Some(place);
        }
        if bytes > self.0.limit {
            return None;
        }
        let _waiting = self.0.waiting.try_acquire().ok()?;
        let wait = async {
            loop {
                let mut released = std::pin::pin!(self.0.released.notified());
                released.as_mut().enable();
                if let Some(place) = self.try_reserve(client, bytes) {
                    return place;
                }
                released.await;
            }
        };
        tokio::time::timeout(patience, wait).await.ok()
    }

    #[cfg(test)]
    fn total(&self) -> usize {
        self.0.lock().total
    }
}

/// A body that holds its place until the connection has taken all of it. Goes
/// out in copied pieces: the buffers of the connection keep nothing else alive.
pub struct Metered {
    inner: Body,
    rest: Bytes,
    _place: Place,
}

impl Metered {
    pub fn body(inner: Body, place: Place) -> Body {
        Body::new(Self { inner, rest: Bytes::new(), _place: place })
    }
}

impl HttpBody for Metered {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context,
    ) -> Poll<Option<Result<Frame<Bytes>, axum::Error>>> {
        while self.rest.is_empty() {
            match ready!(Pin::new(&mut self.inner).poll_frame(cx)) {
                Some(Ok(frame)) => match frame.into_data() {
                    Ok(data) => self.rest = data,
                    Err(other) => return Poll::Ready(Some(Ok(other))),
                },
                end => return Poll::Ready(end),
            }
        }
        let length = self.rest.len().min(PIECE);
        let piece = Bytes::copy_from_slice(&self.rest.split_to(length));
        Poll::Ready(Some(Ok(Frame::data(piece))))
    }

    fn is_end_stream(&self) -> bool {
        self.rest.is_empty() && self.inner.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        let (inner, rest) = (self.inner.size_hint(), self.rest.len() as u64);
        let mut hint = SizeHint::new();
        hint.set_lower(inner.lower() + rest);
        if let Some(upper) = inner.upper() {
            hint.set_upper(upper + rest);
        }
        hint
    }
}

#[cfg(test)]
mod tests {
    use http_body_util::BodyExt;

    use super::*;

    const TOTAL: usize = 32 << 20;
    const SHARE: usize = TOTAL / SHARES;

    #[tokio::test]
    async fn the_total_and_the_share_are_bounded() {
        let transfers = Transfers::new(TOTAL);
        let part = SHARE / 2;
        let own: Vec<_> = (0..3).filter_map(|_| transfers.try_reserve("a", part)).collect();
        assert_eq!(own.len(), 2, "a client keeps to its share");
        let mut others = Vec::new();
        for client in 0..20 {
            others.extend(transfers.try_reserve(&client.to_string(), SHARE));
        }
        assert_eq!((others.len(), transfers.total()), (3, TOTAL));
        let short = Duration::from_millis(20);
        assert!(transfers.reserve("b", 1, short).await.is_none());
        let waiting = {
            let transfers = transfers.clone();
            tokio::spawn(async move {
                transfers.reserve("b", part, Duration::from_secs(5)).await.is_some()
            })
        };
        tokio::time::sleep(short).await;
        others.pop();
        assert!(waiting.await.unwrap(), "a place that gets free wakes who waits");
        drop((own, others));
        assert_eq!(transfers.total(), 0);
        let too_large = transfers.reserve("c", TOTAL + 1, Duration::from_secs(60));
        assert!(tokio::time::timeout(short, too_large).await.unwrap().is_none(), "at once");
        let mut place = transfers.try_reserve("c", TOTAL).unwrap();
        place.shrink(10);
        assert_eq!(transfers.total(), 10);
    }

    #[tokio::test]
    async fn a_body_arrives_whole_and_frees_its_place() {
        let transfers = Transfers::new(TOTAL);
        let data: Vec<u8> = (0..200_001u32).map(|i| i as u8).collect();
        let place = transfers.try_reserve("a", data.len()).unwrap();
        let mut body = Metered::body(Body::from(data.clone()), place);
        assert_eq!(body.size_hint().exact(), Some(200_001));
        let first = body.frame().await.unwrap().unwrap().into_data().unwrap();
        assert_eq!((first.len(), transfers.total()), (PIECE, data.len()));
        let rest = body.collect().await.unwrap().to_bytes();
        assert!([&first[..], &rest[..]].concat() == data);
        assert_eq!(transfers.total(), 0);
    }
}
