//! The main towns, chosen by hand: the largest ones and the usual places to
//! change. Centre and radius are ours; they only select stops.

use super::model::Language;
use super::paths::slug;

pub struct Town {
    /// In French, Dutch and English.
    names: [&'static str; 3],
    pub lat: f64,
    pub lon: f64,
    pub radius: f64,
}

const fn town(names: [&'static str; 3], lat: f64, lon: f64, radius: f64) -> Town {
    Town { names, lat, lon, radius }
}

pub static TOWNS: [Town; 30] = [
    town(["Bruxelles", "Brussel", "Brussels"], 50.8467, 4.3525, 7_000.0),
    town(["Anvers", "Antwerpen", "Antwerp"], 51.2194, 4.4025, 6_000.0),
    town(["Gand", "Gent", "Ghent"], 51.0500, 3.7250, 5_000.0),
    town(["Charleroi", "Charleroi", "Charleroi"], 50.4108, 4.4446, 4_500.0),
    town(["Liège", "Luik", "Liège"], 50.6326, 5.5797, 5_000.0),
    town(["Bruges", "Brugge", "Bruges"], 51.2093, 3.2247, 4_500.0),
    town(["Namur", "Namen", "Namur"], 50.4669, 4.8675, 4_000.0),
    town(["Louvain", "Leuven", "Leuven"], 50.8798, 4.7005, 4_000.0),
    town(["Mons", "Bergen", "Mons"], 50.4542, 3.9523, 4_000.0),
    town(["Malines", "Mechelen", "Mechelen"], 51.0259, 4.4776, 4_000.0),
    town(["Alost", "Aalst", "Aalst"], 50.9378, 4.0410, 3_500.0),
    town(["La Louvière", "La Louvière", "La Louvière"], 50.4797, 4.1873, 4_000.0),
    town(["Hasselt", "Hasselt", "Hasselt"], 50.9307, 5.3378, 4_000.0),
    town(["Courtrai", "Kortrijk", "Kortrijk"], 50.8279, 3.2649, 4_000.0),
    town(["Saint-Nicolas (Flandre)", "Sint-Niklaas", "Sint-Niklaas"], 51.1651, 4.1437, 3_500.0),
    town(["Ostende", "Oostende", "Ostend"], 51.2258, 2.9195, 4_000.0),
    town(["Tournai", "Doornik", "Tournai"], 50.6056, 3.3879, 3_500.0),
    town(["Genk", "Genk", "Genk"], 50.9661, 5.5021, 4_000.0),
    town(["Roulers", "Roeselare", "Roeselare"], 50.9465, 3.1227, 3_500.0),
    town(["Verviers", "Verviers", "Verviers"], 50.5903, 5.8627, 3_500.0),
    town(["Mouscron", "Moeskroen", "Mouscron"], 50.7434, 3.2139, 3_500.0),
    town(["Louvain-la-Neuve", "Louvain-la-Neuve", "Louvain-la-Neuve"], 50.6683, 4.6118, 3_000.0),
    town(["Wavre", "Waver", "Wavre"], 50.7159, 4.6128, 3_000.0),
    town(["Nivelles", "Nijvel", "Nivelles"], 50.5979, 4.3285, 3_000.0),
    town(["Turnhout", "Turnhout", "Turnhout"], 51.3225, 4.9447, 3_500.0),
    town(["Termonde", "Dendermonde", "Dendermonde"], 51.0285, 4.1010, 3_000.0),
    town(["Huy", "Hoei", "Huy"], 50.5190, 5.2400, 3_000.0),
    town(["Arlon", "Aarlen", "Arlon"], 49.6837, 5.8168, 3_000.0),
    town(["Dinant", "Dinant", "Dinant"], 50.2606, 4.9122, 2_500.0),
    town(["Eupen", "Eupen", "Eupen"], 50.6279, 6.0365, 3_000.0),
];

impl Town {
    pub fn name(&self, language: Language) -> &'static str {
        let [fr, nl, en] = self.names;
        language.of(fr, nl, en)
    }

    pub fn slug(&self, language: Language) -> String {
        slug(self.name(language))
    }

    pub fn has(&self, lat: f64, lon: f64) -> bool {
        crate::core::geo::distance(self.lat, self.lon, lat, lon) <= self.radius
    }
}

pub fn find(language: Language, slug: &str) -> Option<&'static Town> {
    TOWNS.iter().find(|t| t.slug(language) == slug)
}

/// The town around a point: the one whose centre is closest for its size.
pub fn around(lat: f64, lon: f64) -> Option<&'static Town> {
    let share = |t: &Town| crate::core::geo::distance(t.lat, t.lon, lat, lon) / t.radius;
    TOWNS.iter().filter(|t| t.has(lat, lon)).min_by(|a, b| share(a).total_cmp(&share(b)))
}
