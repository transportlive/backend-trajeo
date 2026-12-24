//! The pages written by hand, in `content/<language>/`. A page begins with its
//! title, short name, description and day of update; `{{names}}` are replaced by
//! figures and lists that come from the carriers in service.

use crate::carriers::model::Profile;
use crate::core::time::{Day, parse_iso_date};

use super::escape::Esc;
use super::facts::carrier::CarrierFacts;
use super::model::{APP_NAME, DataFile, Document, Language, Link};
use super::towns::TOWNS;
use super::views::{self, enumeration, number, time};

/// Path of the MCP server in the API, once there is one.
const MCP: Option<&str> = Some("/v1/mcp");

pub struct Fixed {
    /// In French, Dutch and English; empty for the first page.
    slugs: [&'static str; 3],
    texts: [&'static str; 3],
}

macro_rules! page {
    ($file:literal, $slugs:expr) => {
        Fixed {
            slugs: $slugs,
            texts: [
                include_str!(concat!("content/fr/", $file, ".html")),
                include_str!(concat!("content/nl/", $file, ".html")),
                include_str!(concat!("content/en/", $file, ".html")),
            ],
        }
    };
}

pub static PAGES: [Fixed; 7] = [
    page!("home", ["", "", ""]),
    page!("planner", ["itineraire", "routeplanner", "journey-planner"]),
    page!("realtime", ["temps-reel", "realtime", "real-time"]),
    page!("statistics", ["statistiques", "statistieken", "statistics"]),
    page!("open-data", ["open-data", "open-data", "open-data"]),
    page!("api", ["api", "api", "api"]),
    page!("help", ["aide", "help", "help"]),
];

/// The pages about the data, for `llms.txt`.
pub const DATA_PAGES: [usize; 3] = [2, 4, 5];

impl Fixed {
    pub fn path(&self, l: Language) -> String {
        let [fr, nl, en] = self.slugs;
        format!("/{}/{}", l.code(), l.of(fr, nl, en))
    }

    fn text(&self, l: Language) -> &'static str {
        let [fr, nl, en] = self.texts;
        l.of(fr, nl, en)
    }

    pub fn field(&self, l: Language, name: &str) -> &'static str {
        let head = self.text(l).split("\n---\n").next().unwrap_or_default();
        head.lines()
            .find_map(|line| line.strip_prefix(name)?.strip_prefix(": "))
            .unwrap_or_default()
    }

    pub fn link(&self, l: Language) -> Link {
        Link::new(self.field(l, "short"), self.path(l))
    }

    pub fn updated(&self, l: Language) -> Option<Day> {
        parse_iso_date(self.field(l, "updated"))
    }

    pub fn title(&self, l: Language) -> &'static str {
        self.field(l, "title")
    }
}

pub fn find(l: Language, slug: &str) -> Option<&'static Fixed> {
    PAGES.iter().find(|p| p.path(l) == format!("/{}/{slug}", l.code()))
}

pub fn home(l: Language) -> Link {
    PAGES[0].link(l)
}

/// What the pages may show of the present state.
pub struct Figures<'a> {
    pub carriers: &'a [CarrierFacts],
    pub datasets: &'a [DataFile],
    /// Address of the API, when it is public.
    pub api: Option<&'a str>,
    /// Site that presents the project.
    pub project: Option<&'a str>,
    /// Vehicles on the map, and the time that they describe.
    pub live: Option<(usize, i64)>,
}

/// Replaces each `{{name}}`.
fn fill(text: &str, value: impl Fn(&str) -> String) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("{{") {
        let (name, end) = after.split_once("}}").unwrap_or((after, ""));
        out += before;
        out += &value(name);
        rest = end;
    }
    out + rest
}

fn carrier_table(l: Language, carriers: &[CarrierFacts]) -> String {
    let mut out = format!(
        "<table class=\"facts\"><thead><tr><th scope=\"col\">{}</th><th scope=\"col\">{}</th>\
         <th scope=\"col\">{}</th><th scope=\"col\">{}</th></tr></thead><tbody>",
        l.of("Transporteur", "Vervoerder", "Operator"),
        l.of("Véhicules", "Voertuigen", "Vehicles"),
        l.of("Position", "Positie", "Position"),
        l.of("Retard", "Vertraging", "Delay"),
    );
    for f in carriers {
        let p = f.profile;
        let delay = if p.capabilities.delays {
            l.of("publié", "gepubliceerd", "published")
        } else {
            l.of("non publié", "niet gepubliceerd", "not published")
        };
        let links = [
            Link::new(p.name, views::carrier_path(l, p)),
            Link::new(views::region(l, p.region), views::carrier_path(l, p)),
        ];
        out += &format!(
            "<tr><th scope=\"row\">{}<br><small>{}</small></th><td data-day=\"{}\">{}</td>\
             <td data-day=\"{}\">{}</td><td data-day=\"{}\">{delay}</td></tr>",
            views::anchor(&links[0]),
            Esc(&links[1].text),
            l.of("Véhicules", "Voertuigen", "Vehicles"),
            views::kinds(l, p.kinds),
            l.of("Position", "Positie", "Position"),
            views::positions(l, p),
            l.of("Retard", "Vertraging", "Delay"),
        );
    }
    out + "</tbody></table>"
}

fn datasets(l: Language, f: &Figures) -> String {
    let Some(api) = f.api.filter(|_| !f.datasets.is_empty()) else {
        let none = l.of(
            "Aucun mois complet n’a encore été publié. Le premier fichier paraît au début du mois qui suit.",
            "Er is nog geen volledige maand gepubliceerd. Het eerste bestand verschijnt begin volgende maand.",
            "No whole month has been published yet. The first file appears at the start of the next month.",
        );
        return format!("<p>{none}</p>");
    };
    let mut out = "<ul>".to_owned();
    for d in f.datasets {
        let kilobytes = number(l, d.bytes.div_ceil(1_024) as usize);
        out += &format!(
            "<li><a href=\"{}{}\">{}</a> (CSV, {kilobytes} {}, {})</li>",
            Esc(api),
            Esc(&d.url),
            Esc(&d.period),
            l.of("ko", "kB", "kB"),
            Esc(d.license),
        );
    }
    out + "</ul>"
}

fn api(l: Language, api: Option<&str>) -> String {
    let Some(api) = api.map(Esc) else {
        let none = l.of(
            "L’adresse publique de l’API n’est pas encore ouverte.",
            "Het publieke adres van de API is nog niet open.",
            "The public address of the API is not open yet.",
        );
        return format!("<p>{none}</p>");
    };
    let (example, description) = (
        l.of(
            "Un exemple : la recherche d’un arrêt.",
            "Een voorbeeld: een halte zoeken.",
            "An example: looking for a stop.",
        ),
        l.of("Description OpenAPI", "OpenAPI-beschrijving", "OpenAPI description"),
    );
    format!(
        "<p>{example}</p><pre><code>curl \"{api}/v1/search?q=namur\"</code></pre>\
         <p>{description}{} <a href=\"{api}/v1/openapi.json\">{api}/v1/openapi.json</a></p>",
        l.of(" :", ":", ":"),
    )
}

fn mcp(l: Language, api: Option<&str>) -> String {
    let (Some(path), Some(api)) = (MCP, api.map(Esc)) else {
        let none = l.of(
            "Il n’y a pas encore de serveur MCP public. Cette page le dira quand il ouvrira.",
            "Er is nog geen publieke MCP-server. Deze pagina zal het melden als hij opent.",
            "There is no public MCP server yet. This page will say so when it opens.",
        );
        return format!("<p>{none}</p>");
    };
    let (address, token, more) = (
        l.of("Adresse du serveur MCP :", "Adres van de MCP-server:", "Address of the MCP server:"),
        l.of(
            "Il ne fait que lire. Il demande un jeton gratuit, à créer dans un compte.",
            "Hij leest alleen. Er is een gratis token nodig, dat u in een account aanmaakt.",
            "It only reads. It needs a free token, made in an account.",
        ),
        l.of("Créer un jeton", "Een token aanmaken (in het Frans)", "Make a token (in French)"),
    );
    format!(
        "<p>{address} <code>{api}{path}</code>. {token}</p><p><a href=\"/developers\">{more}</a></p>"
    )
}

/// The story and the method are told there, not here: one page for each subject.
fn project(l: Language, url: Option<&str>) -> String {
    let Some(url) = url.map(Esc) else { return String::new() };
    let text = l.of(
        "Pourquoi ce projet, et avec quelle méthode",
        "Waarom dit project, en met welke methode",
        "Why this project, and with which method",
    );
    format!("<p>{text}{} <a href=\"{url}\">{url}</a></p>", l.of(" :", ":", ":"))
}

pub fn towns(l: Language) -> String {
    let links = TOWNS.iter().map(|t| Link::new(t.name(l), super::paths::town(l, &t.slug(l))));
    let items = links.map(|link| format!("<li>{}</li>", views::anchor(&link)));
    format!("<ul class=\"tags\">{}</ul>", items.collect::<String>())
}

fn live(l: Language, live: Option<(usize, i64)>) -> String {
    let Some((vehicles, at)) = live else { return String::new() };
    let minutes = crate::core::time::local_minutes(at);
    let clock = format!("{:02}:{:02}", minutes / 60, minutes % 60);
    let day = time(l, crate::core::time::local_day(at));
    let vehicles = number(l, vehicles);
    let text = l.of(
        format!("Le {day} à {clock}, la carte montrait <b>{vehicles}</b> véhicules."),
        format!("Op {day} om {clock} toonde de kaart <b>{vehicles}</b> voertuigen."),
        format!("On {day} at {clock}, the map showed <b>{vehicles}</b> vehicles."),
    );
    format!("<p>{text}</p>")
}

fn sources(l: Language, carriers: &[CarrierFacts]) -> String {
    let credits = carriers.iter().map(|f| {
        let day = f.dataset.map_or(String::new(), |day| format!(" – {}", time(l, day)));
        format!("<li>{}{day} ({})</li>", Esc(f.profile.credit), Esc(f.profile.license))
    });
    format!(
        "<h2>{}</h2><ul>{}</ul><p class=\"note\">{}</p>",
        l.of("Sources", "Bronnen", "Sources"),
        credits.collect::<String>(),
        l.of(
            format!("Données publiées par les transporteurs via Belgian Mobility Company, modifiées par {APP_NAME}."),
            format!("Gegevens gepubliceerd door de vervoerders via Belgian Mobility Company, bewerkt door {APP_NAME}."),
            format!("Data published by the operators through Belgian Mobility Company, modified by {APP_NAME}."),
        )
    )
}

pub fn document(page: &Fixed, l: Language, f: &Figures) -> Document {
    let named = |wanted: &dyn Fn(&Profile) -> bool| {
        let names = f.carriers.iter().map(|c| c.profile).filter(|p| wanted(p)).map(|p| p.name);
        enumeration(l, &names.collect::<Vec<_>>())
    };
    let updated = page.updated(l);
    let word = |name: &str| match name {
        "app" => APP_NAME.to_owned(),
        "carriers" => {
            let names: Vec<_> = f.carriers.iter().map(|c| views::full_name(c.profile)).collect();
            enumeration(l, &names.iter().map(String::as_str).collect::<Vec<_>>())
        }
        "measured" => named(&|p| p.capabilities.measured_positions),
        "estimated" => named(&|p| !p.capabilities.measured_positions),
        "with_delays" => named(&|p| p.capabilities.delays),
        _ => String::new(),
    };
    let without_delays = || {
        let names = named(&|p| !p.capabilities.delays);
        if names.is_empty() {
            return String::new();
        }
        let names = Esc(&names).to_string();
        l.of(
            format!("Le retard n’est pas publié par {names}."),
            format!("De vertraging wordt niet gepubliceerd door {names}."),
            format!("The delay is not published by {names}."),
        )
    };
    let button = || {
        let target = page.field(l, "app");
        let (path, text) = target.split_once(' ').unwrap_or_default();
        views::app_button(path, text)
    };
    let block = |name: &str| match name {
        "button" => button(),
        "carrier_table" => carrier_table(l, f.carriers),
        "carrier_links" => views::carrier::links(l, f.carriers),
        "without_delays" => without_delays(),
        "towns" => towns(l),
        "vehicles" => live(l, f.live),
        "datasets" => datasets(l, f),
        "api" => api(l, f.api),
        "mcp" => mcp(l, f.api),
        "project" => project(l, f.project),
        "app" => APP_NAME.to_owned(),
        "sources" => sources(l, f.carriers),
        "updated" => updated.map(|day| time(l, day)).unwrap_or_default(),
        other => Esc(&word(other)).to_string(),
    };
    let title = page.title(l).to_owned();
    let content = page.text(l).split_once("\n---\n").map_or("", |(_, content)| content);
    let is_home = page.slugs[0].is_empty();
    Document {
        language: l,
        path: page.path(l),
        alternates: Language::ALL.map(|l| (l, page.path(l))).to_vec(),
        description: fill(page.field(l, "description"), word),
        trail: if is_home { vec![home(l)] } else { vec![home(l), page.link(l)] },
        is_indexed: true,
        updated,
        body: format!("<h1>{}</h1>{}", Esc(&title), fill(content, block)),
        title,
        data: match f.api.filter(|_| page.slugs[0] == "open-data" && !f.datasets.is_empty()) {
            Some(api) => vec![views::data::datasets(l, api, page, f.datasets)],
            None => Vec::new(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_text_is_complete() {
        for (at, page) in PAGES.iter().enumerate() {
            for l in Language::ALL {
                for field in ["title", "short", "description", "updated"] {
                    assert!(!page.field(l, field).is_empty(), "{at} {l:?} {field}");
                }
                assert!(page.updated(l).is_some() && page.text(l).contains("\n---\n"));
                assert!(page.title(l).chars().count() <= 85, "{}", page.title(l));
                assert!(!page.text(l).contains("<h1"), "the title is the only one");
                // Nobody who does not read French should be surprised by the app.
                let french = l.of("", "Frans", "French");
                let opens_app = !page.field(l, "app").is_empty();
                assert!(!opens_app || page.text(l).contains(french) || at == 4, "{at} {l:?}");
            }
        }
    }

    #[test]
    fn names_are_replaced() {
        assert_eq!(fill("a {{x}} b {{y}}", |n| n.to_uppercase()), "a X b Y");
        assert_eq!(fill("{{broken", |_| "?".into()), "?");
    }
}
