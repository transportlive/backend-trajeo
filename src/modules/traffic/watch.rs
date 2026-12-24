//! Everything the module keeps in memory, and how it moves with the time.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

use anyhow::Result;
use arc_swap::ArcSwap;

use super::follow::{Followers, Reading};
use super::judge::{WINDOW_SECONDS, judge};
use super::model::{Pass, Verdict, kind_of_hour};
use super::references::{Learnt, References};
use super::repository::File;
use super::sections::Sections;
use crate::core::config::TrafficMode;
use crate::core::time::local_day;
use crate::timetable::Timetable;

/// States are computed again at most this often: they change slowly.
pub const REFRESH_SECONDS: i64 = 60;
/// Passages kept at most: many times those of the busiest hour.
const MOST_PASSES: usize = 200_000;

/// What the clients see, replaced whole.
#[derive(Default)]
pub struct Published {
    pub timetable: Arc<Timetable>,
    pub sections: Arc<Sections>,
    /// By section number.
    pub verdicts: Vec<Verdict>,
    /// When they were computed; zero = not yet.
    pub time: i64,
}

#[derive(Default)]
struct Memory {
    timetable: Option<Arc<Timetable>>,
    /// Parts of the timetable whose buses are followed.
    parts: Vec<bool>,
    sections: Arc<Sections>,
    followers: Followers,
    passes: VecDeque<Pass>,
    references: References,
    /// Read from the file, until there are sections to receive it.
    pending: Vec<Learnt>,
    now: i64,
}

pub struct Traffic {
    pub mode: TrafficMode,
    /// `None`: nothing is learnt nor kept.
    file: Option<File>,
    memory: Mutex<Memory>,
    published: ArcSwap<Published>,
}

/// For the measures: bytes in memory and what they hold.
#[derive(Clone, Copy, Debug)]
pub struct Size {
    pub sections: usize,
    pub sections_bytes: usize,
    pub references_bytes: usize,
    pub followers_bytes: usize,
    pub passes: usize,
    pub passes_bytes: usize,
    pub known: usize,
}

impl Traffic {
    /// Without a folder nothing is learnt: made-up traffic is not what is usual.
    pub fn open(mode: TrafficMode, folder: Option<&Path>) -> Result<Self> {
        let file = folder.filter(|_| mode != TrafficMode::Off).map(File::new);
        let pending = file.as_ref().map(File::load).transpose()?.unwrap_or_default();
        Ok(Self {
            mode,
            file,
            memory: Mutex::new(Memory { pending, ..Memory::default() }),
            published: ArcSwap::default(),
        })
    }

    fn memory(&self) -> MutexGuard<'_, Memory> {
        self.memory.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn published(&self) -> Arc<Published> {
        self.published.load_full()
    }

    /// Takes in the positions of a refresh. `parts`: those of the timetable with
    /// such positions. Blocking; the first call for a timetable also cuts the
    /// streets in sections, more than a second of work.
    pub fn observe(
        &self,
        timetable: &Arc<Timetable>,
        parts: &[bool],
        readings: impl Iterator<Item = Reading>,
        now: i64,
    ) {
        let mut memory = self.memory();
        memory.prepare(timetable, parts);
        if now < memory.now {
            // A replay starts again: nothing may be remembered of its end.
            memory.followers.clear();
            memory.passes.clear();
        }
        let is_due = now < memory.now || now - self.published().time >= REFRESH_SECONDS;
        memory.now = now;
        memory.read(timetable, readings, self.file.is_some());
        if is_due {
            let published = memory.publish(timetable, now);
            self.published.store(Arc::new(published));
        }
    }

    /// Writes what was learnt. Blocking.
    pub fn save(&self) -> Result<()> {
        let Some(file) = &self.file else { return Ok(()) };
        let known = {
            let memory = self.memory();
            if memory.sections.list.is_empty() {
                // What was read from the file still waits for its sections.
                return Ok(());
            }
            memory.references.export(&memory.sections.list)
        };
        file.save(&known)
    }

    /// For the measures: the passages of the last minutes.
    pub fn passes(&self) -> Vec<Pass> {
        self.memory().passes.iter().copied().collect()
    }

    pub fn size(&self) -> Size {
        let memory = self.memory();
        Size {
            sections: memory.sections.list.len(),
            sections_bytes: memory.sections.memory(),
            references_bytes: memory.references.memory(),
            followers_bytes: memory.followers.memory(),
            passes: memory.passes.len(),
            passes_bytes: memory.passes.capacity() * size_of::<Pass>(),
            known: memory.references.known(),
        }
    }
}

impl Memory {
    /// Cuts the streets again when the timetable changes, or when positions come
    /// from another carrier.
    fn prepare(&mut self, timetable: &Arc<Timetable>, parts: &[bool]) {
        let is_same = self.timetable.as_ref().is_some_and(|t| Arc::ptr_eq(t, timetable));
        let mut wanted = parts.to_vec();
        if is_same {
            wanted.iter_mut().zip(&self.parts).for_each(|(new, old)| *new |= old);
            if wanted == self.parts {
                return;
            }
        }
        self.pending.extend(self.references.export(&self.sections.list));
        // Their numbers are those of the old sections.
        self.followers.clear();
        self.passes.clear();
        self.timetable = Some(timetable.clone());
        self.sections = Arc::default();
        self.references = References::default();
        if wanted.contains(&true) {
            self.sections = Arc::new(Sections::build(timetable, &wanted));
            self.references =
                References::import(&self.sections.list, &std::mem::take(&mut self.pending));
        }
        self.parts = wanted;
    }

    fn read(&mut self, t: &Timetable, readings: impl Iterator<Item = Reading>, learns: bool) {
        let Self { sections, followers, passes, references, now, .. } = self;
        followers.read(t, sections, readings, |pass| {
            if learns {
                references.learn(&pass, kind_of_hour(pass.time), local_day(pass.time));
            }
            passes.push_back(pass);
        });
        followers.forget(*now);
        passes.retain(|p| *now - p.time <= WINDOW_SECONDS);
        let excess = passes.len().saturating_sub(MOST_PASSES);
        passes.drain(..excess);
    }

    fn publish(&self, t: &Arc<Timetable>, now: i64) -> Published {
        let mut waiting = Vec::new();
        self.followers.waiting(t, &self.sections, now, |pass| waiting.push(pass));
        let recent = self.passes.iter().copied();
        let verdicts = judge(recent, &waiting, &self.references, kind_of_hour(now), now);
        Published { timetable: t.clone(), sections: self.sections.clone(), verdicts, time: now }
    }
}
