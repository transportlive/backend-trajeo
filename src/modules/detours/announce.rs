//! Detours in the words of the operators.

use std::sync::Arc;

use super::detector::branch::Branch;
use super::detector::geometry::to_line;
use super::model::{Announcement, Detour, Notice};
use crate::carriers::model::Alert;
use crate::core::text::normalize;
use crate::timetable::Timetable;

/// `DETOUR` in GTFS-realtime.
const DETOUR: u32 = 4;
/// French and Dutch are written by the operators; German by one of them.
const WORDS: [&str; 9] = [
    "deviation",
    "devie",
    "devies",
    "deviee",
    "deviees",
    "itineraire",
    "omleiding",
    "omgeleid",
    "umleitung",
];
/// The line goes back to its way.
const ENDINGS: [&str; 4] =
    ["itineraire habituel", "fin de la deviation", "fin de deviation", "einde omleiding"];
/// A stop of an alert this close to the part left out is about it, metres.
const SAME_PLACE: f64 = 150.0;
const MAX_NOTICES: usize = 3;
pub const MAX_ANNOUNCEMENTS: usize = 300;

pub fn is_detour(alert: &Alert) -> bool {
    let is_said = |text: &str| {
        let text = normalize(text);
        let has =
            |words: &[&str]| words.iter().any(|w| format!(" {text} ").contains(&format!(" {w} ")));
        (has(&WORDS), has(&ENDINGS))
    };
    let languages = alert.header.0.iter().chain(alert.description.0.iter());
    let found = languages.map(|(_, text)| is_said(text));
    let (is_detour, is_end) = found.fold((false, false), |a, b| (a.0 || b.0, a.1 || b.1));
    !is_end && (is_detour || alert.effect == DETOUR)
}

/// The alerts that announce a detour now.
pub fn current(alerts: &[Arc<Alert>], now: i64) -> Vec<Arc<Alert>> {
    alerts.iter().filter(|a| a.is_active(now) && is_detour(a)).cloned().collect()
}

fn names_line(alert: &Alert, branch: &Branch) -> bool {
    branch.lines.iter().any(|(line, _)| alert.routes.contains(&line.route_id))
}

/// Does the alert name a stop of the part left out?
fn is_there(t: &Timetable, alert: &Alert, skipped: &[crate::core::geo::Point5]) -> bool {
    alert
        .stops
        .iter()
        .filter_map(|id| t.find_stop(id))
        .any(|stop| to_line(t.stops[stop as usize].point(), skipped).0 <= SAME_PLACE)
}

/// Do these alerts speak of this place?
pub fn is_announced(t: &Timetable, alerts: &[Arc<Alert>], branch: &Branch) -> bool {
    let mut about = alerts.iter().filter(|a| names_line(a, branch)).peekable();
    if about.peek().is_none() {
        return false;
    }
    let skipped = branch.skipped();
    about.any(|a| is_there(t, a, &skipped))
}

/// What the operator says of a detour: first what is about the same place.
pub fn notices(t: &Timetable, alerts: &[Arc<Alert>], detour: &Detour) -> Vec<Notice> {
    let names_line = |a: &&Arc<Alert>| {
        detour.ways.iter().flat_map(|w| &w.lines).any(|(l, _)| a.routes.contains(&l.route_id))
    };
    let mut found: Vec<Notice> = alerts
        .iter()
        .filter(names_line)
        .map(|alert| Notice {
            alert: alert.clone(),
            is_same_place: detour.ways.iter().any(|w| is_there(t, alert, &w.skipped)),
        })
        .collect();
    // One that names stops, all of them elsewhere, is about something else.
    found.retain(|notice| notice.is_same_place || notice.alert.stops.is_empty());
    found.sort_by_key(|notice| !notice.is_same_place);
    found.truncate(MAX_NOTICES);
    found
}

/// Those of the operators whose vehicles cannot be observed.
pub fn announcements(
    t: &Timetable,
    alerts: &[Arc<Alert>],
    is_observed: impl Fn(&str) -> bool,
) -> Vec<Announcement> {
    let unseen = alerts.iter().filter(|a| !is_observed(a.carrier) && !a.routes.is_empty());
    unseen
        .take(MAX_ANNOUNCEMENTS)
        .map(|alert| Announcement {
            alert: alert.clone(),
            stops: alert.stops.iter().filter_map(|id| t.find_stop(id)).collect(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::carriers::model::Localized;

    fn alert(language: &str, text: &str, effect: u32) -> Alert {
        let header = Localized([(language.to_owned(), text.to_owned())].into());
        Alert { header, effect, ..Alert::default() }
    }

    #[test]
    fn wordings() {
        for text in [
            "Luttre | Déviation | Ligne 167",
            "Tram 7 dévié entre Heysel et Meiser via Bockstael",
            "Les autobus sont déviés en direction du centre",
            "L'itinéraire de la ligne 4 est modifié",
        ] {
            assert!(is_detour(&alert("fr", text, 9)), "{text}");
        }
        assert!(is_detour(&alert("nl", "Omleiding Kerkstraat", 9)));
        assert!(is_detour(&alert("nl", "Bus 3 is omgeleid.", 9)));
        assert!(is_detour(&alert("fr", "Travaux", 4)));
        for text in [
            "Reprise de l'itinéraire habituel | Lignes 29 et 39",
            "Fin de la déviation rue Haute",
            "Arrêt déplacé",
        ] {
            assert!(!is_detour(&alert("fr", text, 9)), "{text}");
        }
    }
}
