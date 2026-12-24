//! Structured data (schema.org). Only what the page also shows.

use serde_json::{Value, json};

use crate::modules::pages::content::Fixed;
use crate::modules::pages::facts::place::PlaceFacts;
use crate::modules::pages::model::{APP_NAME, DataFile, Language, Link};

/// The addresses are absolute: `site` is the origin, without a final slash.
pub fn trail(site: &str, trail: &[Link]) -> Value {
    let items = trail.iter().enumerate().map(|(at, link)| {
        json!({
            "@type": "ListItem",
            "position": at + 1,
            "name": link.text,
            "item": format!("{site}{}", link.path),
        })
    });
    json!({
        "@context": "https://schema.org",
        "@type": "BreadcrumbList",
        "itemListElement": items.collect::<Vec<_>>(),
    })
}

/// The type for a stop served by these kinds of vehicles.
fn place_type(kinds: &[&str]) -> &'static str {
    match kinds {
        _ if kinds.contains(&"train") => "TrainStation",
        _ if kinds.contains(&"metro") => "SubwayStation",
        _ if kinds.contains(&"bus") => "BusStop",
        // There is no type for a tram stop.
        _ => "CivicStructure",
    }
}

pub fn place(f: &PlaceFacts, url: &str) -> Value {
    let mut value = json!({
        "@context": "https://schema.org",
        "@type": place_type(&f.kinds),
        "name": f.name,
        "url": url,
        "geo": {"@type": "GeoCoordinates", "latitude": f.lat, "longitude": f.lon},
    });
    if !f.other_names.is_empty() {
        value["alternateName"] = json!(f.other_names);
    }
    value
}

/// One dataset with a file for each month. `api` serves the files.
pub fn datasets(l: Language, api: &str, page: &Fixed, files: &[DataFile]) -> Value {
    let file = |d: &DataFile| {
        json!({
            "@type": "DataDownload",
            "name": d.period,
            "encodingFormat": "text/csv",
            "contentUrl": format!("{api}{}", d.url),
        })
    };
    json!({
        "@context": "https://schema.org",
        "@type": "Dataset",
        "name": page.title(l),
        "description": page.field(l, "description"),
        "inLanguage": l.code(),
        "license": "https://creativecommons.org/licenses/by/4.0/",
        "isAccessibleForFree": true,
        "creator": {"@type": "Organization", "name": APP_NAME},
        "distribution": files.iter().map(file).collect::<Vec<_>>(),
    })
}

/// The app itself, on the first page of each language.
pub fn application(site: &str, page: &str, description: &str) -> Value {
    json!({
        "@context": "https://schema.org",
        "@type": "WebApplication",
        "name": APP_NAME,
        "url": format!("{site}/"),
        "mainEntityOfPage": format!("{site}{page}"),
        "description": description,
        "applicationCategory": "TravelApplication",
        "operatingSystem": "Web",
        // The app, whatever the language of the page.
        "inLanguage": "fr",
        "isAccessibleForFree": true,
        "publisher": {
            "@type": "Organization",
            "name": APP_NAME,
            "url": format!("{site}/"),
            "logo": format!("{site}/icon-512.png"),
        },
    })
}
