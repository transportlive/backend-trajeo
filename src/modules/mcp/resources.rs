//! Documents that an agent can read: the carriers, and the terms of the data.

use serde_json::{Value, json};

use super::model::Fault;
use crate::app::App;
use crate::modules::carriers::service::{credits, list};

const CARRIERS: &str = "navibee://carriers";
const LICENCE: &str = "navibee://licence";

/// Address, name and description.
pub const LIST: &[(&str, &str, &str)] = &[
    (CARRIERS, "Carriers", "Carriers in service: ids, regions, kinds of vehicles, capabilities"),
    (LICENCE, "Licence", "Licence of the data and the credit to show with it"),
];

pub fn read(app: &App, uri: &str) -> Result<Value, Fault> {
    match uri {
        CARRIERS => {
            let view = |carrier| {
                let carrier = serde_json::to_value(carrier).unwrap_or_default();
                let mut kept = json!({});
                for field in ["id", "name", "region", "kinds", "website", "capabilities"] {
                    kept[field] = carrier[field].clone();
                }
                kept
            };
            Ok(json!({"carriers": list(app).into_iter().map(view).collect::<Vec<_>>()}))
        }
        LICENCE => Ok(json!({
            "sources": credits(app).into_iter().map(|(id, credit)| json!({
                "carrier": id,
                "credit": credit.text,
                "licence": credit.license,
                "url": credit.url,
            })).collect::<Vec<_>>(),
            "howToCite": "Show the credit of each carrier whose data is used, with its date, \
                and say that the data was modified: delays, estimated positions, journeys and \
                statistics are computed by Navibee.",
            "addresses": "Adresses : BeSt Address, SPF BOSA et Service public de Wallonie \
                (ICAR), CC BY 4.0, données modifiées",
        })),
        _ => Err(Fault::parameters("unknown resource: see resources/list")),
    }
}
