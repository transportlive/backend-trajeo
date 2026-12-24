//! Official products and links. The service never sells anything.

use std::path::Path;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

use crate::time::{Day, parse_iso_date};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Purchase {
    pub website: String,
    pub ios: Option<String>,
    pub android: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Product {
    pub name: String,
    pub network: String,
    pub price_cents: u32,
    pub valid_from: String,
    pub valid_to: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Tickets {
    pub notice: String,
    pub purchase: Purchase,
    pub products: Vec<Product>,
    pub source: String,
    pub source_date: String,
}

impl Tickets {
    /// The built-in list, or a file that replaces it without a new release.
    pub fn load(path: Option<&Path>) -> Result<Self> {
        let text = match path {
            Some(path) => std::fs::read_to_string(path)
                .with_context(|| format!("cannot read {}", path.display()))?,
            None => include_str!("../config/tickets.json").to_owned(),
        };
        let tickets: Self = serde_json::from_str(&text).context("invalid tickets file")?;
        let links = [
            Some(&tickets.purchase.website),
            tickets.purchase.ios.as_ref(),
            tickets.purchase.android.as_ref(),
        ];
        ensure!(
            links.into_iter().flatten().all(|l| l.starts_with("https://")),
            "ticket links must use https"
        );
        for product in &tickets.products {
            let dates = [Some(&product.valid_from), product.valid_to.as_ref()];
            ensure!(
                dates.into_iter().flatten().all(|d| parse_iso_date(d).is_some()),
                "invalid date for {}",
                product.name
            );
        }
        Ok(tickets)
    }

    /// Without the prices that are over. Future ones keep their start date.
    pub fn on(&self, today: Day) -> Self {
        let mut tickets = self.clone();
        tickets.products.retain(|p| {
            p.valid_to.as_deref().and_then(parse_iso_date).is_none_or(|end| end >= today)
        });
        tickets
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_list_is_valid_and_expires() {
        let mut tickets = Tickets::load(None).unwrap();
        let count = tickets.products.len();
        tickets.products[0].valid_to = Some("2027-01-31".into());
        let day = |d| parse_iso_date(d).unwrap();
        assert_eq!(tickets.on(day("2027-01-31")).products.len(), count);
        assert_eq!(tickets.on(day("2027-02-01")).products.len(), count - 1);
    }
}
