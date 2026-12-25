//! Page of a line.

use super::{
    app_button, carrier_path, counted, enumeration, has_night, kind, long_date, source, week_cells,
    week_head, week_note,
};
use crate::core::time::Day;
use crate::modules::pages::escape::Esc;
use crate::modules::pages::facts::line::{Direction, LineFacts};
use crate::modules::pages::facts::{language_of, total};
use crate::modules::pages::model::{Document, Language, Link};
use crate::modules::pages::{content, paths};

fn stops(l: Language, direction: &Direction) -> String {
    let title = l.of("Vers", "Richting", "To");
    let mut out = format!("<h2>{title} {}</h2><ol class=\"stops\">", Esc(&direction.headsign));
    for (name, page) in &direction.stops {
        out += &match page {
            Some(page) => format!("<li>{}</li>", super::anchor(page)),
            None => format!("<li>{}</li>", Esc(name)),
        };
    }
    out + "</ol>"
}

fn lead(l: Language, f: &LineFacts, name: &str, days: &[Option<Day>; 3]) -> String {
    let ends: Vec<String> = f.directions.iter().map(|d| Esc(&d.headsign).to_string()).collect();
    let ends: Vec<&str> = ends.iter().map(String::as_str).collect();
    let most = f.directions.iter().map(|d| d.stops.len()).max().unwrap_or(0);
    let stops = counted(l, most, l.of("arrêt", "halte", "stop"), l.of("arrêts", "haltes", "stops"));
    let (name, carrier) = (Esc(name), Esc(f.carrier.name));
    let ends = enumeration(l, &ends);
    let mut text = l.of(
        format!("<b>{name}</b> de {carrier} dessert {stops}, en direction de {ends}."),
        format!("<b>{name}</b> van {carrier} bedient {stops}, richting {ends}."),
        format!("<b>{name}</b> of {carrier} serves {stops}, towards {ends}."),
    );
    if let (Some(h), Some(day)) = (total(f.directions.iter().map(|d| &d.week))[0], days[0]) {
        let (day, between) = (long_date(l, day), super::between(l, &h));
        let trips = super::number(l, h.count as usize);
        text += &l.of(
            format!(" Le {day}, {trips} trajets sont prévus, avec des départs entre {between}."),
            format!(" Op {day} zijn er {trips} ritten gepland, met vertrek tussen {between}."),
            format!(" On {day}, {trips} trips are planned, leaving between {between}."),
        );
    }
    format!("<p class=\"lead\">{text}</p>")
}

pub fn page(f: &LineFacts, days: &[Option<Day>; 3], is_indexed: bool, updated: Day) -> Document {
    let l = language_of(f.carrier);
    let carrier = f.carrier.name;
    let vehicle = kind(l, f.sign.kind);
    // `Bus 1 TEC Namur`.
    let mut letters = vehicle.chars();
    let first: String = letters.next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
    let area = f.area.map_or(String::new(), |area| format!(" ({area})"));
    let name = format!("{first}{} {}{area}", letters.as_str(), f.sign.number);
    let path = paths::line(l, &f.tail);
    let colon = l.of(" :", ":", ":");
    let mut body = format!("<h1>{} {}{colon} {}</h1>", Esc(&name), Esc(carrier), Esc(&f.long_name));
    body += &lead(l, f, &name, days);
    body += &app_button(
        l,
        &f.app_path,
        l.of(
            "Suivre la ligne en direct sur la carte",
            "Volg de lijn live op de kaart",
            "Follow the line live on the map",
        ),
    );
    body += &format!(
        "<h2>{}</h2><table class=\"hours\"><thead><tr><th scope=\"col\">{}</th>{}</tr></thead><tbody>",
        l.of("Horaires", "Dienstregeling", "Timetable"),
        l.of("Direction", "Richting", "Direction"),
        week_head(l, days)
    );
    for direction in &f.directions {
        body += &format!(
            "<tr><th scope=\"row\">{}</th>{}</tr>",
            Esc(&direction.headsign),
            week_cells(l, &direction.week, days)
        );
    }
    let weeks: Vec<_> = f.directions.iter().map(|d| &d.week).collect();
    body += &format!("</tbody></table>{}", week_note(l, days, has_night(&weeks)));
    f.directions.iter().for_each(|d| body += &stops(l, d));
    body += &source(l, f.carrier, Some(f.dataset));
    Document {
        language: l,
        alternates: Vec::new(),
        title: l.of(
            format!("{name} {carrier} : {}, horaires et arrêts", f.long_name),
            format!("{name} {carrier}: {}, dienstregeling en haltes", f.long_name),
            format!("{name} {carrier}: {}, timetable and stops", f.long_name),
        ),
        description: l.of(
            format!("Ligne {} {carrier}, {} : arrêts dans chaque direction, premiers et derniers départs en semaine et le week-end, véhicules en direct sur la carte.", f.sign.number, f.long_name),
            format!("Lijn {} {carrier}, {}: haltes in elke richting, eerste en laatste vertrek in de week en het weekend, voertuigen live op de kaart.", f.sign.number, f.long_name),
            format!("Line {} {carrier}, {}: stops in each direction, first and last departures on weekdays and weekends, vehicles live on the map.", f.sign.number, f.long_name),
        ),
        trail: vec![
            content::home(l),
            Link::new(carrier, carrier_path(l, f.carrier)),
            Link::new(l.of("Lignes", "Lijnen", "Lines"), paths::carrier_lines(l, &paths::slug(carrier))),
            Link::new(name, &*path),
        ],
        is_indexed,
        updated: Some(updated),
        body,
        data: Vec::new(),
        path,
    }
}
