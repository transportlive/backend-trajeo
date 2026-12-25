//! The texts of the notifications, in the three languages. Without the names of the
//! stops unless the person chose it: they may be read on a locked screen.

use super::model::{AlertRule, Language, News, Reason};
use super::news::{NEXT_CANCELLED, RESTORED};
use crate::core::time::local_minutes;
use crate::modules::planner::model::Way;
use crate::timetable::model::{LANGUAGES, Timetable};

fn clock(language: Language, at: i64) -> String {
    let (hour, minute) = (local_minutes(at) / 60, local_minutes(at) % 60);
    match language {
        // With spaces that do not break the line.
        Language::French => format!("{hour}\u{a0}h\u{a0}{minute:02}"),
        Language::Dutch | Language::English => format!("{hour:02}:{minute:02}"),
    }
}

fn vehicle(language: Language, kind: &str) -> &'static str {
    match (language, kind) {
        (Language::French, "train") => "train",
        (Language::French, "metro") => "métro",
        (Language::Dutch, "train") => "trein",
        (Language::English, "train") => "train",
        (Language::Dutch | Language::English, "metro") => "metro",
        (_, "tram") => "tram",
        _ => "bus",
    }
}

fn title(language: Language, news: &News, what: u8) -> String {
    let story = &news.story;
    let (kind, at) = (vehicle(language, &story.kind), clock(language, news.leaves));
    let is_back = what == RESTORED;
    match language {
        _ if what == NEXT_CANCELLED => match language {
            Language::French => "Le départ suivant est supprimé aussi".to_owned(),
            Language::Dutch => "Het volgende vertrek is ook afgeschaft".to_owned(),
            Language::English => "The next departure is cancelled too".to_owned(),
        },
        Language::French => {
            let end = match story.reason {
                _ if is_back => "roule finalement",
                Reason::Trip => "ne roule pas",
                Reason::Boarding => "ne dessert pas votre arrêt",
                Reason::Alighting => "ne dessert pas votre arrivée",
            };
            format!("Votre {kind} de {at} {end}")
        }
        Language::Dutch => {
            let end = match story.reason {
                _ if is_back => "rijdt toch",
                Reason::Trip => "rijdt niet",
                Reason::Boarding => "stopt niet aan uw halte",
                Reason::Alighting => "stopt niet aan uw bestemming",
            };
            format!("Uw {kind} van {at} {end}")
        }
        Language::English => {
            let end = match story.reason {
                _ if is_back => "is running after all",
                Reason::Trip => "is not running",
                Reason::Boarding => "does not serve your stop",
                Reason::Alighting => "does not serve your destination",
            };
            format!("Your {at} {kind} {end}")
        }
    }
}

fn next(language: Language, way: &Way) -> String {
    let ride = &way.rides[0];
    let (leaves, arrives) = (clock(language, ride.departure), clock(language, way.arrival));
    let (kind, line, changes) = (vehicle(language, &ride.kind), &ride.line, way.rides.len() - 1);
    match language {
        Language::French => {
            let changes = match changes {
                0 => String::new(),
                1 => ", 1 changement".to_owned(),
                n => format!(", {n} changements"),
            };
            format!("Départ suivant : {leaves}, {kind} {line}{changes}, arrivée {arrives}.")
        }
        Language::Dutch => {
            let changes = match changes {
                0 => String::new(),
                1 => ", 1 overstap".to_owned(),
                n => format!(", {n} overstappen"),
            };
            format!("Volgend vertrek: {leaves}, {kind} {line}{changes}, aankomst {arrives}.")
        }
        Language::English => {
            let changes = match changes {
                0 => String::new(),
                1 => ", 1 change".to_owned(),
                n => format!(", {n} changes"),
            };
            format!("Next departure: {leaves}, {kind} {line}{changes}, arrival {arrives}.")
        }
    }
}

/// The name of a stop as the app shows it in this language.
fn stop_name<'a>(t: &'a Timetable, language: Language, name: &'a str) -> &'a str {
    let code = LANGUAGES.iter().position(|l| *l == language.code());
    let mut others = t.names.iter().filter(|n| Some(n.language as usize) == code);
    others.find(|n| t.text(n.from) == name).map_or(name, |n| t.text(n.to))
}

/// Title and text of a message. `is_demo`: the feeds are recordings.
pub fn message(
    rule: &AlertRule,
    news: &News,
    what: u8,
    (t, is_demo): (&Timetable, bool),
) -> (String, String) {
    let language = rule.settings.language;
    let story = &news.story;
    let mut body = match (&story.next, language) {
        _ if what == RESTORED => match language {
            Language::French => "Le transporteur l’annonce de nouveau.",
            Language::Dutch => "De vervoerder kondigt de rit opnieuw aan.",
            Language::English => "The operator announces it again.",
        }
        .to_owned(),
        (Some(way), _) if !way.rides.is_empty() => next(language, way),
        (_, Language::French) if story.is_searched => {
            "Aucun autre départ trouvé dans les trois heures.".to_owned()
        }
        (_, Language::Dutch) if story.is_searched => {
            "Geen ander vertrek gevonden binnen drie uur.".to_owned()
        }
        (_, Language::English) if story.is_searched => {
            "No other departure found in the next three hours.".to_owned()
        }
        (_, Language::French) => "Ouvrez l’alerte pour voir le départ suivant.".to_owned(),
        (_, Language::Dutch) => "Open de melding om het volgende vertrek te zien.".to_owned(),
        (_, Language::English) => "Open the alert to see the next departure.".to_owned(),
    };
    if rule.settings.show_places {
        let [from, to] = [&story.from, &story.to].map(|name| stop_name(t, language, name));
        body = format!("{from} – {to}. {body}");
    }
    if is_demo {
        let mark = match language {
            Language::French => "Démonstration, données enregistrées.",
            Language::Dutch => "Demonstratie, opgenomen gegevens.",
            Language::English => "Demonstration, recorded data.",
        };
        body = format!("{mark} {body}");
    }
    (title(language, news, what), body)
}
