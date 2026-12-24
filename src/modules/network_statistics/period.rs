//! Days, ISO weeks, months and years, on the calendar of Brussels.

use std::fmt;

use jiff::ToSpan;
use jiff::civil::{Date, ISOWeekDate, Weekday};

use super::model::Span;
use crate::core::time::{Day, date_from_day, day_from_date, month_start, parse_iso_date};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Unit {
    Day,
    Week,
    Month,
    Year,
}

impl Unit {
    pub const ALL: [Self; 4] = [Self::Day, Self::Week, Self::Month, Self::Year];

    pub fn name(self) -> &'static str {
        match self {
            Self::Day => "day",
            Self::Week => "week",
            Self::Month => "month",
            Self::Year => "year",
        }
    }
}

/// Written `2027-03-05`, `2027-W09`, `2027-03` or `2027`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Period {
    pub unit: Unit,
    pub from: Day,
}

/// Years that can be asked for.
const YEARS: std::ops::RangeInclusive<i16> = 2020..=2199;

fn first_of(year: i16, month: i8) -> Option<Day> {
    Date::new(year, month, 1).ok().map(day_from_date)
}

fn week_start(year: i16, week: i8) -> Option<Day> {
    let monday = ISOWeekDate::new(year, week, Weekday::Monday).ok()?;
    Some(day_from_date(monday.date()))
}

fn number<T: std::str::FromStr>(text: &str, digits: usize) -> Option<T> {
    let valid = text.len() == digits && text.bytes().all(|b| b.is_ascii_digit());
    if valid { text.parse().ok() } else { None }
}

impl Period {
    pub fn parse(text: &str) -> Option<Self> {
        let year = number::<i16>(text.get(..4)?, 4).filter(|year| YEARS.contains(year))?;
        let rest = text.get(4..)?;
        let (unit, from) = if rest.is_empty() {
            (Unit::Year, first_of(year, 1)?)
        } else if let Some(week) = rest.strip_prefix("-W") {
            (Unit::Week, week_start(year, number(week, 2)?)?)
        } else if rest.len() == 3 {
            (Unit::Month, first_of(year, number(rest.strip_prefix('-')?, 2)?)?)
        } else {
            (Unit::Day, parse_iso_date(text)?)
        };
        Some(Self { unit, from })
    }

    /// The one that holds this day.
    pub fn of(unit: Unit, day: Day) -> Self {
        let date = date_from_day(day);
        let from = match unit {
            Unit::Day => day,
            Unit::Week => day - Day::from(date.weekday().to_monday_zero_offset()),
            Unit::Month => month_start(day),
            Unit::Year => day + 1 - Day::from(date.day_of_year()),
        };
        Self { unit, from }
    }

    pub fn next(self) -> Self {
        let from = date_from_day(self.from);
        let start = match self.unit {
            Unit::Day => self.from + 1,
            Unit::Week => self.from + 7,
            Unit::Month => day_from_date(from.saturating_add(1.month())),
            Unit::Year => day_from_date(from.saturating_add(1.year())),
        };
        Self { from: start, ..self }
    }

    pub fn previous(self) -> Self {
        Self::of(self.unit, self.from - 1)
    }

    pub fn span(self) -> Span {
        Span { from: self.from, to: self.next().from - 1 }
    }

    /// Weeks, and days compared by weekday, belong to a year of the ISO calendar.
    pub fn year(self) -> i16 {
        let date = date_from_day(self.from);
        match self.unit {
            Unit::Day | Unit::Week => date.iso_week_date().year(),
            Unit::Month | Unit::Year => date.year(),
        }
    }

    /// The same period of another year. A day keeps its week and weekday: the
    /// same date would compare a Friday with a Sunday. `None` for a week 53 that
    /// this year does not have.
    pub fn in_year(self, year: i16) -> Option<Self> {
        let date = date_from_day(self.from);
        let from = match self.unit {
            Unit::Year => first_of(year, 1)?,
            Unit::Month => first_of(year, date.month())?,
            Unit::Day | Unit::Week => {
                let iso = date.iso_week_date();
                let same = ISOWeekDate::new(year, iso.week(), iso.weekday()).ok()?;
                day_from_date(same.date())
            }
        };
        Some(Self { from, ..self })
    }

    /// The one before, to compare with: for a day, the same weekday.
    pub fn compared(self) -> Self {
        match self.unit {
            Unit::Day => Self { from: self.from - 7, ..self },
            _ => self.previous(),
        }
    }

    /// The part of this period that matches the days of `model` up to `last`: a
    /// month in progress is compared with the beginning of the others.
    pub fn first_part(self, model: Self, last: Day) -> Span {
        let whole = self.span();
        if last >= model.span().to {
            return whole;
        }
        let to = match self.unit {
            Unit::Year => {
                let (end, start) = (date_from_day(last), date_from_day(self.from));
                let month = Date::new(start.year(), end.month(), 1).unwrap_or(start);
                // 29 February becomes the last day of February.
                day_from_date(month) + Day::from(end.day().min(month.days_in_month())) - 1
            }
            _ => self.from + (last - model.from),
        };
        Span { from: self.from, to: to.min(whole.to) }
    }

    /// The periods inside, for a chart: days of a week or a month, months of a
    /// year.
    pub fn parts(self) -> Vec<Self> {
        let unit = match self.unit {
            Unit::Day => return Vec::new(),
            Unit::Week | Unit::Month => Unit::Day,
            Unit::Year => Unit::Month,
        };
        let end = self.span().to;
        let first = Self { unit, from: self.from };
        std::iter::successors(Some(first), |p| Some(p.next()))
            .take_while(|p| p.from <= end)
            .collect()
    }
}

impl fmt::Display for Period {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let date = date_from_day(self.from);
        match self.unit {
            Unit::Day => write!(f, "{date}"),
            Unit::Week => {
                let week = date.iso_week_date();
                write!(f, "{:04}-W{:02}", week.year(), week.week())
            }
            Unit::Month => write!(f, "{:04}-{:02}", date.year(), date.month()),
            Unit::Year => write!(f, "{:04}", date.year()),
        }
    }
}
