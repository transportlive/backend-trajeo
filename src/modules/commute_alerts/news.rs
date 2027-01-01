//! What is worth telling about a departure, and when. Nothing is told twice.

use super::model::{News, Reason};
use crate::modules::planner::model::Way;

/// Bits of `News::said`: each is told at most once for a journey and a day.
pub const CANCELLED: u8 = 1;
/// The departure given instead is cancelled too.
pub const NEXT_CANCELLED: u8 = 2;
/// It runs after all.
pub const RESTORED: u8 = 4;
/// Cancelled once more, after the person was told that it runs.
pub const AGAIN: u8 = 8;

impl News {
    fn tell(&mut self, what: u8) {
        self.is_changed = true;
        self.waiting = if self.said & what == 0 { what } else { 0 };
    }

    /// The operator says that the departure cannot be taken.
    pub fn is_broken(&mut self, reason: Reason) {
        if !self.story.is_restored {
            // What stops it may change; the news is the same.
            self.is_changed |= self.story.reason != reason;
            self.story.reason = reason;
            return;
        }
        self.story.is_restored = false;
        self.story.reason = reason;
        self.forget_next();
        match self.said {
            0 => self.tell(CANCELLED),
            said if said & RESTORED != 0 => self.tell(AGAIN),
            // The last thing they heard is that it is cancelled: still true.
            _ => self.waiting = 0,
        }
    }

    /// The operator says that it runs.
    pub fn runs(&mut self) {
        if self.story.is_restored {
            return;
        }
        self.story.is_restored = true;
        self.forget_next();
        if self.said == 0 {
            self.waiting = 0;
        } else {
            self.tell(RESTORED);
        }
    }

    /// The departure given instead does not run either.
    pub fn next_is_broken(&mut self) {
        self.forget_next();
        // Not told yet: the first message will hold the right one.
        if self.waiting == 0 {
            self.tell(NEXT_CANCELLED);
        }
    }

    fn forget_next(&mut self) {
        self.is_changed = true;
        self.story.next = None;
        self.story.is_searched = false;
    }

    /// What was found instead; `None` = nothing.
    pub fn next_is(&mut self, way: Option<Way>) {
        self.is_changed = true;
        self.story.is_searched = true;
        if let Some(way) = &way {
            self.ends = self.ends.max(way.rides[0].departure);
        }
        self.story.next = way;
    }

    /// Takes what is to be told, as if it had been: a crash loses a message, it never
    /// repeats one.
    pub fn take(&mut self) -> u8 {
        self.is_changed |= self.waiting != 0;
        self.said |= self.waiting;
        std::mem::take(&mut self.waiting)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::commute_alerts::model::Story;

    fn news() -> News {
        News {
            id: "n".into(),
            user_id: "u".into(),
            commute_id: "c".into(),
            day: 1,
            leaves: 100,
            arrives: 200,
            ends: 100,
            said: 0,
            waiting: CANCELLED,
            is_hidden: false,
            is_changed: false,
            created_at: 0,
            updated_at: 0,
            story: Story {
                reason: Reason::Trip,
                is_restored: false,
                kind: "bus".into(),
                carrier: "tec".into(),
                route_id: "tec:R1".into(),
                line: "1".into(),
                headsign: "Parc".into(),
                trip_id: "tec:1-A".into(),
                service: 1,
                board: 0,
                alight: 1,
                from: "A".into(),
                to: "B".into(),
                is_searched: true,
                next: None,
            },
        }
    }

    #[test]
    fn each_thing_is_told_once() {
        let mut news = news();
        assert_eq!(news.take(), CANCELLED);
        news.is_broken(Reason::Trip);
        assert_eq!(news.take(), 0, "the same news");
        news.next_is_broken();
        assert_eq!(news.take(), NEXT_CANCELLED);
        news.next_is_broken();
        assert_eq!(news.take(), 0, "a second replacement that falls is only shown");
        news.runs();
        assert_eq!(news.take(), RESTORED);
        news.runs();
        assert_eq!(news.take(), 0);
        news.is_broken(Reason::Boarding);
        assert_eq!((news.take(), news.story.reason), (AGAIN, Reason::Boarding));
        for _ in 0..5 {
            news.runs();
            assert_eq!(news.take(), 0);
            news.is_broken(Reason::Trip);
            assert_eq!(news.take(), 0, "a feed that hesitates sends nothing more");
        }
    }

    #[test]
    fn what_changed_before_it_was_told_is_not_told() {
        // During the quiet hours: cancelled, then put back.
        let mut quiet = news();
        quiet.runs();
        assert_eq!((quiet.waiting, quiet.said), (0, 0));
        quiet.is_broken(Reason::Trip);
        assert_eq!(quiet.waiting, CANCELLED);
        // The replacement falls before the first message: there is one message.
        quiet.next_is_broken();
        assert_eq!(quiet.take(), CANCELLED);
        // Put back and cancelled again before a word was said about it.
        quiet.runs();
        quiet.is_broken(Reason::Trip);
        assert_eq!(quiet.waiting, 0);
    }
}
