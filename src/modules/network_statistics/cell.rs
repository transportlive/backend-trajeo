//! Counters of a group of trips that can be added up without loss.
//!
//! Delays are counted in fixed classes. Adding the classes of seven days gives
//! exactly the classes of the week, hence its median; averaging seven medians
//! would not. The limits of "on time" are limits of classes, so that share is
//! exact.

use crate::modules::statistics::model::is_on_time;

/// First delay, in seconds, of every class but the first. Written in files:
/// other limits need another format version.
const STARTS: [i32; CLASSES - 1] = [
    -600, -300, -240, -180, -120, -90, -59, -30, 0, 30, 60, 90, 120, 150, 180, 210, 240, 270, 300,
    360, 420, 480, 540, 600, 660, 720, 780, 840, 900, 1_200, 1_500, 1_800, 2_700, 3_600,
];
pub const CLASSES: usize = 35;
/// The classes, then the cancelled trips.
pub const PLANES: usize = CLASSES + 1;
/// Statistics on fewer trips are neither kept nor published.
pub use crate::core::figures::MINIMUM;

pub fn class_of(delay: i32) -> u8 {
    STARTS.partition_point(|start| *start <= delay) as u8
}

/// Middle of a class; its known limit for the two open ones. Seconds.
fn middle(class: usize) -> i32 {
    match class {
        0 => STARTS[0],
        last if last == CLASSES - 1 => STARTS[CLASSES - 2],
        _ => (STARTS[class - 1] + STARTS[class]).div_euclid(2),
    }
}

pub fn is_class_on_time(class: usize) -> bool {
    is_on_time(middle(class))
}

/// 1 to 4: enough to describe single trips, too few for a statistic.
pub fn is_revealing(count: u64) -> bool {
    (1..MINIMUM).contains(&count)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cell {
    /// Measured trips by class of delay.
    pub delays: [u32; CLASSES],
    pub cancelled: u32,
}

impl Default for Cell {
    fn default() -> Self {
        Self { delays: [0; CLASSES], cancelled: 0 }
    }
}

impl Cell {
    /// `None` = cancelled.
    pub fn add(&mut self, class: Option<u8>, count: u32) {
        match class {
            Some(class) => self.delays[usize::from(class)] += count,
            None => self.cancelled += count,
        }
    }

    pub fn merge(&mut self, other: &Self) {
        self.delays.iter_mut().zip(other.delays).for_each(|(sum, count)| *sum += count);
        self.cancelled += other.cancelled;
    }

    /// The classes, then the cancelled trips.
    pub fn plane(&mut self, plane: usize) -> &mut u32 {
        self.delays.get_mut(plane).unwrap_or(&mut self.cancelled)
    }

    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    pub fn measured(&self) -> u64 {
        self.delays.iter().map(|count| u64::from(*count)).sum()
    }

    pub fn on_time(&self) -> u64 {
        let on_time = self.delays.iter().enumerate().filter(|(class, _)| is_class_on_time(*class));
        on_time.map(|(_, count)| u64::from(*count)).sum()
    }

    pub fn on_time_share(&self) -> Option<f64> {
        let measured = self.measured();
        (measured >= MINIMUM).then(|| self.on_time() as f64 / measured as f64)
    }

    /// Of all trips that were measured or cancelled.
    pub fn cancelled_share(&self) -> Option<f64> {
        let trips = self.measured() + u64::from(self.cancelled);
        (trips >= MINIMUM).then(|| f64::from(self.cancelled) / trips as f64)
    }

    /// Smallest delay that this share of the trips does not exceed, in seconds.
    /// `None` when it would be the delay of a single trip.
    pub fn quantile(&self, percent: u64) -> Option<i32> {
        let measured = self.measured();
        if measured < MINIMUM || measured * (100 - percent) < 100 {
            return None;
        }
        let wanted = (measured * percent).div_ceil(100).max(1);
        let mut seen = 0;
        let class = self.delays.iter().position(|count| {
            seen += u64::from(*count);
            seen >= wanted
        });
        class.map(middle)
    }

    fn move_cancelled_to(&mut self, rest: &mut Self) {
        rest.cancelled += std::mem::take(&mut self.cancelled);
    }

    fn move_to(&mut self, rest: &mut Self) {
        rest.merge(&std::mem::take(self));
    }
}

/// Moves what is too small to be kept from the cells into the rest, which has no
/// date or hour.
pub fn gather(cells: &mut [Cell], rest: &mut Cell) {
    for cell in cells {
        if is_revealing(cell.measured()) {
            cell.move_to(rest);
        } else if is_revealing(cell.cancelled.into()) {
            cell.move_cancelled_to(rest);
        }
    }
}

/// Leaves nothing that describes fewer than five measured trips, not even by
/// difference with the total: a rest that is too small takes the smallest cell
/// with it. Trips are erased only when there are fewer than five in all.
pub fn protect(cells: &mut [Cell], rest: &mut Cell) {
    gather(cells, rest);
    while is_revealing(rest.measured()) {
        let measured = cells.iter_mut().filter(|cell| cell.measured() > 0);
        match measured.min_by_key(|cell| cell.measured()) {
            Some(smallest) => smallest.move_to(rest),
            None => rest.delays = [0; CLASSES],
        }
    }
    let alone = rest.measured() == 0 && cells.iter().all(Cell::is_empty);
    if alone && is_revealing(rest.cancelled.into()) {
        rest.cancelled = 0;
    }
}

/// Measured trips, and those on time among them.
pub type Tally = [u32; 2];

/// The same for the hours of a line in a month. What is taken out is not kept:
/// the total of the month tells that it exists.
pub fn protect_hours(hours: &mut [Tally; 24]) {
    let mut taken = 0;
    for hour in hours.iter_mut().filter(|hour| is_revealing(hour[0].into())) {
        taken += u64::from(std::mem::take(hour)[0]);
    }
    while is_revealing(taken) {
        let kept = hours.iter_mut().filter(|hour| hour[0] > 0);
        let Some(smallest) = kept.min_by_key(|hour| hour[0]) else { return };
        taken += u64::from(std::mem::take(smallest)[0]);
    }
}
