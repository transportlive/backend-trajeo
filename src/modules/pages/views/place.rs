//! Page of a stop or station.

use super::{
    app_button, carrier_path, counted, data, enumeration, has_night, kinds, line_sign, long_date,
    source, week_cells, week_head, week_note,
};
use crate::core::time::Day;
use crate::modules::pages::escape::Esc;
use crate::modules::pages::facts::place::{Near, PlaceFacts};
use crate::modules::pages::facts::{language_of, total};
use crate::modules::pages::model::{Document, Language, Link};
use crate::modules::pages::{content, paths};

const MAX_ROWS: usize = 60;

fn lead(l: Language, f: &PlaceFacts, days: &[Option<Day>; 3]) -> String {
    let name = Esc(&f.name).to_string();
    let carrier = Esc(f.carrier.name).to_string();
    let mut signs: Vec<&str> = f.rows.iter().map(|r| r.sign.number.as_str()).collect();
    signs.sort_unstable();
    signs.dedup();
    let served =
        counted(l, signs.len(), l.of("ligne", "lijn", "line"), l.of("lignes", "lijnen", "lines"));
    let kinds = kinds(l, &f.kinds);
    let is_station = f.kinds.contains(&"train");
    let place = match &f.municipality {
        Some(town) => {
            let town = Esc(town);
            l.of(
                format!(" (commune de {town})"),
                format!(" (gemeente {town})"),
                format!(" ({town})"),
            )
        }
        None => String::new(),
    };
    // The names of train services are categories, not lines.
    let served = if is_station {
        l.of("des trains", "treinen", "trains").to_owned()
    } else {
        format!("{served} ({kinds})")
    };
    let mut text = l.of(
        format!("<b>{name}</b>{place} est desservi par {served} de {carrier}."),
        format!("<b>{name}</b>{place} wordt bediend door {served} van {carrier}."),
        format!("<b>{name}</b>{place} is served by {served} of {carrier}."),
    );
    let all = total(f.rows.iter().map(|r| &r.week));
    if let (Some(hours), Some(day)) = (all[0], days[0]) {
        let day = long_date(l, day);
        let (count, between) = (super::number(l, hours.count as usize), super::between(l, &hours));
        text += &l.of(
            format!(" Le {day}, {count} départs y sont prévus, entre {between}."),
            format!(" Op {day} zijn er {count} vertrekken gepland, tussen {between}."),
            format!(" On {day}, {count} departures are planned, between {between}."),
        );
    }
    if !f.other_names.is_empty() {
        let names: Vec<&str> = f.other_names.iter().map(String::as_str).collect();
        let also = l.of("Autres noms", "Andere namen", "Other names");
        text += &format!(" {also}{} {}.", l.of(" :", ":", ":"), Esc(&enumeration(l, &names)));
    }
    format!("<p class=\"lead\">{text}</p>")
}

fn table(l: Language, f: &PlaceFacts, days: &[Option<Day>; 3]) -> String {
    if f.rows.is_empty() {
        let none = l.of(
            "Aucun départ n’est prévu ici dans les sept prochains jours.",
            "Hier is de komende zeven dagen geen vertrek gepland.",
            "No departure is planned here in the next seven days.",
        );
        return format!("<p>{none}</p>");
    }
    let mut out = format!(
        "<h2>{}</h2><table class=\"hours\"><thead><tr><th scope=\"col\">{}</th>\
         <th scope=\"col\">{}</th>{}</tr></thead><tbody>",
        l.of("Lignes et horaires", "Lijnen en dienstregeling", "Lines and timetable"),
        l.of("Ligne", "Lijn", "Line"),
        l.of("Direction", "Richting", "Direction"),
        week_head(l, days)
    );
    for row in f.rows.iter().take(MAX_ROWS) {
        out += &format!(
            "<tr><th scope=\"row\">{}</th><td>{}</td>{}</tr>",
            line_sign(l, &row.sign),
            Esc(&row.headsign),
            week_cells(l, &row.week, days)
        );
    }
    out += "</tbody></table>";
    let weeks: Vec<_> = f.rows.iter().take(MAX_ROWS).map(|r| &r.week).collect();
    out += &week_note(l, days, has_night(&weeks));
    if let Some(left) = f.rows.len().checked_sub(MAX_ROWS).filter(|n| *n > 0) {
        out += &l.of(
            format!(
                "<p class=\"note\">Et {left} autres directions, visibles dans l’application.</p>"
            ),
            format!("<p class=\"note\">En nog {left} richtingen, zichtbaar in de app.</p>"),
            format!("<p class=\"note\">And {left} more directions, shown in the app.</p>"),
        );
    }
    out
}

fn connections(l: Language, near: &[Near]) -> String {
    if near.is_empty() {
        return String::new();
    }
    let title = l.of("Correspondances à pied", "Overstappen te voet", "Connections on foot");
    let mut out = format!("<h2>{title}</h2><ul class=\"near\">");
    for n in near {
        let name = match &n.page {
            Some(page) => super::anchor(page),
            None => Esc(&n.name).to_string(),
        };
        let mut lines: Vec<&str> = n.lines.iter().map(String::as_str).take(12).collect();
        let more = n.lines.len() > lines.len();
        if more {
            lines.push("…");
        }
        out += &format!(
            "<li>{name} <span class=\"kind\">{} · {} m</span><br><small>{} {}</small></li>",
            Esc(n.carrier.name),
            n.meters,
            l.of("Lignes", "Lijnen", "Lines"),
            Esc(&lines.join(", "))
        );
    }
    out + "</ul>"
}

pub fn page(
    f: &PlaceFacts,
    days: &[Option<Day>; 3],
    is_indexed: bool,
    updated: Day,
    site: &str,
) -> Document {
    let l = language_of(f.carrier);
    let kinds = kinds(l, &f.kinds);
    let carrier = f.carrier.name;
    let path = paths::place(l, &paths::with_key(&paths::slug(&f.name), f.key));
    let what = l.of(
        format!("horaires {kinds} {carrier} et temps réel"),
        format!("dienstregeling {kinds} {carrier} en realtime"),
        format!("{carrier} {kinds} times, live"),
    );
    let mut body = format!("<h1>{}{} {what}</h1>", Esc(&f.name), l.of(" :", ":", ":"));
    body += &lead(l, f, days);
    body += &app_button(
        l,
        &f.app_path,
        l.of(
            "Voir les prochains départs en direct",
            "Bekijk de volgende vertrekken live",
            "See the next departures live",
        ),
    );
    body += &table(l, f, days);
    body += &connections(l, &f.near);
    body += &format!(
        "<h2>{}</h2><p>{} {} {}</p>",
        l.of("En temps réel", "Realtime", "In real time"),
        l.of("Position des véhicules :", "Positie van de voertuigen:", "Position of the vehicles:"),
        super::positions(l, f.carrier),
        l.of(
            "(<a href=\"/fr/temps-reel\">comment ça marche</a>).",
            "(<a href=\"/nl/realtime\">hoe het werkt</a>).",
            "(<a href=\"/en/real-time\">how it works</a>).",
        )
    );
    if let Some(town) = f.town {
        let name = town.name(l);
        body += &format!(
            "<p>{} <a href=\"{}\">{name}</a>.</p>",
            l.of(
                "Voir aussi les transports en commun à",
                "Zie ook het openbaar vervoer in",
                "See also public transport in"
            ),
            paths::town(l, &town.slug(l))
        );
    }
    body += &source(l, f.carrier, Some(f.dataset));
    let mut numbers: Vec<&str> = f.rows.iter().map(|r| r.sign.number.as_str()).collect();
    let mut seen = std::collections::BTreeSet::new();
    numbers.retain(|n| seen.insert(*n));
    let lines = numbers.iter().take(6).copied().collect::<Vec<_>>().join(", ");
    Document {
        language: l,
        alternates: Vec::new(),
        title: format!("{}{} {what}", f.name, l.of(" :", ":", ":")),
        description: l.of(
            format!("{} : lignes {lines} de {carrier}, premiers et derniers départs, correspondances à pied et prochains passages en direct.", f.name),
            format!("{}: lijnen {lines} van {carrier}, eerste en laatste vertrek, overstappen te voet en volgende doortochten live.", f.name),
            format!("{}: {carrier} lines {lines}, first and last departures, connections on foot and live departures.", f.name),
        ),
        trail: vec![content::home(l), Link::new(carrier, carrier_path(l, f.carrier)), Link::new(&*f.name, &*path)],
        is_indexed,
        updated: Some(updated),
        body,
        data: vec![data::place(f, &format!("{site}{path}"))],
        path,
    }
}
