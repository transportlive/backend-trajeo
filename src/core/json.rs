//! Lists of an operator's JSON, bounded while they are read: an empty object
//! takes three bytes in a feed and some hundred in memory.

use std::fmt;
use std::marker::PhantomData;

use serde::Deserialize;
use serde::de::{DeserializeSeed, Deserializer, IgnoredAny, SeqAccess, Visitor};

/// Keeps the first elements of a list. The rest is read without being kept: a
/// text cut in the middle stays an error.
struct First<T> {
    most: usize,
    element: PhantomData<T>,
}

impl<'de, T: Deserialize<'de>> DeserializeSeed<'de> for First<T> {
    type Value = Vec<T>;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Vec<T>, D::Error> {
        deserializer.deserialize_seq(self)
    }
}

impl<'de, T: Deserialize<'de>> Visitor<'de> for First<T> {
    type Value = Vec<T>;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a list")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut list: A) -> Result<Vec<T>, A::Error> {
        let mut kept = Vec::new();
        while kept.len() < self.most {
            let Some(element) = list.next_element()? else { return Ok(kept) };
            kept.push(element);
        }
        while list.next_element::<IgnoredAny>()?.is_some() {}
        Ok(kept)
    }
}

/// For `#[serde(deserialize_with = "at_most::<_, _, 100>")]`.
pub fn at_most<'de, D, T, const MOST: usize>(deserializer: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    First { most: MOST, element: PhantomData }.deserialize(deserializer)
}

/// The first elements of a list written as text.
pub fn list<'a, T: Deserialize<'a>>(text: &'a str, most: usize) -> serde_json::Result<Vec<T>> {
    let mut input = serde_json::Deserializer::from_str(text);
    let kept = First { most, element: PhantomData }.deserialize(&mut input)?;
    input.end()?;
    Ok(kept)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_list_is_cut_and_still_read_to_its_end() {
        assert_eq!(list::<u8>("[1,2,3]", 2).unwrap(), [1, 2]);
        assert_eq!(list::<u8>("[1,2]", 2).unwrap(), [1, 2]);
        // What is not kept may be anything, as long as it is JSON.
        assert_eq!(list::<u8>(r#"[1,2,{"a":[]}]"#, 2).unwrap(), [1, 2]);
        assert!(list::<u8>("[1,2,3", 2).is_err());
        assert!(list::<u8>("[1,2]3", 2).is_err());
    }
}
