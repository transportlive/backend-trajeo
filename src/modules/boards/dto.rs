//! A board as its owner sends it, and what is accepted in it.

use serde::Deserialize;

use super::model::{Area, Content, MAX_LINES, MAX_STOPS, MAX_WALK, Place, Widget};
use crate::core::circle::{Circle, MAX_RADIUS};
use crate::core::http::extract::{clean_label, distinct};
use crate::core::http::{ApiError, ApiResult};
use crate::core::text::is_deceptive;

const MAX_CARRIERS: usize = 10;
const MAX_KINDS: usize = 4;

#[derive(Deserialize)]
pub struct BoardBody {
    name: String,
    content: Content,
}

impl BoardBody {
    pub fn check(self) -> ApiResult<(String, Content)> {
        if self.name.contains(is_deceptive) {
            return Err(ApiError::bad_request("name holds characters that show nothing"));
        }
        Ok((clean_label(&self.name)?, check(self.content)?))
    }
}

/// Of a board that is not saved yet.
#[derive(Deserialize)]
pub struct PreviewBody {
    content: Content,
}

impl PreviewBody {
    pub fn check(self) -> ApiResult<Content> {
        check(self.content)
    }
}

fn ids(name: &str, list: &[String], most: usize) -> ApiResult<Vec<String>> {
    if list.len() > most {
        return Err(ApiError::bad_request(format!("{name}: at most {most}")));
    }
    Ok(distinct(list))
}

fn area(area: Area, most: f64) -> ApiResult<Area> {
    let name = if area.name.trim().is_empty() { String::new() } else { clean_label(&area.name)? };
    let is_valid = area.radius_meters <= most
        && Circle::new(area.lat, area.lon, area.radius_meters).is_some()
        && !name.contains(is_deceptive);
    is_valid.then_some(Area { name, ..area }).ok_or_else(|| {
        ApiError::bad_request(format!("area: a radius of 100 to {most} metres is expected"))
    })
}

fn check(content: Content) -> ApiResult<Content> {
    Ok(match content {
        Content::Departures { place, route_ids, kinds, theme, language } => Content::Departures {
            place: match place {
                Place::Stops { stop_ids } if stop_ids.is_empty() => {
                    return Err(ApiError::bad_request("stopIds: one stop at least"));
                }
                Place::Stops { stop_ids } => {
                    Place::Stops { stop_ids: ids("stopIds", &stop_ids, MAX_STOPS)? }
                }
                Place::Area(place) => Place::Area(area(place, MAX_WALK)?),
            },
            route_ids: ids("routeIds", &route_ids, MAX_LINES)?,
            kinds: ids("kinds", &kinds, MAX_KINDS)?,
            theme,
            language,
        },
        Content::Watch { carriers, route_ids, stop_ids, area: place, widgets, theme, language } => {
            let has_subject = !(carriers.is_empty()
                && route_ids.is_empty()
                && stop_ids.is_empty()
                && place.is_none());
            if !has_subject {
                return Err(ApiError::bad_request("a carrier, a line, a stop or an area"));
            }
            if widgets.is_empty() || widgets.len() > Widget::COUNT {
                return Err(ApiError::bad_request("widgets: 1 to 7 of them"));
            }
            let mut chosen: Vec<Widget> = Vec::new();
            for widget in widgets {
                if !chosen.contains(&widget) {
                    chosen.push(widget);
                }
            }
            Content::Watch {
                carriers: ids("carriers", &carriers, MAX_CARRIERS)?,
                route_ids: ids("routeIds", &route_ids, MAX_LINES)?,
                stop_ids: ids("stopIds", &stop_ids, MAX_STOPS)?,
                area: place.map(|place| area(place, MAX_RADIUS)).transpose()?,
                widgets: chosen,
                theme,
                language,
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_board_has_a_subject_and_bounds() {
        let check = |content: serde_json::Value| {
            serde_json::from_value::<PreviewBody>(json!({"content": content}))
                .map_err(|_| ())
                .and_then(|body| body.check().map_err(|_| ()))
        };
        let around =
            |radius: f64| json!({"type": "area", "lat": 50.0, "lon": 4.0, "radiusMeters": radius});
        let departures = |place: serde_json::Value| json!({"type": "departures", "place": place});
        assert!(check(departures(json!({"type": "stops", "stopIds": ["a", "a"]}))).is_ok());
        assert!(check(departures(around(1_000.0))).is_ok());
        for bad in [
            departures(json!({"type": "stops", "stopIds": []})),
            departures(json!({"type": "stops", "stopIds": vec!["a"; 9]})),
            departures(around(1_001.0)),
            departures(around(99.0)),
            json!({"type": "watch", "widgets": ["vehicles"]}),
            json!({"type": "watch", "carriers": ["tec"], "widgets": []}),
            json!({"type": "watch", "carriers": ["tec"], "widgets": ["drivers"]}),
            json!({"type": "vehicle", "handle": 1}),
        ] {
            assert!(check(bad.clone()).is_err(), "{bad}");
        }
        let twice = json!({"type": "watch", "carriers": ["tec"], "widgets": ["alerts", "alerts"]});
        let Ok(Content::Watch { widgets, .. }) = check(twice) else { panic!("refused") };
        assert_eq!(widgets, [Widget::Alerts]);
    }
}
