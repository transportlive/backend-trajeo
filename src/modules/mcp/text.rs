//! Texts and times for a reader that is a program.

use crate::core::time::{day_from_date, format_day, local_day, local_minutes, local_time_on};

/// Names and texts come from the operators' feeds: on one line, without
/// invisible characters, and no longer than this.
pub fn clean(text: &str, most: usize) -> String {
    let is_hidden = |c: char| {
        matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{e0000}'..='\u{e007f}')
    };
    let visible: String = text
        .chars()
        .take(most.saturating_mul(4))
        .filter(|c| !is_hidden(*c))
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let line = visible.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= most {
        return line;
    }
    let mut cut: String = line.chars().take(most.saturating_sub(1)).collect();
    cut.push('…');
    cut
}

pub const NAME: usize = 120;

pub fn name(text: &str) -> String {
    clean(text, NAME)
}

/// `2026-12-24T08:03:00+01:00`, as clocks show it in Brussels.
pub fn local_time(ts: i64) -> String {
    let (day, minutes) = (local_day(ts), i64::from(local_minutes(ts)));
    let second = ts.rem_euclid(60);
    let shown = i64::from(day) * 86_400 + minutes * 60 + second;
    let offset = (shown - ts) / 60;
    format!(
        "{}T{:02}:{:02}:{second:02}+{:02}:{:02}",
        format_day(day),
        minutes / 60,
        minutes % 60,
        offset / 60,
        offset % 60
    )
}

/// Reads a local time without offset, or any time with one.
pub fn parse_time(text: &str) -> Option<i64> {
    if let Ok(time) = text.parse::<jiff::Timestamp>() {
        return Some(time.as_second());
    }
    let time = text.parse::<jiff::civil::DateTime>().ok().filter(|_| text.contains('T'))?;
    let hour = local_time_on(day_from_date(time.date()), time.hour());
    Some(hour + i64::from(time.minute()) * 60 + i64::from(time.second()))
}

pub fn minutes(seconds: i32) -> i32 {
    (f64::from(seconds) / 60.0).round() as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feed_texts_are_bounded_and_visible() {
        assert_eq!(clean("  Gare\n\tdu \u{202e}Midi\u{200b} ", 50), "Gare du Midi");
        assert_eq!(clean("tag\u{e0041}\u{e0042}s\u{7}", 50), "tags");
        assert_eq!(clean(&"é".repeat(300), 10), format!("{}…", "é".repeat(9)));
        assert!(clean(&"a ".repeat(1_000_000), 600).chars().count() <= 600);
    }

    #[test]
    fn local_times() {
        assert_eq!(local_time(1_798_095_783), "2026-12-24T08:03:03+01:00");
        assert_eq!(parse_time("2026-12-24T08:03:03"), Some(1_798_095_783));
        assert_eq!(parse_time("2026-12-24T07:03:03Z"), Some(1_798_095_783));
        assert_eq!(parse_time("2026-12-24T08:03:03+01:00"), Some(1_798_095_783));
        assert_eq!(local_time(1_783_000_000 / 60 * 60), "2026-07-02T15:46:00+02:00");
        for wrong in ["", "08:00", "2026-12-24", "tomorrow", "2026-13-01T00:00"] {
            assert_eq!(parse_time(wrong), None, "{wrong}");
        }
    }
}
