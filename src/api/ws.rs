//! Live socket. Each client keeps only the handles it was last sent; frames are
//! built from the newest state, so a slow client skips refreshes instead of
//! building up a queue.

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use axum::extract::State;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade, close_code};
use axum::response::Response;
use bytes::Bytes;
use serde::Deserialize;
use tokio::time::{Instant, MissedTickBehavior, interval, sleep_until, timeout};

use super::error::{ApiError, ApiResult};
use super::extract::Client;
use super::vehicles::route_set;
use crate::app::App;
use crate::geo::BBox;
use crate::live::engine::LiveState;
use crate::live::frame::{FrameKind, Record, encode_frame};
use crate::ratelimit::Rule;

const PING_EVERY: Duration = Duration::from_secs(30);
/// Phones that vanish without closing are dropped after this silence.
const SILENCE_LIMIT: Duration = Duration::from_secs(90);
const SEND_LIMIT: Duration = Duration::from_secs(10);
const MAX_MESSAGE: usize = 4 * 1024;
/// Sockets of an IPv6 /48, compared with those of a /64.
const SITE_FACTOR: usize = 4;
/// Snapshots answered at once, then per second. Someone who pans the map without
/// pause causes about two; beyond that, only the last area is answered.
const SNAPSHOTS: (f64, f64) = (10.0, 2.0);
/// Messages of any kind, pings included. Beyond that the socket is closed.
const MESSAGES: (f64, f64) = (60.0, 10.0);

/// Allowance of one socket.
struct Allowance {
    left: f64,
    at: Instant,
    limits: (f64, f64),
}

impl Allowance {
    fn new(limits: (f64, f64)) -> Self {
        Self { left: limits.0, at: Instant::now(), limits }
    }

    /// Takes one, or tells how long to wait.
    fn take(&mut self) -> Result<(), Duration> {
        let (burst, rate) = self.limits;
        let now = Instant::now();
        self.left = (self.left + (now - self.at).as_secs_f64() * rate).min(burst);
        self.at = now;
        if self.left < 1.0 {
            return Err(Duration::from_secs_f64((1.0 - self.left) / rate));
        }
        self.left -= 1.0;
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum Request {
    Subscribe {
        bbox: Option<[f64; 4]>,
        #[serde(default)]
        routes: Option<Vec<String>>,
    },
}

/// Counts the socket for as long as it lives.
struct Seat {
    app: Arc<App>,
    client: Client,
}

impl Seat {
    fn take(app: &Arc<App>, client: &Client) -> ApiResult<Self> {
        if !app.sockets_per_ip.enter(&client.network, app.config.max_sockets_per_ip) {
            return Err(ApiError::rate_limited(60));
        }
        let per_site = app.config.max_sockets_per_ip * SITE_FACTOR;
        if client.site != client.network && !app.sockets_per_ip.enter(&client.site, per_site) {
            app.sockets_per_ip.leave(&client.network);
            return Err(ApiError::rate_limited(60));
        }
        let seat = Self { app: app.clone(), client: client.clone() };
        if app.sockets.fetch_add(1, Ordering::Relaxed) >= app.config.max_sockets {
            return Err(ApiError::unavailable("too many live connections"));
        }
        Ok(seat)
    }
}

impl Drop for Seat {
    fn drop(&mut self) {
        self.app.sockets.fetch_sub(1, Ordering::Relaxed);
        self.app.sockets_per_ip.leave(&self.client.network);
        if self.client.site != self.client.network {
            self.app.sockets_per_ip.leave(&self.client.site);
        }
    }
}

pub async fn live(
    State(app): State<Arc<App>>,
    client: Client,
    upgrade: WebSocketUpgrade,
) -> ApiResult<Response> {
    let seat = Seat::take(&app, &client)?;
    // The default buffers hold 128 KiB per connection, allocated at once.
    Ok(upgrade
        .read_buffer_size(4 * 1024)
        .write_buffer_size(0)
        .max_message_size(MAX_MESSAGE)
        .max_frame_size(MAX_MESSAGE)
        .on_upgrade(move |socket| serve(socket, seat)))
}

struct Subscription {
    bbox: Option<BBox>,
    /// `None` = every route.
    routes: Option<HashSet<u32>>,
    /// Handles the client currently shows, sorted.
    shown: Vec<u32>,
    generation: u64,
    version: String,
}

/// Every accepted position is inside this box.
const EVERYWHERE: [f64; 4] = [1.5, 48.0, 8.0, 53.0];

impl Subscription {
    fn new(request: &Request, state: &LiveState) -> Option<Self> {
        let Request::Subscribe { bbox, routes } = request;
        let bbox = match bbox {
            Some(values) => Some(BBox::new(*values)?),
            None => None,
        };
        let routes = routes.as_deref().unwrap_or_default();
        if routes.len() > 50 {
            return None;
        }
        let covers_all = bbox.is_none_or(|b| {
            b.contains(EVERYWHERE[1], EVERYWHERE[0]) && b.contains(EVERYWHERE[3], EVERYWHERE[2])
        });
        Some(Self {
            bbox: bbox.filter(|_| !covers_all),
            routes: route_set(&state.timetable, routes),
            shown: Vec::new(),
            generation: 0,
            version: state.timetable.version.clone(),
        })
    }

    /// Next frame for this client, computed from what it already has.
    fn frame(&mut self, state: &LiveState, kind: FrameKind) -> Bytes {
        let everything = self.bbox.is_none() && self.routes.is_none();
        let previous = std::mem::replace(&mut self.generation, state.generation);
        let mut shown = Vec::with_capacity(self.shown.len() + 8);
        let mut records: Vec<&Record> = Vec::new();
        for (vehicle, record) in state.vehicles.iter().zip(&state.records) {
            let visible = everything
                || (self.bbox.is_none_or(|b| b.contains(vehicle.lat(), vehicle.lon()))
                    && self.routes.as_ref().is_none_or(|r| r.contains(&vehicle.route)));
            if !visible {
                continue;
            }
            shown.push(vehicle.handle);
            let is_new = || self.shown.binary_search(&vehicle.handle).is_err();
            if kind == FrameKind::Snapshot || vehicle.changed > previous || is_new() {
                records.push(record);
            }
        }
        let old = std::mem::replace(&mut self.shown, shown);
        // Whole network and no refresh missed: the frame made once for all.
        if everything && kind == FrameKind::Snapshot {
            return state.full_snapshot.clone();
        }
        if everything && previous + 1 == state.generation {
            return state.full_delta.clone();
        }
        let removed: Vec<u32> = match kind {
            FrameKind::Snapshot => Vec::new(),
            FrameKind::Delta => {
                old.into_iter().filter(|h| self.shown.binary_search(h).is_err()).collect()
            }
        };
        encode_frame(kind, state.feed_time, records.into_iter(), &removed)
    }
}

async fn close(mut socket: WebSocket, code: u16, reason: &'static str) {
    let frame = CloseFrame { code, reason: reason.into() };
    let _ = timeout(SEND_LIMIT, socket.send(Message::Close(Some(frame)))).await;
}

async fn serve(mut socket: WebSocket, seat: Seat) {
    let app = seat.app.clone();
    let mut refreshed = app.refreshed.subscribe();
    let mut subscription: Option<Subscription> = None;
    let mut pings = interval(PING_EVERY);
    pings.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut heard = Instant::now();
    let mut messages = Allowance::new(MESSAGES);
    let mut snapshots = Allowance::new(SNAPSHOTS);
    // Area asked for and not answered yet, with the time of the next attempt.
    let mut wanted: Option<(Request, Instant)> = None;

    loop {
        let next_snapshot = wanted.as_ref().map(|(_, at)| *at);
        let message = tokio::select! {
            incoming = socket.recv() => {
                let Some(Ok(message)) = incoming else { return };
                heard = Instant::now();
                if messages.take().is_err() {
                    return close(socket, close_code::POLICY, "too many messages").await;
                }
                let text = match message {
                    Message::Text(text) => text,
                    Message::Close(_) => return,
                    Message::Binary(_) => return close(socket, close_code::UNSUPPORTED, "text only").await,
                    _ => continue,
                };
                let request = serde_json::from_str::<Request>(&text).ok();
                let Some(request) = request.filter(|r| Subscription::new(r, &app.state()).is_some())
                else {
                    return close(socket, close_code::POLICY, "invalid subscribe message").await;
                };
                // Replaces an area that was still waiting: nobody looks at it.
                wanted = Some((request, next_snapshot.unwrap_or(heard)));
                continue;
            }
            () = sleep_until(next_snapshot.unwrap_or(heard)), if next_snapshot.is_some() => {
                let Some((request, at)) = &mut wanted else { continue };
                let network = &seat.client.network;
                let shared = app.limiter.ready(Rule::Snapshot, network).map_err(Duration::from_secs);
                if let Err(wait) = shared.and_then(|()| snapshots.take()) {
                    *at = Instant::now() + wait;
                    continue;
                }
                refreshed.mark_unchanged();
                let state = app.state();
                let new = Subscription::new(request, &state);
                wanted = None;
                let Some(mut new) = new else { continue };
                let frame = new.frame(&state, FrameKind::Snapshot);
                app.limiter.charge(Rule::Snapshot, network, frame.len() as f64);
                subscription = Some(new);
                Message::Binary(frame)
            }
            changed = refreshed.changed() => {
                if changed.is_err() {
                    return close(socket, close_code::RESTART, "server stopping").await;
                }
                let Some(subscription) = &mut subscription else { continue };
                let state = app.state();
                if state.timetable.version != subscription.version {
                    // Route indexes changed: the app must read the routes again.
                    return close(socket, close_code::RESTART, "new timetable").await;
                }
                if state.generation == subscription.generation {
                    continue;
                }
                Message::Binary(subscription.frame(&state, FrameKind::Delta))
            }
            _ = pings.tick() => {
                if heard.elapsed() > SILENCE_LIMIT {
                    return;
                }
                Message::Ping(Bytes::new())
            }
        };
        if !matches!(timeout(SEND_LIMIT, socket.send(message)).await, Ok(Ok(()))) {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::feed::parse::RawVehicle;
    use crate::geo::Point5;
    use crate::live::engine::Engine;
    use crate::testing::{DAY, line_timetable};

    fn vehicle(trip: &str, lon: f64) -> RawVehicle {
        RawVehicle {
            trip_id: trip.into(),
            route_id: "R1".into(),
            day: DAY,
            point: Point5::from_degrees(50.0, lon),
            bearing: None,
            speed_kmh: Some(30),
            sequence: None,
            stopped: false,
            time: 1_000,
        }
    }

    fn counts(frame: &Bytes) -> (u8, u8, u8) {
        (frame[1], frame[2], frame[4])
    }

    fn subscribe(json: &str, state: &LiveState) -> Option<Subscription> {
        Subscription::new(&serde_json::from_str(json).ok()?, state)
    }

    #[test]
    fn area_changes_and_missed_refreshes() {
        let mut engine = Engine::new(Arc::new(line_timetable()), Arc::default());
        engine.set_vehicles(1_000, vec![vehicle("1-A", 4.005), vehicle("2-A", 4.025)]);
        let state = engine.refresh(1_000);
        let mut west =
            subscribe(r#"{"type":"subscribe","bbox":[4.0,49.9,4.01,50.1]}"#, &state).unwrap();
        assert_eq!(counts(&west.frame(&state, FrameKind::Snapshot)), (0, 1, 0));

        // The second bus enters without the client seeing the refresh.
        engine.set_vehicles(1_000, vec![vehicle("1-A", 4.005), vehicle("2-A", 4.008)]);
        engine.refresh(1_000);
        let state = engine.refresh(1_000);
        assert_eq!(counts(&west.frame(&state, FrameKind::Delta)), (1, 1, 0));

        // The first one leaves the area but not the network.
        engine.set_vehicles(1_000, vec![vehicle("1-A", 4.02), vehicle("2-A", 4.008)]);
        let state = engine.refresh(1_000);
        assert_eq!(counts(&west.frame(&state, FrameKind::Delta)), (1, 0, 1));
    }

    #[test]
    fn allowance() {
        let mut allowance = Allowance::new((2.0, 0.5));
        assert!(allowance.take().is_ok() && allowance.take().is_ok());
        let wait = allowance.take().unwrap_err();
        assert!(wait > Duration::from_millis(1_900) && wait <= Duration::from_secs(2));
    }

    #[test]
    fn whole_network_shares_the_same_bytes() {
        let mut engine = Engine::new(Arc::new(line_timetable()), Arc::default());
        engine.set_vehicles(1_000, vec![vehicle("1-A", 4.005)]);
        let state = engine.refresh(1_000);
        let mut all = subscribe(r#"{"type":"subscribe","bbox":[0,40,10,60]}"#, &state).unwrap();
        assert_eq!(all.frame(&state, FrameKind::Snapshot).as_ptr(), state.full_snapshot.as_ptr());
        let state = engine.refresh(1_000);
        assert_eq!(all.frame(&state, FrameKind::Delta).as_ptr(), state.full_delta.as_ptr());
    }

    #[test]
    fn route_filter_and_invalid_requests() {
        let mut engine = Engine::new(Arc::new(line_timetable()), Arc::default());
        engine.set_vehicles(1_000, vec![vehicle("1-A", 4.005), vehicle("3-A", 4.02)]);
        let state = engine.refresh(1_000);
        let mut one = subscribe(r#"{"type":"subscribe","routes":["R2"]}"#, &state).unwrap();
        assert_eq!(counts(&one.frame(&state, FrameKind::Snapshot)), (0, 1, 0));
        let mut none = subscribe(r#"{"type":"subscribe","routes":["unknown"]}"#, &state).unwrap();
        assert_eq!(counts(&none.frame(&state, FrameKind::Snapshot)), (0, 0, 0));
        assert!(subscribe(r#"{"type":"subscribe","bbox":[5,50,4,51]}"#, &state).is_none());
        assert!(subscribe(r#"{"type":"other"}"#, &state).is_none());
    }
}
