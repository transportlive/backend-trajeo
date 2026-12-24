//! Links the vehicles that an operator announces at a stop with the timetable.
//!
//! STIB, for instance, gives the next two passages of a line without saying
//! which trips they are. They come in the same order as the scheduled ones.

/// How far a passage may be from the time of its trip, in seconds.
const EARLIEST: i64 = -240;
const LATEST: i64 = 1_800;

/// Number of pairs, and sum of their differences.
type Score = (usize, i64);

/// Pairs announced times with scheduled ones, both sorted: the position of the
/// first pair in each list, and their number. The run that fits best is the one
/// with the most pairs, then the smallest differences.
pub(super) fn pair(scheduled: &[i64], announced: &[i64]) -> Option<(usize, usize, usize)> {
    let mut best: Option<(Score, (usize, usize, usize))> = None;
    let fits = |s: i64, a: i64| (EARLIEST..=LATEST).contains(&(a - s));
    for skipped in 0..announced.len() {
        for first in 0..scheduled.len() {
            let pairs = scheduled[first..].iter().zip(&announced[skipped..]);
            let pairs = pairs.take_while(|(s, a)| fits(**s, **a));
            let (count, gap) = pairs.fold((0, 0), |(n, sum), (s, a)| (n + 1, sum + (a - s).abs()));
            let is_better = |((n, g), _): &(Score, _)| count > *n || count == *n && gap < *g;
            if count > 0 && best.as_ref().is_none_or(is_better) {
                best = Some(((count, gap), (first, skipped, count)));
            }
        }
    }
    best.map(|(_, found)| found)
}

#[cfg(test)]
mod tests {
    use super::pair;

    #[test]
    fn passages_follow_the_order_of_the_timetable() {
        let minutes = |list: &[i64]| -> Vec<i64> { list.iter().map(|m| m * 60).collect() };
        let timetable = minutes(&[0, 10, 20, 30]);
        assert_eq!(pair(&timetable, &minutes(&[11, 21])), Some((1, 0, 2)));
        assert_eq!(pair(&timetable, &minutes(&[13, 24])), Some((1, 0, 2)));
        assert_eq!(pair(&timetable, &minutes(&[31])), Some((3, 0, 1)));
        assert_eq!(pair(&timetable, &minutes(&[-30, 11])), Some((1, 1, 1)), "unknown vehicle");
        assert_eq!(pair(&timetable, &minutes(&[200])), None);
        assert_eq!((pair(&[], &[1]), pair(&[1], &[])), (None, None));
    }
}
