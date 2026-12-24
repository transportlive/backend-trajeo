//! Calendars: on which days each service runs.

use std::collections::HashMap;

use anyhow::{Context, Result, ensure};

use super::source::{Limits, Source, read_table};
use crate::core::time::{Day, iso_weekday, parse_gtfs_date};

const MAX_DAYS: i32 = 400;
/// Of which before the date of the dataset, at most.
const DAYS_BEFORE: i32 = 60;

pub(super) struct Services {
    pub(super) index: HashMap<String, u32>,
    pub(super) bits: Vec<u32>,
    pub(super) base_day: Day,
    pub(super) day_count: u32,
    pub(super) last_day: Day,
}

pub(super) fn read_services(
    source: &mut dyn Source,
    limits: Limits,
    feed_end: Option<Day>,
    dataset_day: Option<Day>,
) -> Result<Services> {
    struct Rule {
        id: String,
        start: Day,
        end: Day,
        weekdays: [bool; 7],
    }
    let mut rules = Vec::new();
    let columns = [
        "service_id",
        "start_date",
        "end_date",
        "monday",
        "tuesday",
        "wednesday",
        "thursday",
        "friday",
        "saturday",
        "sunday",
    ];
    let has_calendar = read_table((&mut *source, limits), "calendar.txt", &columns, |row| {
        let mut weekdays = [false; 7];
        for (i, day) in weekdays.iter_mut().enumerate() {
            *day = row.bytes(3 + i) == b"1";
        }
        rules.push(Rule {
            id: row.text(0)?.to_owned(),
            start: parse_gtfs_date(row.text(1)?).context("bad start_date")?,
            end: parse_gtfs_date(row.text(2)?).context("bad end_date")?,
            weekdays,
        });
        Ok(())
    })?;
    // The trains have a million rows: each service is named once.
    let mut names: Vec<String> = Vec::new();
    let mut numbers: HashMap<String, u32> = HashMap::new();
    let mut exceptions: Vec<(u32, Day, bool)> = Vec::new();
    let columns = ["service_id", "date", "exception_type"];
    let has_dates = read_table((&mut *source, limits), "calendar_dates.txt", &columns, |row| {
        let day = parse_gtfs_date(row.text(1)?).context("bad date")?;
        let id = row.text(0)?;
        let number = numbers.get(id).copied().unwrap_or_else(|| {
            names.push(id.to_owned());
            numbers.insert(id.to_owned(), names.len() as u32 - 1);
            names.len() as u32 - 1
        });
        exceptions.push((number, day, row.bytes(2) == b"1"));
        Ok(())
    })?;
    ensure!(has_calendar || has_dates, "no calendar");

    let first = rules.iter().map(|r| r.start).chain(exceptions.iter().map(|e| e.1)).min();
    let last = rules.iter().map(|r| r.end).chain(exceptions.iter().map(|e| e.1)).max();
    let (first, last) = (first.context("empty calendar")?, last.context("empty calendar")?);
    // One old date among the others must not shut the present out of the days covered.
    let base_day = match dataset_day {
        Some(day) if (first..=last).contains(&day) => first.max(day - DAYS_BEFORE),
        _ => first,
    };
    // Some calendars run past the end of the feed: only the feed date is reliable.
    let last_day = feed_end.map_or(last, |end| last.min(end)).min(base_day + MAX_DAYS);
    ensure!(last_day >= base_day, "the feed is over before it starts");
    let day_count = (last_day - base_day + 1) as u32;
    let words = day_count.div_ceil(32) as usize;

    let mut index = HashMap::new();
    let mut bits: Vec<u32> = Vec::new();
    let mut slot = |id: &str, bits: &mut Vec<u32>| -> usize {
        if let Some(&i) = index.get(id) {
            return i as usize;
        }
        let next = index.len();
        index.insert(id.to_owned(), next as u32);
        bits.resize(bits.len() + words, 0);
        next
    };
    for rule in &rules {
        let service = slot(&rule.id, &mut bits);
        for day in rule.start.max(base_day)..=rule.end.min(last_day) {
            if rule.weekdays[usize::from(iso_weekday(day)) - 1] {
                let offset = (day - base_day) as usize;
                bits[service * words + offset / 32] |= 1 << (offset % 32);
            }
        }
    }
    // Exceptions override the weekly rules, whatever the file order.
    let slots: Vec<usize> = names.iter().map(|id| slot(id, &mut bits)).collect();
    for (number, day, added) in &exceptions {
        let service = slots[*number as usize];
        if (base_day..=last_day).contains(day) {
            let offset = (day - base_day) as usize;
            let word = &mut bits[service * words + offset / 32];
            if *added { *word |= 1 << (offset % 32) } else { *word &= !(1 << (offset % 32)) }
        }
    }
    Ok(Services { index, bits, base_day, day_count, last_day })
}
