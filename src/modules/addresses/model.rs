//! What a search finds.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Address,
    Street,
    Place,
}

#[derive(Clone, Debug)]
pub struct Hit {
    pub kind: Kind,
    pub label: String,
    pub municipality: String,
    pub postal_code: String,
    pub lat: f64,
    pub lon: f64,
    /// Lower is better, 0 is perfect. Usable to merge with stops.
    pub cost: u32,
}
