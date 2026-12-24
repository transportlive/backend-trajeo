//! Two files. `current.json`: the detours in progress, without anything about
//! single trips. `habits.zst`: which parts of the lines are really driven.
//!
//! ```text
//! habits: "NVH1", then for each shape: its hash, 8 bytes; its number of cells,
//! 2 bytes; one byte for each cell. Little endian, compressed as a whole.
//! ```

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tracing::warn;

use super::detector::branch::Branch;
use super::detector::habits::{Habits, MAX_SHAPES};
use super::model::{LineKey, State};
use crate::core::files::{ReadResult, compress, decompress, intact, present, write_atomic};
use crate::core::geo::Point5;

const MAGIC: &[u8; 4] = b"NVH1";
/// 40,000 shapes of 40 km, and more.
const MAX_HABITS: usize = 32 << 20;
const MAX_POINTS: usize = 5_000;

#[derive(Serialize, Deserialize)]
struct SavedLine {
    route: String,
    direction: u32,
    headsign: String,
}

#[derive(Serialize, Deserialize)]
struct SavedBranch {
    detour: u64,
    demo: bool,
    state: String,
    first: i64,
    last: i64,
    ended: Option<i64>,
    trips: u32,
    exit: (f64, f64),
    back: (f64, f64),
    reference: Vec<(i32, i32)>,
    path: Vec<(i32, i32)>,
    lines: Vec<SavedLine>,
}

pub struct Files {
    current: PathBuf,
    habits: PathBuf,
}

fn pairs(points: &[Point5]) -> Vec<(i32, i32)> {
    points.iter().map(|p| (p.lat, p.lon)).collect()
}

fn points(pairs: &[(i32, i32)]) -> Vec<Point5> {
    pairs.iter().map(|&(lat, lon)| Point5 { lat, lon }).collect()
}

impl From<&Branch> for SavedBranch {
    fn from(b: &Branch) -> Self {
        let line = |(line, headsign): &(LineKey, String)| SavedLine {
            route: line.route_id.clone(),
            direction: line.direction,
            headsign: headsign.clone(),
        };
        Self {
            detour: b.detour,
            demo: b.is_demo,
            state: b.state.name().to_owned(),
            first: b.first,
            last: b.last,
            ended: b.ended,
            trips: b.trips,
            exit: b.exit,
            back: b.back,
            reference: pairs(&b.reference),
            path: pairs(&b.path),
            lines: b.lines.iter().map(line).collect(),
        }
    }
}

impl SavedBranch {
    /// `None` when it makes no sense: the file may come from another version.
    fn restore(self) -> Option<Branch> {
        let is_size = |points: &[(i32, i32)]| (2..=MAX_POINTS).contains(&points.len());
        let is_ordered = self.exit.0 >= 0.0 && self.exit.0 < self.back.1;
        if self.detour == 0 || !is_ordered || !is_size(&self.reference) || !is_size(&self.path) {
            return None;
        }
        let states = [State::Active, State::Ending, State::Unknown, State::Over];
        let state = states.into_iter().find(|s| s.name() == self.state)?;
        let mut branch = Branch::restored(points(&self.reference), self.exit, self.back);
        branch.detour = self.detour;
        branch.is_demo = self.demo;
        branch.state = state;
        branch.first = self.first;
        branch.last = self.last;
        branch.ended = self.ended;
        branch.trips = self.trips;
        branch.is_known = true;
        branch.path = points(&self.path);
        branch.lines = self
            .lines
            .into_iter()
            .map(|l| (LineKey { route_id: l.route, direction: l.direction }, l.headsign))
            .collect();
        Some(branch)
    }
}

impl Files {
    pub fn open(dir: &Path) -> std::io::Result<Self> {
        fs::create_dir_all(dir)?;
        Ok(Self { current: dir.join("current.json"), habits: dir.join("habits.zst") })
    }

    /// A damaged file only costs what it held: the detours are found again.
    pub fn load(&self) -> (Vec<Branch>, Habits) {
        let branches = present(self.read_current()).unwrap_or_else(|error| {
            warn!(%error, "detours in progress lost");
            None
        });
        let habits = present(self.read_habits()).unwrap_or_else(|error| {
            warn!(%error, "habits of the lines lost");
            None
        });
        (branches.unwrap_or_default(), habits.unwrap_or_default())
    }

    fn read_current(&self) -> ReadResult<Vec<Branch>> {
        let saved: Option<Vec<SavedBranch>> =
            serde_json::from_slice(&fs::read(&self.current)?).ok();
        intact(saved.is_some(), "not a list of detours")?;
        let saved = saved.unwrap_or_default().into_iter().take(1_000);
        Ok(saved.filter_map(SavedBranch::restore).collect())
    }

    fn read_habits(&self) -> ReadResult<Habits> {
        let bytes = decompress(&fs::read(&self.habits)?, MAX_HABITS)?;
        let mut habits = Habits::default();
        let mut rest = bytes.strip_prefix(MAGIC);
        intact(rest.is_some(), "not a file of habits")?;
        while let Some((hash, after)) = rest.and_then(|r| r.split_first_chunk::<8>()) {
            let cells = after.split_first_chunk::<2>();
            let cells = cells.and_then(|(count, after)| {
                after.split_at_checked(u16::from_le_bytes(*count).into())
            });
            intact(cells.is_some() && habits.shapes.len() < MAX_SHAPES, "habits cut short")?;
            if let Some((cells, after)) = cells {
                habits.shapes.insert(u64::from_le_bytes(*hash), cells.to_vec());
                rest = Some(after);
            }
        }
        Ok(habits)
    }

    pub fn save_current<'a>(
        &self,
        branches: impl Iterator<Item = &'a Branch>,
    ) -> std::io::Result<()> {
        let saved: Vec<SavedBranch> = branches.map(SavedBranch::from).collect();
        write_atomic(&self.current, &serde_json::to_vec(&saved)?)
    }

    pub fn save_habits(&self, bytes: &[u8]) -> std::io::Result<()> {
        write_atomic(&self.habits, &compress(bytes, 3)?)
    }
}

pub fn pack_habits(habits: &Habits) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    let mut shapes: Vec<_> = habits.shapes.iter().collect();
    shapes.sort_unstable_by_key(|(hash, _)| **hash);
    for (hash, cells) in shapes {
        out.extend(hash.to_le_bytes());
        out.extend((cells.len() as u16).to_le_bytes());
        out.extend(cells);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn habits_survive_and_damage_is_noticed() {
        let dir = tempfile::tempdir().unwrap();
        let files = Files::open(dir.path()).unwrap();
        assert!(files.load().1.shapes.is_empty());
        let mut habits = Habits::default();
        (0..50).for_each(|i| habits.note(i % 7, i as f64 * 100.0, 20_000));
        files.save_habits(&pack_habits(&habits)).unwrap();
        assert_eq!(files.load().1.shapes, habits.shapes);
        let mut packed = pack_habits(&habits);
        packed.truncate(packed.len() - 3);
        files.save_habits(&packed).unwrap();
        assert!(files.read_habits().is_err());
        fs::write(&files.current, "{").unwrap();
        assert!(files.load().0.is_empty());
    }
}
