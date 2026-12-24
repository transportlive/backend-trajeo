//! Punctuality cells: a route, a stop, an hour of the day, a month.

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PunctualityKey {
    pub month: String,
    pub route_id: String,
    pub stop_id: String,
    pub hour: u8,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Punctuality {
    pub passages: i64,
    pub delay_sum: i64,
    pub on_time: i64,
}
