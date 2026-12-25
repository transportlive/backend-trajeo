//! Pages of a carrier. What they say follows from what it publishes.

use super::{app_button, carrier_path, counted, date, kinds, long_date, number, region, source};
use crate::carriers::model::Profile;
use crate::core::time::Day;
use crate::modules::pages::content;
use crate::modules::pages::escape::Esc;
use crate::modules::pages::facts::carrier::{CarrierFacts, Stop, busiest};
use crate::modules::pages::facts::language_of;
use crate::modules::pages::model::{APP_NAME, Document, Language, Link};
use crate::modules::pages::paths;

/// Official sites, one line each.
pub fn links(l: Language, carriers: &[CarrierFacts]) -> String {
    let item = |f: &CarrierFacts| {
        let site = Esc(f.profile.website);
        format!(
            "<li>{}{} <a href=\"{site}\" rel=\"noopener\">{site}</a></li>",
            Esc(f.profile.name),
            l.of(" :", ":", ":")
        )
    };
    let title = l.of("Sites officiels", "Officiële sites", "Official sites");
    format!("<h2>{title}</h2><ul>{}</ul>", carriers.iter().map(item).collect::<String>())
}

fn questions(l: Language, p: &Profile, kinds: &str) -> String {
    let name = Esc(p.name);
    let mut out = String::new();
    let mut ask = |question: String, answer: String| {
        out += &format!("<h2>{question}</h2><p>{answer}</p>");
    };
    ask(
        l.of(
            format!("Comment voir les véhicules {name} en direct ?"),
            format!("Hoe ziet u de voertuigen van {name} live?"),
            format!("How do you see the vehicles of {name} live?"),
        ),
        l.of(
            format!("Ouvrez la carte de {APP_NAME} et approchez-vous de l’endroit voulu. Touchez un véhicule ({kinds}) pour voir sa ligne et ses prochains arrêts."),
            format!("Open de kaart van {APP_NAME} en zoom in op de gewenste plaats. Raak een voertuig ({kinds}) aan om de lijn en de volgende haltes te zien."),
            format!("Open the map of {APP_NAME} and zoom in on the place you want. Touch a vehicle ({kinds}) to see its line and next stops."),
        ),
    );
    ask(
        l.of("La position est-elle exacte ?", "Is de positie juist?", "Is the position exact?")
            .to_owned(),
        l.of(
            format!("Pour {name}, elle est {}.", super::positions(l, p)),
            format!("Voor {name} is ze {}.", super::positions(l, p)),
            format!("For {name}, it is {}.", super::positions(l, p)),
        ),
    );
    ask(
        l.of("Le retard est-il connu ?", "Is de vertraging bekend?", "Is the delay known?").to_owned(),
        if p.capabilities.delays {
            l.of(
                "Oui, quand le transporteur l’annonce. L’heure prévue à chaque arrêt en tient compte.",
                "Ja, als de vervoerder ze meldt. Het verwachte uur aan elke halte houdt er rekening mee.",
                "Yes, when the operator announces it. The time expected at each stop takes it into account.",
            )
        } else {
            l.of(
                "Non : ce transporteur publie la position et l’attente aux arrêts, mais pas le retard.",
                "Nee: deze vervoerder publiceert de positie en de wachttijd aan de haltes, maar niet de vertraging.",
                "No: this operator publishes the position and the waiting time at the stops, but not the delay.",
            )
        }
        .to_owned(),
    );
    ask(
        l.of("Où acheter un billet ?", "Waar koopt u een ticket?", "Where do you buy a ticket?")
            .to_owned(),
        format!(
            "{} <a href=\"{site}\" rel=\"noopener\">{site}</a>.",
            l.of(
                format!("{APP_NAME} n’en vend pas. Allez sur"),
                format!("{APP_NAME} verkoopt er geen. Ga naar"),
                format!("{APP_NAME} sells none. Go to")
            ),
            site = Esc(p.website)
        ),
    );
    out
}

/// To the lists of all the lines and stops, which exist in one language.
fn directory(l: Language, p: &Profile, letters: &[char]) -> String {
    let own = language_of(p);
    let slug = paths::slug(p.name);
    let lang = if own == l { String::new() } else { format!(" hreflang=\"{}\"", own.code()) };
    let letter = |c: &char| {
        let path = paths::carrier_stops(own, &slug, *c);
        let name = if *c == '0' { "0-9".to_owned() } else { c.to_uppercase().to_string() };
        format!("<li><a href=\"{path}\"{lang}>{name}</a></li>")
    };
    format!(
        "<h2>{}</h2><p><a href=\"{}\"{lang}>{} {}</a></p><p>{}</p><ul class=\"tags\">{}</ul>",
        l.of("Lignes et arrêts", "Lijnen en haltes", "Lines and stops"),
        paths::carrier_lines(own, &slug),
        l.of(
            "Toutes les lignes principales de",
            "Alle belangrijke lijnen van",
            "All the main lines of"
        ),
        Esc(p.name),
        l.of(
            "Arrêts principaux, par première lettre :",
            "Belangrijkste haltes, per eerste letter:",
            "Main stops, by first letter:"
        ),
        letters.iter().map(letter).collect::<String>()
    )
}

pub fn page(
    l: Language,
    f: &CarrierFacts,
    stops: Vec<Stop>,
    letters: &[char],
    day: Option<Day>,
) -> Document {
    let p = f.profile;
    let kinds = kinds(l, p.kinds);
    let name = super::full_name(p);
    let title = l.of(
        format!("{name} en temps réel : carte, horaires et arrêts ({kinds})"),
        format!("{name} in realtime: kaart, dienstregeling en haltes ({kinds})"),
        format!("{name} in real time: map, timetable and stops ({kinds})"),
    );
    let mut body = format!("<h1>{}</h1>", Esc(&title));
    let (lines, stop_count) = (
        counted(l, f.lines, l.of("ligne", "lijn", "line"), l.of("lignes", "lijnen", "lines")),
        counted(l, f.stops, l.of("arrêt", "halte", "stop"), l.of("arrêts", "haltes", "stops")),
    );
    let (region, trips) = (region(l, p.region), number(l, f.trips as usize));
    let escaped = Esc(&name);
    body += "<p class=\"lead\">";
    body += &l.of(
        format!("{APP_NAME}, service indépendant de {escaped}, montre les véhicules de ce transporteur sur une carte ({kinds}). Zone : {region}."),
        format!("{APP_NAME}, een dienst onafhankelijk van {escaped}, toont de voertuigen van deze vervoerder op een kaart ({kinds}). Gebied: {region}."),
        format!("{APP_NAME}, which is independent of {escaped}, shows the vehicles of this operator on a map ({kinds}). Area: {region}."),
    );
    if let Some(day) = day.filter(|_| f.trips > 0) {
        let day = long_date(l, day);
        body += &l.of(
            format!(" Le {day}, l’horaire prévoit {trips} trajets sur {lines}, vers {stop_count}."),
            format!(
                " Op {day} voorziet de dienstregeling {trips} ritten op {lines}, naar {stop_count}."
            ),
            format!(" On {day}, the timetable has {trips} trips on {lines}, to {stop_count}."),
        );
    }
    body += "</p>";
    body += &app_button(
        l,
        "/",
        l.of("Ouvrir la carte en direct", "Open de live kaart", "Open the live map"),
    );
    body += &source(l, p, f.dataset);
    body += &questions(l, p, &kinds);
    if !stops.is_empty() {
        body += &format!(
            "<h2>{}</h2><ul class=\"near\">",
            l.of("Arrêts les plus desservis", "Drukst bediende haltes", "Busiest stops")
        );
        for stop in busiest(stops, 20) {
            let count = number(l, stop.departures as usize);
            let text = l.of(
                format!("{count} départs un jour de semaine"),
                format!("{count} vertrekken op een weekdag"),
                format!("{count} departures on a weekday"),
            );
            body += &format!("<li>{}<br><small>{text}</small></li>", super::anchor(&stop.link));
        }
        body += "</ul>";
    }
    body += &directory(l, p, letters);
    if let Some(until) = f.until {
        let known =
            l.of("Horaires connus jusqu’au", "Dienstregeling bekend tot", "Timetable known until");
        body += &format!("<p class=\"note\">{known} {}.</p>", date(l, until));
    }
    let path = |l: Language| carrier_path(l, p);
    Document {
        language: l,
        path: path(l),
        alternates: Language::ALL.map(|l| (l, path(l))).to_vec(),
        description: l.of(
            format!("Suivez les véhicules {name} en direct ({kinds}), leurs horaires et leurs arrêts sur {APP_NAME}, service indépendant. Position, retard et sources expliqués."),
            format!("Volg de voertuigen van {name} live ({kinds}), met dienstregeling en haltes, op {APP_NAME}, een onafhankelijke dienst. Positie, vertraging en bronnen uitgelegd."),
            format!("Follow the vehicles of {name} live ({kinds}), with timetables and stops, on {APP_NAME}, an independent service. Position, delay and sources explained."),
        ),
        title,
        trail: vec![content::home(l), Link::new(p.name, path(l))],
        is_indexed: true,
        updated: f.dataset,
        body,
        data: Vec::new(),
    }
}
