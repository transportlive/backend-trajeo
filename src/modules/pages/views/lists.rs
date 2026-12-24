//! Lists of the lines and stops of a carrier: the way of a reader, and of a
//! robot, to each of their pages.

use super::{carrier_path, counted, line_sign, number};
use crate::carriers::model::Profile;
use crate::modules::pages::content;
use crate::modules::pages::escape::Esc;
use crate::modules::pages::facts::carrier::{Listed, Stop};
use crate::modules::pages::facts::{Sign, language_of};
use crate::modules::pages::model::{Document, Link};
use crate::modules::pages::paths;

pub fn lines(p: &Profile, all: &[Listed]) -> Document {
    let l = language_of(p);
    let path = paths::carrier_lines(l, &paths::slug(p.name));
    let title = l.of(
        format!("Lignes {} : liste et horaires", p.name),
        format!("Lijnen van {}: lijst en dienstregeling", p.name),
        format!("Lines of {}: list and timetables", p.name),
    );
    let count =
        counted(l, all.len(), l.of("ligne", "lijn", "line"), l.of("lignes", "lijnen", "lines"));
    let intro = l.of(
        format!("{count} qui roulent toute la journée un jour de semaine. Les services scolaires et de renfort sont dans l’application."),
        format!("{count} die op een weekdag de hele dag rijden. Schoolritten en versterkingen staan in de app."),
        format!("{count} that run all day on a weekday. School and extra services are in the app."),
    );
    let mut body =
        format!("<h1>{}</h1><p class=\"lead\">{intro}</p><ul class=\"lines\">", Esc(&title));
    for line in all {
        let sign =
            Sign { number: line.link.text.clone(), kind: line.kind, page: Some(line.link.clone()) };
        body += &format!("<li>{} {}</li>", line_sign(l, &sign), Esc(&line.long_name));
    }
    body += "</ul>";
    list(p, path, title, intro, l.of("Lignes", "Lijnen", "Lines").to_owned(), body, !all.is_empty())
}

/// `stops` are those of one letter, `letters` all those that exist.
pub fn stops(p: &Profile, letter: char, mut stops: Vec<Stop>, letters: &[char]) -> Document {
    let l = language_of(p);
    let slug = paths::slug(p.name);
    let shown = |c: char| if c == '0' { "0-9".to_owned() } else { c.to_uppercase().to_string() };
    let title = l.of(
        format!("Arrêts {} : lettre {}", p.name, shown(letter)),
        format!("Haltes van {}: letter {}", p.name, shown(letter)),
        format!("Stops of {}: letter {}", p.name, shown(letter)),
    );
    let (count, name) = (number(l, stops.len()), p.name);
    let intro = l.of(
        format!("{count} arrêts importants de {name} dont le nom commence par {}, avec leurs lignes et horaires.", shown(letter)),
        format!("{count} belangrijke haltes van {name} waarvan de naam begint met {}, met lijnen en dienstregeling.", shown(letter)),
        format!("{count} important stops of {name} whose name begins with {}, with lines and timetables.", shown(letter)),
    );
    stops.sort_by(|a, b| a.link.text.cmp(&b.link.text));
    let mut body = format!(
        "<h1>{}</h1><p class=\"lead\">{}</p><ul class=\"columns\">",
        Esc(&title),
        Esc(&intro)
    );
    for stop in &stops {
        let lines = counted(
            l,
            stop.lines.into(),
            l.of("ligne", "lijn", "line"),
            l.of("lignes", "lijnen", "lines"),
        );
        body += &format!("<li>{} <small>{lines}</small></li>", super::anchor(&stop.link));
    }
    body += "</ul><ul class=\"tags\">";
    for other in letters {
        let path = paths::carrier_stops(l, &slug, *other);
        body += &format!("<li><a href=\"{path}\">{}</a></li>", shown(*other));
    }
    body += "</ul>";
    let path = paths::carrier_stops(l, &slug, letter);
    list(p, path, title, intro, shown(letter), body, !stops.is_empty())
}

fn list(
    p: &Profile,
    path: String,
    title: String,
    description: String,
    short: String,
    body: String,
    is_indexed: bool,
) -> Document {
    let l = language_of(p);
    Document {
        language: l,
        alternates: Vec::new(),
        title,
        description,
        trail: vec![
            content::home(l),
            Link::new(p.name, carrier_path(l, p)),
            Link::new(short, &*path),
        ],
        is_indexed,
        updated: None,
        body: body + &super::source(l, p, None),
        data: Vec::new(),
        path,
    }
}
