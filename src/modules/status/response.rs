//! Credits of the open data.

use serde_json::{Value, json};

use crate::modules::carriers::response::Attribution;

/// Every open dataset behind the answers.
pub fn attributions(networks: &[(&str, Attribution)]) -> Value {
    let network = |(id, credit): &(&str, Attribution)| {
        let mut entry = json!(credit);
        entry["id"] = json!(format!("network:{id}"));
        entry
    };
    let addresses = json!({
            "id": "addresses",
            "text": "Adresses : BeSt Address, SPF BOSA et Service public de Wallonie (ICAR), \
                     CC BY 4.0, données modifiées",
            "url": "https://opendata.bosa.be/index.fr.html",
            "license": "CC BY 4.0",
    });
    networks.iter().map(network).chain([addresses]).collect()
}
