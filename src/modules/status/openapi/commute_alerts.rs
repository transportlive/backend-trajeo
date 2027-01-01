//! Cancelled departures of the commutes.

use super::Access::User;
use super::{Operation, op};

pub const COMMUTE_ALERTS: [Operation; 5] = [
    op(
        "put",
        "/v1/me/commutes/{id}/alert",
        User,
        "Watch the departure of a commute",
        "",
        "minutesBefore departure quiet showPlaces language",
    ),
    op("delete", "/v1/me/commutes/{id}/alert", User, "Stop watching a commute", "", ""),
    op("get", "/v1/me/commute-alerts", User, "Watched commutes, cancelled departures", "", ""),
    op("get", "/v1/me/commute-alerts/{id}", User, "One cancelled departure", "", ""),
    op("delete", "/v1/me/commute-alerts/{id}", User, "Delete an alert", "", ""),
];
