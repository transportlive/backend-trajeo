//! HTTP/1 server with the limits that `axum::serve` does not offer: time to
//! send the headers, number of connections, and time without write progress.

use std::convert::Infallible;
use std::future::Future;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, ready};
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::response::IntoResponse;
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::{TokioIo, TokioTimer};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::{Instant, Sleep, sleep};
use tower::ServiceExt;
use tracing::warn;

use crate::api::ApiError;
use crate::config::Config;
use crate::pressure::{Connections, Gauge, container_gauge, forget_unsent};
use crate::ratelimit::SocketCount;

/// Connections that have not received a first byte yet, or for `STARTING_TIME`.
/// A new one costs several times what it does once it is idle; the others wait
/// in the queue of the kernel. At worst a thousand start each second.
const STARTING: usize = 512;
const STARTING_TIME: Duration = Duration::from_millis(500);
/// Requests between their head and the head of their answer, all in all. Normal
/// ones take a few milliseconds: fewer than a hundred are there together.
const HANDLED: usize = 1_024;

/// Largest request head. The app sends less than 2 KB.
const HEAD_BYTES: usize = 16 * 1024;
/// The kernel doubles it. A reader that stalls holds this much, not megabytes.
const SEND_BUFFER: usize = 64 * 1024;
/// The same for a client that sends what nobody reads yet.
const RECEIVE_BUFFER: usize = 128 * 1024;

#[derive(Clone)]
pub struct Limits {
    /// Open connections, sockets included.
    pub connections: usize,
    /// The same for one address, unless it is a proxy.
    pub per_address: usize,
    /// Time to receive a whole request head; also how long a connection may
    /// stay idle between two requests.
    pub head_timeout: Duration,
    /// Time that a reader may be late, all in all; see `Guarded`.
    pub write_timeout: Duration,
    /// Bytes per second below which a reader gets later and later.
    pub minimum_rate: f64,
    pub is_proxy: Arc<dyn Fn(IpAddr) -> bool + Send + Sync>,
    /// See `pressure`.
    pub memory: Option<Gauge>,
}

impl Limits {
    pub fn new(config: &Config) -> Self {
        let proxies = config.clone();
        Self {
            connections: config.max_sockets + 1_000,
            per_address: config.max_sockets_per_ip + 100,
            head_timeout: Duration::from_secs(15),
            write_timeout: Duration::from_secs(30),
            minimum_rate: 16.0 * 1_024.0,
            is_proxy: Arc::new(move |peer| {
                proxies.trusted_proxies > 0 && proxies.is_trusted_proxy(peer)
            }),
            memory: container_gauge(),
        }
    }
}

/// Fails when the other side stops reading, or reads too slowly.
///
/// Time spent waiting for the reader adds up. What it takes gives some back, as
/// much as it would last at the minimum rate, and so does time without anything
/// to send. A reader above this rate is never late; one that takes a byte now
/// and then has 30 seconds, like one that takes nothing.
struct Guarded {
    stream: Arc<TcpStream>,
    open: Arc<Connections>,
    id: u64,
    limit: Duration,
    rate: f64,
    /// Seconds, and when they were last counted.
    late: f64,
    counted: Instant,
    /// Given back at the first byte sent.
    starting: Arc<Mutex<Option<OwnedSemaphorePermit>>>,
    /// Set only while a write is blocked.
    stalled: Option<Pin<Box<Sleep>>>,
}

impl Guarded {
    fn new(
        stream: TcpStream,
        open: Arc<Connections>,
        starting: Arc<Mutex<Option<OwnedSemaphorePermit>>>,
        limits: &Limits,
    ) -> Self {
        let stream = Arc::new(stream);
        Self {
            id: open.enter(&stream),
            stream,
            open,
            starting,
            limit: limits.write_timeout,
            rate: limits.minimum_rate,
            late: 0.0,
            counted: Instant::now(),
            stalled: None,
        }
    }

    /// Counts the time since the last call.
    fn count(&mut self) {
        let now = Instant::now();
        let passed = (now - self.counted).as_secs_f64();
        self.counted = now;
        self.late += if self.stalled.is_some() { passed } else { -passed };
        self.late = self.late.max(0.0);
    }

    /// `write` gives the number of bytes taken.
    fn watch(
        &mut self,
        cx: &mut Context,
        write: impl Fn(&TcpStream) -> io::Result<usize>,
    ) -> Poll<io::Result<usize>> {
        self.count();
        if let Poll::Ready(result) =
            when_ready(|| self.stream.poll_write_ready(cx), || write(&self.stream))
        {
            self.stalled = None;
            let taken = result.as_ref().map_or(0, |n| *n);
            release(&self.starting);
            self.late = (self.late - taken as f64 / self.rate).max(0.0);
            return Poll::Ready(result);
        }
        let left = self.limit.saturating_sub(Duration::from_secs_f64(self.late));
        ready!(self.stalled.get_or_insert_with(|| Box::pin(sleep(left))).as_mut().poll(cx));
        // Reset, not closed: the kernel would keep what is left for this reader.
        forget_unsent(&self.stream);
        Poll::Ready(Err(io::ErrorKind::TimedOut.into()))
    }
}

impl Drop for Guarded {
    fn drop(&mut self) {
        self.open.leave(self.id, &self.stream);
    }
}

/// The stream is shared with `Connections`, so it is used without `AsyncRead`
/// and `AsyncWrite`, which want it for themselves.
fn when_ready<T>(
    mut poll: impl FnMut() -> Poll<io::Result<()>>,
    mut act: impl FnMut() -> io::Result<T>,
) -> Poll<io::Result<T>> {
    loop {
        ready!(poll())?;
        match act() {
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
            result => return Poll::Ready(result),
        }
    }
}

impl AsyncRead for Guarded {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context,
        buffer: &mut ReadBuf,
    ) -> Poll<io::Result<()>> {
        let read = || self.stream.try_read_buf(buffer).map(|_| ());
        when_ready(|| self.stream.poll_read_ready(cx), read)
    }
}

impl AsyncWrite for Guarded {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        self.watch(cx, |stream| stream.try_write(bytes))
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context,
        bytes: &[io::IoSlice],
    ) -> Poll<io::Result<usize>> {
        self.watch(cx, |stream| stream.try_write_vectored(bytes))
    }

    fn is_write_vectored(&self) -> bool {
        true
    }

    /// Nothing is kept here.
    fn poll_flush(self: Pin<&mut Self>, _: &mut Context) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context) -> Poll<io::Result<()>> {
        Poll::Ready(socket2::SockRef::from(&*self.stream).shutdown(std::net::Shutdown::Write))
    }
}

fn release(starting: &Mutex<Option<OwnedSemaphorePermit>>) {
    starting.lock().unwrap_or_else(|e| e.into_inner()).take();
}

/// Counts a connection for as long as it lives.
struct Entry {
    counts: Arc<SocketCount>,
    address: String,
}

impl Drop for Entry {
    fn drop(&mut self) {
        self.counts.leave(&self.address);
    }
}

/// Serves until `stop` resolves, then lets the requests in progress finish.
pub async fn serve(
    listener: TcpListener,
    router: Router,
    limits: Limits,
    stop: impl Future<Output = ()>,
) {
    let places = Arc::new(Semaphore::new(limits.connections));
    let counts = Arc::new(SocketCount::default());
    let open = Arc::new(Connections::default());
    if let Some(gauge) = limits.memory.clone() {
        open.watch(gauge);
    }
    let (closing, _) = tokio::sync::watch::channel(());
    let mut builder = http1::Builder::new();
    builder
        .timer(TokioTimer::new())
        .header_read_timeout(limits.head_timeout)
        .max_buf_size(HEAD_BYTES);
    let (starting, handled) =
        (Arc::new(Semaphore::new(STARTING)), Arc::new(Semaphore::new(HANDLED)));
    let mut warned: Option<Instant> = None;
    tokio::pin!(stop);
    loop {
        let start = tokio::select! {
            () = &mut stop => break,
            start = starting.clone().acquire_owned() => {
                start.expect("this semaphore is never closed")
            }
        };
        let (stream, peer) = tokio::select! {
            () = &mut stop => break,
            accepted = listener.accept() => match accepted {
                Ok(accepted) => accepted,
                Err(error) => {
                    // No file descriptor left, or a client that already left.
                    warn!(%error, "connection not accepted");
                    sleep(Duration::from_millis(50)).await;
                    continue;
                }
            },
        };
        if open.is_full() {
            forget_unsent(&stream);
            continue;
        }
        let address = crate::ratelimit::network(peer.ip());
        let limit =
            if (limits.is_proxy)(peer.ip()) { limits.connections } else { limits.per_address };
        // Closed at once: waiting would let a few clients stop everyone else.
        let Ok(place) = places.clone().try_acquire_owned() else {
            if warned.is_none_or(|at| at.elapsed() > Duration::from_secs(60)) {
                warned = Some(Instant::now());
                warn!(limit = limits.connections, "connection refused: too many are open");
            }
            continue;
        };
        if !counts.enter(&address, limit) {
            continue;
        }
        let entry = Entry { counts: counts.clone(), address };
        let _ = stream.set_nodelay(true);
        let socket = socket2::SockRef::from(&stream);
        let _ = socket.set_send_buffer_size(SEND_BUFFER);
        let _ = socket.set_recv_buffer_size(RECEIVE_BUFFER);
        // Also for what is left once the connection is closed.
        let _ = socket.set_tcp_user_timeout(Some(limits.write_timeout));
        let start = Arc::new(Mutex::new(Some(start)));
        let stream = Guarded::new(stream, open.clone(), start.clone(), &limits);
        let (router, handled) = (router.clone(), handled.clone());
        let service = service_fn(move |request: hyper::Request<Incoming>| {
            let (router, handled) = (router.clone(), handled.clone());
            async move {
                let Ok(_handled) = handled.try_acquire() else {
                    return Ok(ApiError::busy().into_response());
                };
                let mut request = request.map(Body::new);
                request.extensions_mut().insert(ConnectInfo::<SocketAddr>(peer));
                Ok::<_, Infallible>(router.oneshot(request).await.unwrap_or_else(|e| match e {}))
            }
        });
        let connection = builder.serve_connection(TokioIo::new(stream), service).with_upgrades();
        let mut closed = closing.subscribe();
        tokio::spawn(async move {
            tokio::pin!(connection);
            // Broken connections and timeouts are the client's business.
            let started = tokio::select! {
                _ = connection.as_mut() => true,
                () = sleep(STARTING_TIME) => false,
            };
            release(&start);
            if started {
                drop((closed, entry, place));
                return;
            }
            tokio::select! {
                _ = connection.as_mut() => {}
                _ = closed.changed() => {
                    connection.as_mut().graceful_shutdown();
                    let _ = connection.await;
                }
            }
            drop(closed);
            drop((entry, place));
        });
    }
    drop(listener);
    closing.send_replace(());
    // Resolves once every connection is over.
    closing.closed().await;
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;

    use axum::routing::get;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use super::*;

    fn limits() -> Limits {
        Limits {
            connections: 40,
            per_address: 30,
            head_timeout: Duration::from_millis(300),
            write_timeout: Duration::from_millis(300),
            minimum_rate: 10e6,
            is_proxy: Arc::new(|_| false),
            memory: None,
        }
    }

    async fn start(limits: Limits) -> (SocketAddr, tokio::sync::oneshot::Sender<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let big = || async { vec![b'x'; 20_000_000] };
        let router = Router::new().route("/", get(|| async { "hello" })).route("/big", get(big));
        let (stop, stopped) = tokio::sync::oneshot::channel();
        tokio::spawn(serve(listener, router, limits, async { _ = stopped.await }));
        (address, stop)
    }

    async fn ask(address: SocketAddr) -> String {
        let mut stream = TcpStream::connect(address).await.unwrap();
        let _ = stream.write_all(b"GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").await;
        let mut answer = String::new();
        let _ = stream.read_to_string(&mut answer).await;
        answer
    }

    #[tokio::test]
    async fn unfinished_requests_are_closed_and_capped() {
        let (address, _stop) = start(limits()).await;
        let mut slow = Vec::new();
        for _ in 0..30 {
            let mut stream = TcpStream::connect(address).await.unwrap();
            stream.write_all(b"GET / HTTP/1.1\r\nHost: x\r\nX-").await.unwrap();
            slow.push(stream);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(ask(address).await, "", "this address already has its share");
        for mut stream in slow {
            let mut rest = Vec::new();
            let read = stream.read_to_end(&mut rest);
            assert!(tokio::time::timeout(Duration::from_secs(2), read).await.is_ok());
        }
        assert!(ask(address).await.ends_with("hello"));
    }

    #[tokio::test]
    async fn a_reader_that_stalls_is_dropped() {
        let one = Limits { per_address: 1, ..limits() };
        let (address, _stop) = start(one).await;
        let mut stalled = TcpStream::connect(address).await.unwrap();
        stalled.write_all(b"GET /big HTTP/1.1\r\nHost: x\r\n\r\n").await.unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(ask(address).await, "");
        tokio::time::sleep(Duration::from_millis(600)).await;
        assert!(ask(address).await.ends_with("hello"), "its place is free again");
    }

    /// N2: a few bytes now and then are not enough to keep an answer in memory.
    #[tokio::test]
    async fn a_reader_that_crawls_is_dropped() {
        let (address, _stop) = start(limits()).await;
        // Bytes taken every 10 ms, for at most four seconds.
        let read = async |piece: usize, window: usize| {
            let mut stream = TcpStream::connect(address).await.unwrap();
            socket2::SockRef::from(&stream).set_recv_buffer_size(window).unwrap();
            stream
                .write_all(b"GET /big HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
                .await
                .unwrap();
            let (mut buffer, mut total) = (vec![0; piece], 0);
            for _ in 0..400 {
                match stream.read(&mut buffer).await {
                    Ok(0) | Err(_) => return (true, total),
                    Ok(length) => total += length,
                }
                sleep(Duration::from_millis(10)).await;
            }
            (false, total)
        };
        let (closed, total) = read(10_000, 16 << 10).await;
        assert!(closed && total < 4_000_000, "1 MB/s, when 10 are required: {closed} {total}");
        let (_, total) = read(4_000_000, 4 << 20).await;
        assert!(total > 20_000_000, "fast enough: {total}");
    }

    /// N2 again: ten thousand small answers that nobody reads fill the memory
    /// as well as a few large ones.
    #[tokio::test]
    async fn unread_answers_are_dropped_when_memory_is_short() {
        let used = Arc::new(std::sync::atomic::AtomicU64::new(50));
        let gauge = used.clone();
        let memory: Gauge = Arc::new(move || gauge.load(Ordering::Relaxed) as f64 / 100.0);
        let patient = Limits {
            head_timeout: Duration::from_secs(20),
            write_timeout: Duration::from_secs(20),
            memory: Some(memory),
            ..limits()
        };
        let (address, _stop) = start(patient).await;
        let request = b"GET /big HTTP/1.1\r\nHost: x\r\n\r\n";
        let mut idle = TcpStream::connect(address).await.unwrap();
        let mut unread = TcpStream::connect(address).await.unwrap();
        unread.write_all(request).await.unwrap();
        sleep(Duration::from_millis(500)).await;
        used.store(70, Ordering::Relaxed);
        sleep(Duration::from_millis(500)).await;
        assert!(ask(address).await.ends_with("hello"), "new clients are still served");
        sleep(Duration::from_millis(2_200)).await;
        let mut rest = Vec::new();
        let end = tokio::time::timeout(Duration::from_secs(1), unread.read_to_end(&mut rest)).await;
        assert!(end.expect("closed").is_err(), "reset, not closed");
        used.store(90, Ordering::Relaxed);
        sleep(Duration::from_millis(300)).await;
        assert_eq!(ask(address).await, "");
        used.store(50, Ordering::Relaxed);
        sleep(Duration::from_millis(300)).await;
        assert!(ask(address).await.ends_with("hello"));
        idle.write_all(b"GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").await.unwrap();
        let mut answer = String::new();
        idle.read_to_string(&mut answer).await.unwrap();
        assert!(answer.ends_with("hello"), "who leaves nothing unread keeps his place");
    }

    #[tokio::test]
    async fn stops_although_a_connection_is_idle() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let router = Router::new().route("/", get(|| async { "hello" }));
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let slow = Limits { head_timeout: Duration::from_secs(60), ..limits() };
        let server = tokio::spawn(serve(listener, router, slow, async { _ = stopped.await }));
        let mut idle = TcpStream::connect(address).await.unwrap();
        idle.write_all(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n").await.unwrap();
        let mut first = [0; 15];
        idle.read_exact(&mut first).await.unwrap();
        stop.send(()).unwrap();
        tokio::time::timeout(Duration::from_secs(2), server).await.unwrap().unwrap();
    }
}
