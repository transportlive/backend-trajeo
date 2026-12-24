//! The service clock. In replay mode it lives at the time of the recording and
//! loops; accounts and tokens always use the real time.

use std::time::Instant;

pub fn real_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

#[derive(Clone, Copy, Debug)]
pub enum Clock {
    Real,
    /// Loops over `length` seconds from `first`.
    Loop {
        started: Instant,
        first: i64,
        length: i64,
    },
    /// Stopped, for the tests.
    Fixed(i64),
}

impl Clock {
    pub fn looping(first: i64, length: i64) -> Self {
        Self::Loop { started: Instant::now(), first, length: length.max(1) }
    }

    pub fn now(&self) -> i64 {
        match self {
            Self::Real => real_now(),
            Self::Loop { started, first, length } => {
                first + started.elapsed().as_secs() as i64 % length
            }
            Self::Fixed(time) => *time,
        }
    }
}

pub fn unix(time: std::time::SystemTime) -> i64 {
    time.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}
