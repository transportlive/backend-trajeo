//! HTML of the pages. Everything that is not written here goes through `Esc`.

pub mod carrier;
pub mod data;
pub mod line;
pub mod lists;
pub mod place;
pub mod town;

use super::escape::Esc;
use super::facts::{Hours, Sign, Week};
use super::model::{APP_NAME, Language, Link};
use super::paths;
use crate::carriers::model::Profile;
use crate::core::time::{Day, date_from_day, iso_weekday};

const MONTHS: [[&str; 12]; 3] = [
    [
        "janvier",
        "février",
        "mars",
        "avril",
        "mai",
        "juin",
        "juillet",
        "août",
        "septembre",
        "octobre",
        "novembre",
        "décembre",
    ],
    [
        "januari",
        "februari",
        "maart",
        "april",
        "mei",
        "juni",
        "juli",
        "augustus",
        "september",
        "oktober",
        "november",
        "december",
    ],
    [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ],
];

const WEEKDAYS: [[&str; 7]; 3] = [
    ["lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi", "dimanche"],
    ["maandag", "dinsdag", "woensdag", "donderdag", "vrijdag", "zaterdag", "zondag"],
    ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"],
];

/// `24 décembre 2026`.
pub fn date(l: Language, day: Day) -> String {
    let date = date_from_day(day);
    let months = l.of(&MONTHS[0], &MONTHS[1], &MONTHS[2]);
    let number = match (l, date.day()) {
        (Language::Fr, 1) => "1er".to_owned(),
        (_, number) => number.to_string(),
    };
    format!("{number} {} {}", months[date.month() as usize - 1], date.year())
}

/// `jeudi 24 décembre 2026`.
pub fn long_date(l: Language, day: Day) -> String {
    let names = l.of(&WEEKDAYS[0], &WEEKDAYS[1], &WEEKDAYS[2]);
    format!("{} {}", names[iso_weekday(day) as usize - 1], date(l, day))
}

/// A date with the form that machines read.
pub fn time(l: Language, day: Day) -> String {
    format!("<time datetime=\"{}\">{}</time>", crate::core::time::format_day(day), date(l, day))
}

/// Name of a kind of vehicle.
pub fn kind(l: Language, kind: &str) -> &'static str {
    match kind {
        "train" => l.of("train", "trein", "train"),
        "metro" => l.of("métro", "metro", "metro"),
        "tram" => "tram",
        _ => "bus",
    }
}

/// `TEC (LETEC)`: with the name that the carrier signs its data with, when it
/// is another one. People look for both.
pub fn full_name(p: &Profile) -> String {
    let signed = p.credit.strip_prefix("Source: ").and_then(|c| c.split_once(" – "));
    match signed {
        Some((owner, _)) if owner != p.name => format!("{} ({owner})", p.name),
        _ => p.name.to_owned(),
    }
}

pub fn kinds(l: Language, kinds: &[&str]) -> String {
    let names: Vec<&str> = kinds.iter().map(|k| kind(l, k)).collect();
    enumeration(l, &names)
}

/// `a, b et c`.
pub fn enumeration(l: Language, items: &[&str]) -> String {
    match items {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [first @ .., last] => format!("{} {} {last}", first.join(", "), l.of("et", "en", "and")),
    }
}

/// 12 345, with the separator of the language.
pub fn number(l: Language, value: usize) -> String {
    let digits = value.to_string();
    let mut out = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            out.push(l.of('\u{202f}', '.', ','));
        }
        out.push(digit);
    }
    out
}

/// `1 ligne`, `2 lignes`.
pub fn counted(l: Language, value: usize, one: &str, many: &str) -> String {
    format!("{} {}", number(l, value), if value == 1 { one } else { many })
}

pub fn region(l: Language, region: &'static str) -> &'static str {
    match region {
        "Wallonie" => l.of("Wallonie", "Wallonië", "Wallonia"),
        "Bruxelles" => l.of("Région de Bruxelles", "Brussels Gewest", "Brussels Region"),
        "Vlaanderen" => l.of("Flandre", "Vlaanderen", "Flanders"),
        "Belgique" => l.of("Belgique", "België", "Belgium"),
        other => other,
    }
}

pub fn carrier_path(l: Language, profile: &Profile) -> String {
    paths::carrier(l, &paths::slug(profile.name))
}

pub fn anchor(link: &Link) -> String {
    format!("<a href=\"{}\">{}</a>", Esc(&link.path), Esc(&link.text))
}

/// The number of a line, as on its vehicles, linked to its page.
pub fn line_sign(l: Language, sign: &Sign) -> String {
    let text = format!(
        "<span class=\"kind\">{}</span> <b class=\"sign\">{}</b>",
        kind(l, sign.kind),
        Esc(&sign.number)
    );
    match &sign.page {
        Some(page) => format!("<a class=\"line\" href=\"{}\">{text}</a>", Esc(&page.path)),
        None => text,
    }
}

/// To the live screens of the app: search engines have nothing to do there.
/// The app then opens in the language of the page, unless the person chose another one.
pub fn app_button(l: Language, path: &str, text: &str) -> String {
    let asked = l.of("", "?lang=nl", "?lang=en");
    format!(
        "<p><a class=\"button\" rel=\"nofollow\" href=\"{}{asked}\">{}</a></p>",
        Esc(path),
        Esc(text)
    )
}

/// `05:12`; after midnight, the clock of the next day.
fn clock(seconds: u32) -> String {
    let minutes = seconds / 60;
    let night = if minutes >= 1_440 { "<sup>+1</sup>" } else { "" };
    format!("{:02}:{:02}{night}", minutes / 60 % 24, minutes % 60)
}

pub fn between(l: Language, hours: &Hours) -> String {
    let and = l.of("et", "en", "and");
    format!("{} {and} {}", clock(hours.first), clock(hours.last))
}

pub fn has_night(weeks: &[&Week]) -> bool {
    weeks.iter().flat_map(|w| w.iter().flatten()).any(|h| h.last >= 86_400)
}

/// The three cells of a row: first and last departure, and how many.
pub fn week_cells(l: Language, week: &Week, days: &[Option<Day>; 3]) -> String {
    let labels = day_labels(l);
    let cell = |(at, hours): (usize, &Option<Hours>)| {
        let label = labels[at];
        match hours {
            _ if days[at].is_none() => String::new(),
            None => format!("<td data-day=\"{label}\">{}</td>", l.of("aucun", "geen", "none")),
            Some(h) if h.count == 1 => {
                format!("<td data-day=\"{label}\">{} <small>(1)</small></td>", clock(h.first))
            }
            Some(h) => format!(
                "<td data-day=\"{label}\">{}\u{2009}–\u{2009}{} <small>({})</small></td>",
                clock(h.first),
                clock(h.last),
                number(l, h.count as usize)
            ),
        }
    };
    week.iter().enumerate().map(cell).collect()
}

pub fn day_labels(l: Language) -> [&'static str; 3] {
    l.of(
        ["Semaine", "Samedi", "Dimanche"],
        ["Weekdag", "Zaterdag", "Zondag"],
        ["Weekday", "Saturday", "Sunday"],
    )
}

/// Titles of these columns.
pub fn week_head(l: Language, days: &[Option<Day>; 3]) -> String {
    let labels = day_labels(l).into_iter().zip(days).filter(|(_, day)| day.is_some());
    labels.map(|(label, _)| format!("<th scope=\"col\">{label}</th>")).collect()
}

/// Which days these are, and how to read the figures.
pub fn week_note(l: Language, days: &[Option<Day>; 3], has_night: bool) -> String {
    let days: Vec<String> = days.iter().flatten().map(|d| long_date(l, *d)).collect();
    let days: Vec<&str> = days.iter().map(String::as_str).collect();
    let intro = l.of(
        "Premier et dernier départ, puis le nombre de départs entre parenthèses. Horaires prévus du",
        "Eerste en laatste vertrek, met het aantal vertrekken tussen haakjes. Dienstregeling van",
        "First and last departure, with the number of departures in brackets. Timetable of",
    );
    let night = if has_night {
        l.of(
            " <sup>+1</sup> : après minuit.",
            " <sup>+1</sup>: na middernacht.",
            " <sup>+1</sup>: after midnight.",
        )
    } else {
        ""
    };
    format!("<p class=\"note\">{intro} {}.{night}</p>", enumeration(l, &days))
}

/// Who publishes the data, and that we are someone else.
pub fn source(l: Language, profile: &Profile, dataset: Option<Day>) -> String {
    let dataset = dataset.map_or(String::new(), |day| {
        let of = l.of("données du", "gegevens van", "data of");
        format!(", {of} {}", time(l, day))
    });
    let name = Esc(profile.name);
    let text = l.of(
        format!("{APP_NAME} est un service indépendant, sans lien avec {name}. Site officiel :"),
        format!(
            "{APP_NAME} is een onafhankelijke dienst, niet verbonden met {name}. Officiële site:"
        ),
        format!("{APP_NAME} is independent and not connected with {name}. Official site:"),
    );
    format!(
        "<p class=\"note\">{text} <a href=\"{site}\" rel=\"noopener\">{site}</a>. {credit}{dataset} \
         (<a href=\"{data}\" rel=\"noopener\">{license}</a>).</p>",
        site = Esc(profile.website),
        credit = Esc(profile.credit),
        data = Esc(profile.data_url),
        license = Esc(profile.license),
    )
}

/// How the positions of a carrier are known. From what it publishes, never from
/// its name.
pub fn positions(l: Language, profile: &Profile) -> String {
    match (profile.capabilities.measured_positions, profile.capabilities.delays) {
        (true, true) => l
            .of(
            "mesurée par GPS et publiée par le transporteur",
            "gemeten met gps en gepubliceerd door de vervoerder",
            "measured by GPS and published by the operator",
        ).to_owned(),
        (true, false) => l
            .of(
            "publiée par le transporteur, en mètres depuis le dernier arrêt, sans retard",
            "gepubliceerd door de vervoerder, in meter vanaf de laatste halte, zonder vertraging",
            "published by the operator in metres from the last stop, without the delay",
        ).to_owned(),
        _ => l.of(
            format!("estimée par {APP_NAME} d’après l’horaire et le retard annoncé"),
            format!(
                "geschat door {APP_NAME} op basis van de dienstregeling en de gemelde vertraging"
            ),
            format!("estimated by {APP_NAME} from the timetable and the announced delay"),
        ),
    }
}
