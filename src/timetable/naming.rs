//! From the ids of an operator to ours: `gt:tec:58083581-A` becomes
//! `tec:58083581-A`. Every id starts with its carrier, so that several networks
//! can be merged.

use sha2::{Digest, Sha256};

use super::model::NONE;

/// How the trips of a carrier are named, and kept in memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TripIds {
    /// Kept as they are: a number and a text shared by many trips.
    Text,
    /// Large whole numbers.
    Decimal,
    /// Long texts, replaced by 64 bits of their SHA-256.
    Hashed,
}

impl From<u32> for TripIds {
    fn from(value: u32) -> Self {
        [Self::Text, Self::Decimal, Self::Hashed].get(value as usize).copied().unwrap_or(Self::Text)
    }
}

impl TripIds {
    /// Reads our id, without the carrier, when it holds in 64 bits.
    pub fn parse(self, local: &str) -> Option<u64> {
        let value = match self {
            Self::Text => return None,
            Self::Decimal => local.parse().ok()?,
            Self::Hashed => u64::from_str_radix(local, 16).ok()?,
        };
        (self.write(value) == local).then_some(value)
    }

    pub fn write(self, value: u64) -> String {
        match self {
            Self::Hashed => format!("{value:016x}"),
            _ => value.to_string(),
        }
    }
}

/// The two halves of a wide id.
pub fn wide(value: u64) -> (u32, u32) {
    ((value >> 32) as u32, value as u32)
}

pub fn hash64(bytes: &[u8]) -> u64 {
    let digest = Sha256::digest(bytes);
    u64::from_be_bytes(std::array::from_fn(|i| digest[i]))
}

/// Splits `58083581-H_2027-Mercredi-01` into its number and suffix. The number is
/// `NONE` when the id has another form; the suffix then holds the whole id.
pub fn split_trip_id(id: &str) -> (u32, &str) {
    if let Some((number, suffix)) = id.split_once('-')
        && !number.starts_with('0')
        && !number.starts_with('+')
        && let Ok(value) = number.parse::<u32>()
        && value != NONE
    {
        return (value, suffix);
    }
    (NONE, id)
}

/// Names used by one operator.
#[derive(Clone, Copy, Debug)]
pub struct Naming {
    /// Our id of the carrier.
    pub carrier: &'static str,
    /// Its name inside the ids of its files; empty when they have no prefix.
    pub feed: &'static str,
    pub trip_ids: TripIds,
}

impl Naming {
    /// Removes the prefix of the feed: `gr:tec:H2133` and `tec:s-x` lose it.
    pub fn local<'a>(&self, id: &'a str) -> &'a str {
        if self.feed.is_empty() {
            return id;
        }
        let mut rest = id;
        if let Some((head, tail)) = rest.split_once(':')
            && head.len() == 2
            && (head.starts_with('g') || head.starts_with('r'))
        {
            rest = tail;
        }
        rest.strip_prefix(self.feed).and_then(|r| r.strip_prefix(':')).unwrap_or(rest)
    }

    /// Our id of a route, a stop or an alert.
    pub fn id(&self, id: &str) -> String {
        format!("{}:{}", self.carrier, self.local(id))
    }

    pub fn trip(&self, id: &str) -> String {
        match self.trip_ids {
            TripIds::Hashed => {
                let hash = hash64(self.local(id).as_bytes());
                format!("{}:{}", self.carrier, self.trip_ids.write(hash))
            }
            _ => self.id(id),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEC: Naming = Naming { carrier: "tec", feed: "tec", trip_ids: TripIds::Text };

    #[test]
    fn prefixes_are_replaced() {
        assert_eq!(TEC.id("gr:tec:H2133-24291"), "tec:H2133-24291");
        assert_eq!(TEC.id("tec:s-poulseureglise"), "tec:s-poulseureglise");
        assert_eq!(TEC.id("H2133-24291"), "tec:H2133-24291");
        let train = Naming { carrier: "sncb", feed: "nmbssncb", ..TEC };
        assert_eq!(train.trip("gt:nmbssncb:88____:049::82:9"), "sncb:88____:049::82:9");
        let bare = Naming { carrier: "stib", feed: "", ..TEC };
        assert_eq!(bare.id("0470F"), "stib:0470F");
    }

    #[test]
    fn trip_ids_split_without_loss() {
        assert_eq!(split_trip_id("58083581-H_2027-01"), (58_083_581, "H_2027-01"));
        assert_eq!(split_trip_id("0123-A"), (NONE, "0123-A"));
        assert_eq!(split_trip_id("night"), (NONE, "night"));
        assert_eq!(split_trip_id("99999999999-A"), (NONE, "99999999999-A"));
    }

    #[test]
    fn wide_ids_have_one_spelling() {
        let decimal = TripIds::Decimal;
        assert_eq!(decimal.parse("133342845335284001"), Some(133_342_845_335_284_001));
        assert_eq!((decimal.parse("012"), decimal.parse("+12")), (None, None));
        assert_eq!(TripIds::Hashed.parse("00000000000000ff"), Some(255));
        assert_eq!(
            (TripIds::Hashed.parse("ff"), TripIds::Hashed.parse("00000000000000FF")),
            (None, None)
        );
    }

    #[test]
    fn long_ids_get_a_fixed_size() {
        let naming = Naming { carrier: "delijn", feed: "delijn", trip_ids: TripIds::Hashed };
        let id = naming.trip("gt:delijn:1001_100_134_3ANTRAM-32_a58628beaaef9dbf");
        assert_eq!(id.len(), "delijn:".len() + 16);
        assert_eq!(id, naming.trip("1001_100_134_3ANTRAM-32_a58628beaaef9dbf"));
        assert_ne!(id, naming.trip("1001_100_134_3ANTRAM-32_a58628beaaef9dbe"));
    }
}
