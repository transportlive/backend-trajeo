//! Sentences of the notifications, in each language of the app.

/// French for a language that has no sentences here.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Language {
    #[default]
    Fr,
    Nl,
    En,
}

impl Language {
    /// Also what the operators call it, for their own words.
    pub fn code(self) -> &'static str {
        match self {
            Self::Fr => "fr",
            Self::Nl => "nl",
            Self::En => "en",
        }
    }

    pub fn late(self, minutes: i64) -> String {
        match self {
            Self::Fr => format!("retard {minutes} min"),
            Self::Nl => format!("{minutes} min te laat"),
            Self::En => format!("{minutes} min late"),
        }
    }

    pub fn cancelled(self, clock: &str) -> String {
        match self {
            Self::Fr => format!("départ de {clock} supprimé"),
            Self::Nl => format!("vertrek van {clock} afgeschaft"),
            Self::En => format!("{clock} departure cancelled"),
        }
    }

    pub fn skipped(self, clock: &str) -> String {
        match self {
            Self::Fr => format!("départ de {clock}, arrêt non desservi"),
            Self::Nl => format!("vertrek van {clock}, halte niet bediend"),
            Self::En => format!("{clock} departure, stop not served"),
        }
    }

    pub fn line(self, number: &str, headline: &str) -> String {
        match self {
            Self::Fr => format!("Ligne {number} : {headline}"),
            Self::Nl => format!("Lijn {number}: {headline}"),
            Self::En => format!("Line {number}: {headline}"),
        }
    }

    pub fn towards(self, headsign: &str) -> String {
        match self {
            Self::Fr => format!("Vers {headsign}"),
            Self::Nl => format!("Richting {headsign}"),
            Self::En => format!("Towards {headsign}"),
        }
    }

    pub fn alert(self) -> &'static str {
        match self {
            Self::Fr => "Trajeo : alerte sur vos suivis",
            Self::Nl => "Trajeo: melding over wat u volgt",
            Self::En => "Trajeo: alert about what you follow",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_language_has_its_own_sentences() {
        let all = [Language::Fr, Language::Nl, Language::En].map(|l| {
            let headline = l.cancelled("08:30");
            [l.line("4", &headline), l.towards("Parc"), l.late(6), l.skipped("08:30")]
        });
        assert_eq!(all[1][0], "Lijn 4: vertrek van 08:30 afgeschaft");
        assert_eq!(all[2][0], "Line 4: 08:30 departure cancelled");
        for at in 0..4 {
            assert!(all[0][at] != all[1][at] && all[1][at] != all[2][at]);
        }
    }
}
