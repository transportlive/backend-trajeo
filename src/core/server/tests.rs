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
