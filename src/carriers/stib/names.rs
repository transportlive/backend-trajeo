//! The operator writes its names in capitals.

use crate::core::names;

/// Kept in capitals.
const ACRONYMS: [&str; 27] = [
    "UZ", "WTC", "VUB", "ULB", "UCL", "SNCB", "NMBS", "ICHEC", "CERIA", "COOVI", "RTBF", "VRT",
    "CHU", "AZ", "II", "III", "IV", "VI", "VII", "VIII", "XI", "XII", "XIII", "XIV", "XV", "ADEPS",
    "GJ",
];

pub(super) fn readable(name: &str) -> String {
    names::readable(name, &ACRONYMS)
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
