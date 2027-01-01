//! Official products and links. The service never sells anything.

use std::collections::HashMap;
use std::path::Path;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

use crate::carriers::model::TicketInfo;
use crate::carriers::{Carrier, Registry};
use crate::core::time::{Day, parse_iso_date};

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

/// The tickets of each carrier.
pub type TicketBook = HashMap<&'static str, Tickets>;

/// Reads what each carrier gives. A file `tickets.json` in the folder of its data
/// replaces it without a new release.
pub fn load(carriers: &Registry, dir: &Path) -> Result<TicketBook> {
    let of = |carrier: &dyn Carrier| -> Result<Tickets> {
        let profile = carrier.profile();
        let path = dir.join(profile.id).join("tickets.json");
        if path.is_file() {
            return Tickets::parse(&std::fs::read_to_string(&path)?)
                .with_context(|| format!("in {}", path.display()));
        }
        match carrier.tickets() {
            TicketInfo::Checked(text) => Tickets::parse(text),
            TicketInfo::Website(website) => Ok(Tickets::website(profile.name, website)),
        }
    };
    carriers.iter().map(|c| Ok((c.profile().id, of(c)?))).collect()
}

impl Tickets {
    /// No price was checked: only the official site.
    fn website(name: &str, website: &str) -> Self {
        Self {
            notice: format!(
                "La vente est assurée par {name}, sur son site officiel. Cette application \
                 indépendante ne vend aucun titre, ne reçoit aucun paiement et ne connaît pas \
                 les prix."
            ),
            purchase: Purchase { website: website.to_owned(), ios: None, android: None },
            products: Vec::new(),
            source: website.to_owned(),
            source_date: String::new(),
        }
    }

    fn parse(text: &str) -> Result<Self> {
        let tickets: Self = serde_json::from_str(text).context("invalid tickets file")?;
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
        let mut tickets = Tickets::parse(include_str!("../../../config/tickets.json")).unwrap();
        tickets.products.retain(|p| p.valid_to.is_none());
        let count = tickets.products.len();
        tickets.products[0].valid_to = Some("2027-01-31".into());
        let day = |d| parse_iso_date(d).unwrap();
        assert_eq!(tickets.on(day("2027-01-31")).products.len(), count);
        assert_eq!(tickets.on(day("2027-02-01")).products.len(), count - 1);
    }

    /// A price of next year alone would pass for the one of today.
    #[test]
    fn every_kind_of_ticket_has_a_price_in_force() {
        let tickets = Tickets::parse(include_str!("../../../config/tickets.json")).unwrap();
        for today in ["2026-12-25", "2027-01-31", "2027-02-01"] {
            let today = parse_iso_date(today).unwrap();
            let on = tickets.on(today);
            let in_force = |start: &str, network: &str| {
                on.products.iter().any(|p| {
                    p.name.starts_with(start)
                        && p.network == network
                        && parse_iso_date(&p.valid_from).unwrap() <= today
                })
            };
            for network in ["Classic", "Express"] {
                for start in ["1 voyage", "6 voyages", "1 jour", "Abonnement 12"] {
                    assert!(in_force(start, network), "{start}, {network}");
                }
            }
            for start in ["Abonnement 65", "Abonnement BIM"] {
                assert!(in_force(start, "Express"), "{start}");
            }
        }
    }

    #[test]
    fn a_file_replaces_the_tickets_of_one_carrier() {
        let (dir, all) = (tempfile::tempdir().unwrap(), Registry::enabled(&[]).unwrap());
        let book = load(&all, dir.path()).unwrap();
        assert_eq!(book.len(), all.iter().count());
        let bare = book.values().filter(|t| t.products.is_empty());
        assert!(bare.clone().count() >= 1, "no price is invented");
        assert!(book.values().all(|t| t.purchase.website.starts_with("https://")));
        let id = all.iter().last().unwrap().profile().id;
        std::fs::create_dir(dir.path().join(id)).unwrap();
        let path = dir.path().join(id).join("tickets.json");
        std::fs::write(&path, include_str!("../../../config/tickets.json")).unwrap();
        assert!(!load(&all, dir.path()).unwrap()[id].products.is_empty());
        std::fs::write(&path, "{}").unwrap();
        assert!(load(&all, dir.path()).is_err());
    }
}
