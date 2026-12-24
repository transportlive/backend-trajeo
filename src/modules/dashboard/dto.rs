//! The list of widgets to save, and the period of the figures.

use std::collections::HashSet;

use serde::Deserialize;

use super::model::Widget;
use crate::core::http::{ApiError, ApiResult};

const MAX_WIDGETS: usize = 12;

/// Whose data an id designates is checked when it is read, not here.
fn check(widget: &Widget) -> ApiResult<()> {
    let short = |text: &str| (1..=100).contains(&text.len()) && !text.chars().any(char::is_control);
    let expected = widget.kind.param();
    let valid = short(&widget.id)
        && widget.params.keys().map(String::as_str).eq(expected)
        && widget.params.values().all(|v| short(v));
    valid.then_some(()).ok_or_else(|| {
        ApiError::bad_request(match expected {
            Some(name) => format!("this widget needs an id and one parameter, {name}"),
            None => "this widget needs an id and no parameter".to_owned(),
        })
    })
}

#[derive(Deserialize)]
pub struct DashboardBody {
    widgets: Vec<Widget>,
}

impl DashboardBody {
    pub fn check(self) -> ApiResult<Vec<Widget>> {
        if self.widgets.len() > MAX_WIDGETS {
            return Err(ApiError::quota("at most 12 widgets"));
        }
        self.widgets.iter().try_for_each(check)?;
        let ids: HashSet<&str> = self.widgets.iter().map(|w| w.id.as_str()).collect();
        if ids.len() != self.widgets.len() {
            return Err(ApiError::bad_request("widget ids must be different"));
        }
        Ok(self.widgets)
    }
}

#[derive(Deserialize)]
pub struct Params {
    period: Option<String>,
}

impl Params {
    /// Days of the period.
    pub fn days(&self) -> ApiResult<i32> {
        match self.period.as_deref() {
            Some("7d") => Ok(7),
            Some("30d") => Ok(30),
            Some("12m") => Ok(365),
            _ => Err(ApiError::bad_request("period must be 7d, 30d or 12m")),
        }
    }
}
