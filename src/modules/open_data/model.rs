//! Punctuality cells: a route, a stop, an hour of the day, a month.

/// In the order of the primary key of the table.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PunctualityKey {
    pub month: String,
    pub hour: u8,
    pub route_id: String,
    pub stop_id: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Punctuality {
    pub passages: i64,
    pub delay_sum: i64,
    pub on_time: i64,
}
