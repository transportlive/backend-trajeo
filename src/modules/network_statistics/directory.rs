//! The lines, each under a number that never changes.
//!
//! The ids of the operators do: some hold the version of the timetable. A line
//! that comes back under a new id keeps its number when there is no doubt that it
//! is the same one; otherwise it starts a new history.

use std::collections::{HashMap, HashSet};

use tracing::warn;

use super::container::{read_size, read_text, write_text};
use super::model::{LineInfo, Series};
use crate::core::files::{ReadError, ReadResult};
use crate::core::geo::write_varint;

/// Old ids that still lead to a line.
const MAX_IDS: usize = 12;
/// More lines than any country has.
pub(super) const MAX_LINES: usize = 200_000;

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub series: Series,
    /// The last one is in use, or was.
    pub ids: Vec<String>,
    pub short_name: String,
    pub long_name: String,
}

impl Line {
    pub fn id(&self) -> &str {
        self.ids.last().map_or("", String::as_str)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Directory {
    lines: Vec<Line>,
    by_id: HashMap<String, u32>,
    /// Timetable whose lines are all known.
    version: String,
}

/// The id without the version at its end: `H2133` for `H2133-24291`.
fn stem(id: &str) -> Option<&str> {
    let (stem, version) = id.rsplit_once(['-', '_'])?;
    let is_number = !version.is_empty() && version.bytes().all(|b| b.is_ascii_digit());
    (is_number && !stem.is_empty()).then_some(stem)
}

impl Directory {
    /// When the list is lost for good: the new lines get numbers that no month has
    /// used, so that the figures of one never go to another.
    pub fn after(count: usize) -> Self {
        let nameless = Line {
            series: Series { carrier: String::new(), kind: String::new() },
            ids: Vec::new(),
            short_name: String::new(),
            long_name: String::new(),
        };
        Self { lines: vec![nameless; count.min(MAX_LINES)], ..Self::default() }
    }

    pub fn version(&self) -> &str {
        &self.version
    }

    pub fn count(&self) -> usize {
        self.lines.len()
    }

    pub fn find(&self, id: &str) -> Option<u32> {
        self.by_id.get(id).copied()
    }

    pub fn line(&self, number: u32) -> Option<&Line> {
        self.lines.get(number as usize).filter(|line| !line.ids.is_empty())
    }

    /// Takes over the lines of a new timetable.
    pub fn update(&mut self, version: &str, infos: &[LineInfo]) {
        let present: HashSet<&str> = infos.iter().map(|info| info.id.as_str()).collect();
        // A carrier without a timetable today has not lost its lines.
        let carriers: HashSet<&str> = infos.iter().map(|info| info.carrier.as_str()).collect();
        let gone = |line: &Line| {
            carriers.contains(line.series.carrier.as_str())
                && !line.ids.iter().any(|id| present.contains(id.as_str()))
        };
        let mut free: Vec<u32> =
            (0u32..).zip(&self.lines).filter(|(_, l)| gone(l)).map(|p| p.0).collect();
        let mut new = Vec::new();
        for info in infos {
            match self.find(&info.id) {
                Some(number) => self.rename(number, info),
                None => new.push(info),
            }
        }
        // First the lines that only changed version, then those with the same name.
        let same_stem = |line: &Line, info: &LineInfo| {
            stem(line.id()).is_some_and(|known| Some(known) == stem(&info.id))
        };
        let same_name = |line: &Line, info: &LineInfo| line.long_name == info.long_name;
        self.adopt(&mut new, &mut free, &same_stem);
        self.adopt(&mut new, &mut free, &same_name);
        // Beyond, the file would be refused at the next start.
        let room = MAX_LINES.saturating_sub(self.lines.len());
        if new.len() > room {
            warn!(left_out = new.len() - room, "too many lines, the last ones are not counted");
        }
        for info in new.into_iter().take(room) {
            self.push(Line {
                series: Series { carrier: info.carrier.clone(), kind: info.kind.clone() },
                ids: vec![info.id.clone()],
                short_name: info.short_name.clone(),
                long_name: info.long_name.clone(),
            });
        }
        version.clone_into(&mut self.version);
    }

    /// Gives to each new id the only line without id that is like it, when it is
    /// also the only one to be like that line.
    fn adopt(
        &mut self,
        new: &mut Vec<&LineInfo>,
        free: &mut Vec<u32>,
        is_like: &dyn Fn(&Line, &LineInfo) -> bool,
    ) {
        type Key<'a> = (&'a str, &'a str, &'a str);
        let mut by_name: HashMap<Key, Vec<u32>> = HashMap::new();
        for number in free.iter() {
            let line = &self.lines[*number as usize];
            let key = (&*line.series.carrier, &*line.series.kind, &*line.short_name);
            by_name.entry(key).or_default().push(*number);
        }
        let mut claims: HashMap<u32, Vec<usize>> = HashMap::new();
        for (at, info) in new.iter().enumerate() {
            let candidates = by_name.get(&(&*info.carrier, &*info.kind, &*info.short_name));
            let like = |n: &&u32| is_like(&self.lines[**n as usize], info);
            let mut found = candidates.into_iter().flatten().filter(like);
            if let (Some(number), None) = (found.next(), found.next()) {
                claims.entry(*number).or_default().push(at);
            }
        }
        claims.retain(|_, claimants| claimants.len() == 1);
        for (number, claimants) in &claims {
            let info = new[claimants[0]];
            self.by_id.insert(info.id.clone(), *number);
            self.lines[*number as usize].ids.push(info.id.clone());
            self.rename(*number, info);
        }
        let taken: HashSet<usize> = claims.values().map(|claimants| claimants[0]).collect();
        let mut at = 0..;
        new.retain(|_| at.next().is_some_and(|at| !taken.contains(&at)));
        free.retain(|number| !claims.contains_key(number));
    }

    fn rename(&mut self, number: u32, info: &LineInfo) {
        let line = &mut self.lines[number as usize];
        info.short_name.clone_into(&mut line.short_name);
        info.long_name.clone_into(&mut line.long_name);
        // An old id can come back.
        if let Some(at) = line.ids.iter().position(|id| *id == info.id) {
            let id = line.ids.remove(at);
            line.ids.push(id);
        }
        while line.ids.len() > MAX_IDS {
            let old = line.ids.remove(0);
            self.by_id.remove(&old);
        }
    }

    fn push(&mut self, line: Line) {
        let number = self.lines.len() as u32;
        self.by_id.extend(line.ids.iter().map(|id| (id.clone(), number)));
        self.lines.push(line);
    }

    pub fn write(&self) -> Vec<u8> {
        let mut out = Vec::new();
        write_text(&mut out, &self.version);
        write_varint(&mut out, self.lines.len() as u64);
        for line in &self.lines {
            let series = &line.series;
            for text in [&series.carrier, &series.kind, &line.short_name, &line.long_name] {
                write_text(&mut out, text);
            }
            write_varint(&mut out, line.ids.len() as u64);
            line.ids.iter().for_each(|id| write_text(&mut out, id));
        }
        out
    }

    pub fn read(bytes: &[u8]) -> ReadResult<Self> {
        Self::parse(&mut &bytes[..]).ok_or(ReadError::Damaged("list of lines"))
    }

    fn parse(input: &mut &[u8]) -> Option<Self> {
        let mut directory = Self { version: read_text(input)?, ..Self::default() };
        let count = read_size(input).filter(|count| *count <= MAX_LINES)?;
        for _ in 0..count {
            let series = Series { carrier: read_text(input)?, kind: read_text(input)? };
            let (short_name, long_name) = (read_text(input)?, read_text(input)?);
            let ids = (0..read_size(input)?).map(|_| read_text(input)).collect::<Option<_>>()?;
            directory.push(Line { series, ids, short_name, long_name });
        }
        Some(directory)
    }
}
