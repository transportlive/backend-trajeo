//! What happens when the memory of the container fills up.
//!
//! Large answers have a budget; see `transfers`. The small ones do not, nor do
//! the buffers of the kernel, which count as memory of the container: ten
//! thousand clients that ask and never read hold hundreds of megabytes. Being
//! killed would cut everyone off, so the connections that leave data unread are
//! reset first, and above a second threshold no new one is accepted.

use std::collections::HashMap;
use std::fs::{self, File};
use std::os::fd::AsFd;
use std::os::unix::fs::FileExt;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::thread;
use std::time::{Duration, Instant};

use rustix::ioctl::{Getter, Opcode, ioctl};
use socket2::SockRef;
use tokio::net::TcpStream;
use tracing::warn;

use super::pace::{Pace, Turn};
use crate::core::sync::lock;

/// Part of the memory in use, 0 to 1, without the files that can be dropped.
pub type Gauge = Arc<dyn Fn() -> f64 + Send + Sync>;

/// Above this, connections that leave data unread are reset.
const HIGH: f64 = 0.65;
/// Above this, sooner, and new connections are refused.
const FULL: f64 = 0.75;
/// How long data may wait at these two levels.
const PATIENCE: Duration = Duration::from_secs(2);
/// The same for what is left when a connection is closed, at any level.
const PATIENCE_AT_THE_END: Duration = Duration::from_secs(30);
/// Connections closed with something left to send. Beyond, it is lost.
const MAX_LEAVING: usize = 4_096;
const PATIENCE_WHEN_FULL: Duration = Duration::from_millis(200);
const PERIOD: Duration = Duration::from_millis(50);
/// The same with little memory in use and few clients. Looking twenty times a
/// second, day and night, took a third of the processor time of an idle server.
const CALM_PERIOD: Duration = Duration::from_millis(250);
const CALM: f64 = 0.4;
const FEW: usize = 64;

const GROUP: &str = "/sys/fs/cgroup";
/// `TIOCOUTQ`: bytes that the other side has not acknowledged.
const UNSENT: Opcode = 0x5411;

/// None without a memory limit: there is then nothing to compare with.
pub fn container_gauge() -> Option<Gauge> {
    let limit = fs::read_to_string(format!("{GROUP}/memory.max")).ok()?;
    let limit = limit.trim().parse::<u64>().ok()? as f64;
    // Kept open: each read from the start gives the present value.
    let current = File::open(format!("{GROUP}/memory.current")).ok()?;
    let current = move || -> Option<u64> {
        let mut text = [0; 24];
        let length = current.read_at(&mut text, 0).ok()?;
        std::str::from_utf8(&text[..length]).ok()?.trim().parse().ok()
    };
    Some(Arc::new(move || {
        let used = current().unwrap_or(0) as f64 / limit;
        if used < HIGH {
            return used;
        }
        // The kernel gives these back by itself.
        let details = fs::read_to_string(format!("{GROUP}/memory.stat")).unwrap_or_default();
        let files = details.lines().filter_map(|line| line.split_once(' '));
        let files = files.filter(|(name, _)| ["active_file", "inactive_file"].contains(name));
        used - files.filter_map(|(_, bytes)| bytes.parse::<f64>().ok()).sum::<f64>() / limit
    }))
}

#[expect(unsafe_code, reason = "no safe wrapper gives the bytes left to send")]
fn has_unsent(stream: &TcpStream) -> bool {
    // SAFETY: `TIOCOUTQ` writes one C int, which `Getter` provides.
    let unsent = unsafe { ioctl(stream.as_fd(), Getter::<UNSENT, i32>::new()) };
    unsent.is_ok_and(|bytes| bytes > 0)
}

/// In either direction.
fn has_unread(stream: &TcpStream) -> bool {
    has_unsent(stream) || rustix::io::ioctl_fionread(stream.as_fd()).is_ok_and(|n| n > 0)
}

/// The kernel drops the connection and its data at once, although the task that
/// will close it may wait for its turn. This wakes it.
fn reset(stream: &TcpStream) {
    forget_unsent(stream);
    let _ = rustix::net::connect_unspec(stream.as_fd());
}

/// Closing it then drops what the kernel holds, instead of sending it.
pub fn forget_unsent(stream: &TcpStream) {
    let _ = SockRef::from(stream).set_linger(Some(Duration::ZERO));
}

/// The open connections, and those that are closed but not empty yet: left to
/// the kernel, nobody could reset them.
#[derive(Default)]
pub struct Connections {
    open: Mutex<HashMap<u64, Weak<TcpStream>>>,
    leaving: Mutex<HashMap<u64, (Arc<TcpStream>, Instant)>>,
    next: AtomicU64,
    /// 0 calm, 1 high, 2 full.
    level: AtomicU64,
    /// Someone empties `leaving`.
    is_watched: AtomicBool,
    pace: Pace,
}

impl Connections {
    pub fn enter(&self, stream: &Arc<TcpStream>) -> u64 {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        lock(&self.open).insert(id, Arc::downgrade(stream));
        id
    }

    pub fn leave(&self, id: u64, stream: &Arc<TcpStream>) {
        lock(&self.open).remove(&id);
        if self.is_watched.load(Ordering::Relaxed) && has_unsent(stream) {
            let mut leaving = lock(&self.leaving);
            if leaving.len() < MAX_LEAVING {
                let _ = SockRef::from(&**stream).shutdown(std::net::Shutdown::Write);
                leaving.insert(id, (stream.clone(), Instant::now()));
            } else {
                forget_unsent(stream);
            }
        }
    }

    /// Waits until one more live frame may leave.
    pub async fn turn(&self) -> Turn<'_> {
        self.pace.turn(self.level.load(Ordering::Relaxed) as usize).await
    }

    pub fn is_full(&self) -> bool {
        self.level.load(Ordering::Relaxed) > 1
    }

    /// Resets the connections whose data has waited too long. `waiting` holds
    /// since when, from one call to the next.
    fn sweep(&self, waiting: &mut HashMap<u64, Instant>, patience: Duration) -> usize {
        let open: Vec<_> =
            lock(&self.open).iter().map(|(id, stream)| (*id, stream.clone())).collect();
        let (now, mut still, mut dropped) = (Instant::now(), HashMap::new(), 0);
        for (id, stream) in open {
            let Some(stream) = stream.upgrade().filter(|s| has_unread(s)) else { continue };
            let since = waiting.get(&id).copied().unwrap_or(now);
            if now - since < patience {
                still.insert(id, since);
                continue;
            }
            reset(&stream);
            dropped += 1;
        }
        *waiting = still;
        dropped
    }

    /// Lets go of those that are empty, or too slow.
    fn see_off(&self, patience: Duration) {
        lock(&self.leaving).retain(|_, (stream, since)| {
            let is_late = since.elapsed() >= patience;
            if is_late {
                reset(stream);
            }
            !is_late && has_unsent(stream)
        });
    }

    /// On a thread of its own: the workers of the server are busy precisely when
    /// this matters. Ends with the server.
    pub fn watch(self: &Arc<Self>, gauge: Gauge) {
        let open = Arc::downgrade(self);
        let run = move || Self::run(&open, &gauge);
        match thread::Builder::new().name("memory".to_owned()).spawn(run) {
            Ok(_) => self.is_watched.store(true, Ordering::Relaxed),
            Err(error) => warn!(%error, "the memory is not watched"),
        }
    }

    fn run(open: &Weak<Self>, gauge: &Gauge) {
        let mut waiting = HashMap::new();
        let (mut dropped, mut warned) = (0, None::<Instant>);
        let mut period = PERIOD;
        loop {
            thread::sleep(period);
            let used = gauge();
            let Some(open) = open.upgrade() else { return };
            let is_calm = used < CALM && lock(&open.open).len() < FEW;
            period = if is_calm { CALM_PERIOD } else { PERIOD };
            let (level, patience) = match used {
                _ if used < HIGH => (0, PATIENCE),
                _ if used < FULL => (1, PATIENCE),
                _ => (2, PATIENCE_WHEN_FULL),
            };
            open.level.store(level, Ordering::Relaxed);
            open.see_off(if level == 0 { PATIENCE_AT_THE_END } else { patience });
            if level == 0 {
                waiting = HashMap::new();
                continue;
            }
            dropped += open.sweep(&mut waiting, patience);
            if warned.is_none_or(|at| at.elapsed() > Duration::from_secs(60)) {
                warned = Some(Instant::now());
                warn!(used, dropped, "memory is short: connections that do not read are reset");
                dropped = 0;
            }
        }
    }
}
