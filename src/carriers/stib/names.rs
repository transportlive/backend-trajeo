//! The operator writes its names in capitals.

/// Written small inside a name.
const SMALL: [&str; 16] = [
    "de", "du", "des", "d", "l", "la", "le", "les", "et", "au", "aux", "sur", "en", "ter", "der",
    "aan",
];

/// Kept in capitals.
const ACRONYMS: [&str; 27] = [
    "UZ", "WTC", "VUB", "ULB", "UCL", "SNCB", "NMBS", "ICHEC", "CERIA", "COOVI", "RTBF", "VRT",
    "CHU", "AZ", "II", "III", "IV", "VI", "VII", "VIII", "XI", "XII", "XIII", "XIV", "XV", "ADEPS",
    "GJ",
];

fn capitalized(word: &str) -> String {
    let mut letters = word.chars();
    let first = letters.next().map(|c| c.to_uppercase().collect::<String>());
    first.unwrap_or_default() + &letters.as_str().to_lowercase()
}

/// `GARE DE L'OUEST` becomes `Gare de l'Ouest`. A name that already has small
/// letters is left as it is.
pub(super) fn readable(name: &str) -> String {
    if name.chars().any(char::is_lowercase) {
        return name.to_owned();
    }
    let mut out = String::with_capacity(name.len());
    let mut word = String::new();
    // After a separator between two names, the next word begins a name again.
    let mut begins = true;
    for letter in name.chars().chain([' ']) {
        if letter.is_alphanumeric() {
            word.push(letter);
            continue;
        }
        if !word.is_empty() {
            let small = word.to_lowercase();
            let elided = letter == '\'' && matches!(word.as_str(), "D" | "L");
            if ACRONYMS.contains(&word.as_str()) {
                out.push_str(&word);
            } else if !begins && SMALL.contains(&small.as_str()) && (word.len() > 1 || elided) {
                out.push_str(&small);
            } else {
                out.push_str(&capitalized(&word));
            }
            begins = false;
            word.clear();
        }
        out.push(letter);
        begins |= matches!(letter, '/' | '(') || out.ends_with(" - ");
    }
    out.pop();
    out
}

#[cfg(test)]
mod tests {
    use super::readable;

    #[test]
    fn names_become_readable() {
        for (raw, name) in [
            ("GARE DE L'OUEST - STOCKEL", "Gare de l'Ouest - Stockel"),
            ("DE BROUCKERE", "De Brouckere"),
            ("SIMONIS - DE BROUCKERE", "Simonis - De Brouckere"),
            ("CIM. D'IXELLES", "Cim. d'Ixelles"),
            ("PLACE V. HORTA", "Place V. Horta"),
            ("LEOPOLD III", "Leopold III"),
            ("UZ BRUSSEL", "UZ Brussel"),
            ("ROI BAUDOUIN", "Roi Baudouin"),
            ("STALLE (P)", "Stalle (P)"),
            ("BD INVALIDES/R TROIS PONTS", "Bd Invalides/R Trois Ponts"),
            ("JOSEPH.-CHARLOTTE", "Joseph.-Charlotte"),
            ("GRAND'ROUTE", "Grand'Route"),
            ("1 - Rue de la Loi", "1 - Rue de la Loi"),
            ("HÔPITAL ÉRASME", "Hôpital Érasme"),
            ("", ""),
        ] {
            assert_eq!(readable(raw), name);
        }
    }
}
