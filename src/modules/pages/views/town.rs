//! Page of a town.

use super::{app_button, carrier_path, counted, enumeration, line_sign, source, time};
use crate::core::time::Day;
use crate::modules::pages::content;
use crate::modules::pages::escape::Esc;
use crate::modules::pages::facts::Sign;
use crate::modules::pages::facts::carrier::{TownFacts, busiest};
use crate::modules::pages::model::{Document, Language, Link};
use crate::modules::pages::{paths, towns::Town};

const MAX_STOPS: usize = 30;
const MAX_LINES: usize = 60;

pub fn page(l: Language, town: &Town, f: TownFacts, today: Day) -> Document {
    let name = town.name(l);
    let carriers: Vec<&str> = f.carriers.iter().map(|(p, ..)| p.name).collect();
    let carriers = enumeration(l, &carriers);
    let kinds = super::kinds(l, &f.kinds);
    let title = l.of(
        format!("Transports en commun à {name} : {kinds} en direct"),
        format!("Openbaar vervoer in {name}: {kinds} live"),
        format!("Public transport in {name}: {kinds} live"),
    );
    let mut body = format!("<h1>{title}</h1>");
    let (lines, stops) = (f.lines.len(), f.carriers.iter().map(|c| c.2).sum::<usize>());
    let lines = counted(
        l,
        lines,
        l.of("ligne principale", "belangrijke lijn", "main line"),
        l.of("lignes principales", "belangrijke lijnen", "main lines"),
    );
    let stops = counted(
        l,
        stops,
        l.of("arrêt ou gare", "halte of station", "stop or station"),
        l.of("arrêts ou gares", "haltes of stations", "stops or stations"),
    );
    let km = town.radius / 1_000.0;
    let radius =
        if l == Language::En { format!("{km}") } else { format!("{km}").replace('.', ",") };
    body += &format!(
        "<p class=\"lead\">{} {} {}.</p>",
        l.of(
            format!("À {name}, {carriers} se partagent {stops}, desservis notamment par {lines}, dans un rayon de {radius} km autour du centre."),
            format!("In {name} delen {carriers} samen {stops}, bediend door onder meer {lines}, binnen {radius} km rond het centrum."),
            format!("In {name}, {carriers} share {stops}, served by {lines} among others, within {radius} km of the centre."),
        ),
        l.of("Horaires connus au", "Dienstregeling bekend op", "Timetables as known on"),
        time(l, today)
    );
    body += &app_button(
        l,
        "/",
        l.of("Ouvrir la carte en direct", "Open de live kaart", "Open the live map"),
    );
    body += &format!("<h2>{}</h2><ul>", l.of("Transporteurs", "Vervoerders", "Operators"));
    for (profile, lines, stops) in &f.carriers {
        body += &format!(
            "<li><a href=\"{}\">{}</a>{} {}, {}</li>",
            Esc(&carrier_path(l, profile)),
            Esc(profile.name),
            l.of(" :", ":", ":"),
            counted(l, *stops, l.of("arrêt", "halte", "stop"), l.of("arrêts", "haltes", "stops")),
            counted(
                l,
                *lines,
                l.of("ligne principale", "belangrijke lijn", "main line"),
                l.of("lignes principales", "belangrijke lijnen", "main lines")
            ),
        );
    }
    body += &format!(
        "</ul><h2>{}</h2><ul class=\"near\">",
        l.of(
            "Arrêts et gares les plus desservis",
            "Drukst bediende haltes en stations",
            "Busiest stops and stations"
        )
    );
    for stop in busiest(f.stops, MAX_STOPS) {
        body += &format!(
            "<li>{} <span class=\"kind\">{}</span><br><small>{}</small></li>",
            super::anchor(&stop.link),
            Esc(stop.carrier.name),
            l.of(
                format!(
                    "{} départs un jour de semaine",
                    super::number(l, stop.departures as usize)
                ),
                format!("{} vertrekken op een weekdag", super::number(l, stop.departures as usize)),
                format!("{} departures on a weekday", super::number(l, stop.departures as usize)),
            )
        );
    }
    body += &format!(
        "</ul><h2>{}</h2><ul class=\"lines\">",
        l.of("Lignes principales", "Belangrijkste lijnen", "Main lines")
    );
    for line in f.lines.iter().take(MAX_LINES) {
        let sign =
            Sign { number: line.link.text.clone(), kind: line.kind, page: Some(line.link.clone()) };
        body += &format!(
            "<li>{} {} <span class=\"kind\">{}</span></li>",
            line_sign(l, &sign),
            Esc(&line.long_name),
            Esc(line.carrier.name)
        );
    }
    body += "</ul>";
    f.carriers.iter().for_each(|(profile, ..)| body += &source(l, profile, None));
    let path = |l: Language| paths::town(l, &town.slug(l));
    Document {
        language: l,
        path: path(l),
        alternates: Language::ALL.map(|l| (l, path(l))).to_vec(),
        description: l.of(
            format!("{name} : arrêts et gares les plus desservis, lignes de {carriers}, horaires et véhicules en temps réel sur une seule carte."),
            format!("{name}: drukst bediende haltes en stations, lijnen van {carriers}, dienstregeling en voertuigen in realtime op één kaart."),
            format!("{name}: busiest stops and stations, lines of {carriers}, timetables and vehicles in real time on one map."),
        ),
        title,
        trail: vec![content::home(l), Link::new(name, path(l))],
        is_indexed: true,
        updated: None,
        body,
        data: Vec::new(),
    }
}
