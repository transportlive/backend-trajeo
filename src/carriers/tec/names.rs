//! The operator writes the town in capitals: `LIEGE Place St-Lambert`.

use crate::core::names::{is_small, readable};

/// Kept in capitals.
const ACRONYMS: [&str; 27] = [
    "SNCB", "SNCV", "TEC", "CHU", "CHR", "CHM", "CHWAPI", "ULB", "CPAS", "INDSC", "ICET", "IATA",
    "IMMA", "ISMA", "IMTR", "ORES", "ATEA", "OTAN", "FEDASIL", "IFAPME", "ADEPS", "ITCAA", "CIBE",
    "AREVA", "XXV", "XIV", "III",
];

fn is_capital(word: &str) -> bool {
    word.chars().any(char::is_alphabetic) && !word.chars().any(char::is_lowercase)
}

/// `LA LOUVIERE Place Maugretout` becomes `La Louviere Place Maugretout`. After the
/// first word, a short one in capitals is rather an acronym: `ATH SNCB`, `LOTTERT N4`.
pub(super) fn town(name: &str) -> String {
    let mut in_town = true;
    let words = name.split(' ').enumerate().map(|(at, word)| {
        in_town &= is_capital(word);
        let letters = word.chars().filter(|c| c.is_alphabetic()).count();
        if !in_town || (at > 0 && letters <= 3 && !is_small(word)) {
            word.to_owned()
        } else if at > 0 && is_small(word) {
            word.to_lowercase()
        } else {
            readable(word, &ACRONYMS)
        }
    });
    words.collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::town;

    #[test]
    fn towns_become_readable() {
        for (raw, name) in [
            ("CHARLEROI Gare Centrale", "Charleroi Gare Centrale"),
            ("LIEGE Place St-Lambert", "Liege Place St-Lambert"),
            ("LA LOUVIERE Place Maugretout", "La Louviere Place Maugretout"),
            ("BRAINE-L'ALLEUD Rue Jean Volders", "Braine-l'Alleud Rue Jean Volders"),
            (
                "CHAPELLE-LEZ-HERLAIMONT Rue Cesar De Paepe",
                "Chapelle-lez-Herlaimont Rue Cesar De Paepe",
            ),
            ("NIL-ST-VINCENT Eglise", "Nil-St-Vincent Eglise"),
            ("LEUZE-EN-HAINAUT SNCB", "Leuze-en-Hainaut SNCB"),
            ("ATH Tir", "Ath Tir"),
            ("LOTTERT N40", "Lottert N40"),
            ("MONTIGNY-LE-TILLEUL S.N.C.B.", "Montigny-le-Tilleul S.N.C.B."),
            ("NAMUR Hôpital", "Namur Hôpital"),
            ("MERBES-STE-MARIERue des Alliés", "MERBES-STE-MARIERue des Alliés"),
            ("Namur - Eghezée", "Namur - Eghezée"),
            ("", ""),
        ] {
            assert_eq!(town(raw), name);
        }
    }
}
