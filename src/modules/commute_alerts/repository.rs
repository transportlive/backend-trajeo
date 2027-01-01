//! Tables `commute_rules` and `commute_news`.

use rusqlite::{Row, params};

use super::model::{AlertRule, KEPT_SECONDS, Language, News, Settings};
use crate::core::database::{Database, Result};
use crate::core::time::Day;
use crate::modules::commutes::model::Commute;

const RULE: &str = "SELECT r.user_id, r.minutes_before, r.departure, r.quiet_from, r.quiet_to,
    r.show_places, r.language, c.id, c.name, c.from_stop, c.to_stop, c.routes, c.days,
    c.from_minute, c.to_minute FROM commute_rules r JOIN commutes c ON c.id = r.commute_id";

const NEWS: &str = "SELECT id, user_id, commute_id, day, leaves, arrives, ends, said, waiting,
    is_hidden, created_at, updated_at, story FROM commute_news";

fn rule(row: &Row) -> rusqlite::Result<AlertRule> {
    let (language, routes): (String, String) = (row.get(6)?, row.get(11)?);
    let quiet: (Option<u16>, Option<u16>) = (row.get(3)?, row.get(4)?);
    Ok(AlertRule {
        user_id: row.get(0)?,
        settings: Settings {
            minutes_before: row.get(1)?,
            departure: row.get(2)?,
            quiet: quiet.0.zip(quiet.1),
            show_places: row.get(5)?,
            language: Language::parse(&language).unwrap_or(Language::French),
        },
        commute: Commute {
            id: row.get(7)?,
            name: row.get(8)?,
            from_stop: row.get(9)?,
            to_stop: row.get(10)?,
            routes: serde_json::from_str(&routes).unwrap_or_default(),
            days: row.get(12)?,
            from_minute: row.get(13)?,
            to_minute: row.get(14)?,
        },
    })
}

fn news(row: &Row) -> rusqlite::Result<News> {
    let story: String = row.get(12)?;
    let story = serde_json::from_str(&story).map_err(|error| {
        let kind = rusqlite::types::Type::Text;
        rusqlite::Error::FromSqlConversionFailure(12, kind, Box::new(error))
    })?;
    Ok(News {
        id: row.get(0)?,
        user_id: row.get(1)?,
        commute_id: row.get(2)?,
        day: row.get(3)?,
        leaves: row.get(4)?,
        arrives: row.get(5)?,
        ends: row.get(6)?,
        said: row.get(7)?,
        waiting: row.get(8)?,
        is_hidden: row.get(9)?,
        is_changed: false,
        created_at: row.get(10)?,
        updated_at: row.get(11)?,
        story,
    })
}

impl Database {
    pub fn commute_rules(&self, user_id: &str) -> Result<Vec<AlertRule>> {
        let sql = format!("{RULE} WHERE r.user_id = ?1 ORDER BY c.created_at, c.rowid");
        self.list(&sql, &[&user_id], rule)
    }

    /// The rules whose departure may be watched at a minute of a day of the week (0 =
    /// Monday), those of the next day before midnight included. `margin`: minutes by
    /// which the clocks may move today.
    pub fn commute_rules_near(
        &self,
        week_day: u8,
        minute: i32,
        margin: i32,
    ) -> Result<Vec<AlertRule>> {
        // A departure outside of the commute means its start: see `AlertRule::departure`.
        let sql = format!(
            "{RULE} WHERE (c.days >> ?1 & 1 AND c.to_minute >= ?3 - ?4
               AND min(coalesce(r.departure, 1440), c.from_minute) - r.minutes_before <= ?3 + ?4)
             OR (c.days >> ?2 & 1 AND c.from_minute - r.minutes_before <= ?3 + ?4 - 1440)"
        );
        self.list(&sql, &[&week_day, &((week_day + 1) % 7), &minute, &margin], rule)
    }

    /// `false` when the commute is not one of this user.
    pub fn put_commute_rule(
        &self,
        user_id: &str,
        commute_id: &str,
        settings: &Settings,
        now: i64,
    ) -> Result<bool> {
        let changed = self.write().execute(
            "INSERT INTO commute_rules (commute_id, user_id, minutes_before, departure, quiet_from,
               quiet_to, show_places, language, created_at)
             SELECT id, user_id, ?3, ?4, ?5, ?6, ?7, ?8, ?9 FROM commutes
               WHERE id = ?1 AND user_id = ?2
             ON CONFLICT DO UPDATE SET minutes_before = ?3, departure = ?4, quiet_from = ?5,
               quiet_to = ?6, show_places = ?7, language = ?8",
            params![
                commute_id,
                user_id,
                settings.minutes_before,
                settings.departure,
                settings.quiet.map(|q| q.0),
                settings.quiet.map(|q| q.1),
                settings.show_places,
                settings.language.code(),
                now
            ],
        )?;
        Ok(changed == 1)
    }

    /// With what was found for it.
    pub fn delete_commute_rule(&self, user_id: &str, commute_id: &str) -> Result<bool> {
        let deleted = self.write().execute(
            "DELETE FROM commute_rules WHERE commute_id = ?1 AND user_id = ?2",
            [commute_id, user_id],
        )?;
        Ok(deleted == 1)
    }

    pub fn commute_news_of(&self, user_id: &str) -> Result<Vec<News>> {
        self.list(
            &format!("{NEWS} WHERE user_id = ?1 AND created_at > ?2 ORDER BY leaves DESC, id"),
            &[&user_id, &(crate::core::clock::real_now() - KEPT_SECONDS)],
            news,
        )
    }

    /// What can still change at a moment.
    pub fn open_commute_news(&self, now: i64) -> Result<Vec<News>> {
        self.list(&format!("{NEWS} WHERE ends >= ?1"), &[&now], news)
    }

    /// All at once: in a strike there are thousands. A row that its owner deleted
    /// meanwhile does not come back, nor one whose switch was turned off.
    pub fn save_commute_news(&self, new: &[&News], changed: &[&News]) -> Result<()> {
        let mut db = self.write();
        let tx = db.transaction()?;
        {
            let mut insert = tx.prepare_cached(
                "INSERT INTO commute_news (id, user_id, commute_id, day, leaves, arrives, ends,
                   said, waiting, is_hidden, created_at, updated_at, story)
                 SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 0, ?10, ?11, ?12
                   WHERE EXISTS (SELECT 1 FROM commute_rules WHERE commute_id = ?3)
                 ON CONFLICT DO NOTHING",
            )?;
            for n in new {
                insert.execute(params![
                    n.id,
                    n.user_id,
                    n.commute_id,
                    n.day,
                    n.leaves,
                    n.arrives,
                    n.ends,
                    n.said,
                    n.waiting,
                    n.created_at,
                    n.updated_at,
                    serde_json::to_string(&n.story)?
                ])?;
            }
            let mut update = tx.prepare_cached(
                "UPDATE commute_news SET ends = ?2, said = ?3, waiting = ?4, updated_at = ?5,
                   story = ?6 WHERE id = ?1",
            )?;
            for n in changed {
                let story = serde_json::to_string(&n.story)?;
                update.execute(params![n.id, n.ends, n.said, n.waiting, n.updated_at, story])?;
            }
        }
        Ok(tx.commit()?)
    }

    pub fn delete_commute_news(&self, ids: &[String]) -> Result<()> {
        let mut db = self.write();
        let tx = db.transaction()?;
        for id in ids {
            tx.execute("DELETE FROM commute_news WHERE id = ?1", [id])?;
        }
        Ok(tx.commit()?)
    }

    /// A message that did not leave is told again in the next round.
    pub fn retry_commute_news(&self, unsent: &[(String, u8)]) -> Result<()> {
        let mut db = self.write();
        let tx = db.transaction()?;
        for (id, what) in unsent {
            tx.execute(
                "UPDATE commute_news SET said = said & ~?2, waiting = ?2
                 WHERE id = ?1 AND waiting = 0",
                params![id, what],
            )?;
        }
        Ok(tx.commit()?)
    }

    /// Adds the next departure that was searched for a reader, unless the row changed.
    pub fn complete_commute_news(&self, before: &News, after: &News) -> Result<()> {
        self.write().execute(
            "UPDATE commute_news SET ends = ?2, story = ?3 WHERE id = ?1 AND story = ?4",
            params![
                after.id,
                after.ends,
                serde_json::to_string(&after.story)?,
                serde_json::to_string(&before.story)?
            ],
        )?;
        Ok(())
    }

    /// Gone for its owner. While its departure can still change, a trace stays so that
    /// the same news does not come back.
    pub fn dismiss_commute_news(&self, user_id: &str, id: &str, now: i64) -> Result<bool> {
        let db = self.write();
        let deleted = db.execute(
            "DELETE FROM commute_news WHERE id = ?1 AND user_id = ?2 AND ends < ?3",
            params![id, user_id, now],
        )?;
        let hidden = db.execute(
            "UPDATE commute_news SET is_hidden = 1 WHERE id = ?1 AND user_id = ?2 AND is_hidden = 0",
            params![id, user_id],
        )?;
        Ok(deleted + hidden == 1)
    }

    pub fn purge_commute_news(&self, now: i64) -> Result<()> {
        self.write()
            .execute("DELETE FROM commute_news WHERE created_at <= ?1", [now - KEPT_SECONDS])?;
        Ok(())
    }

    /// Remembers what was told of a trip, so that a favourite does not tell it again.
    pub fn note_told_trips(&self, told: &[(String, String, String, Day)]) -> Result<()> {
        let mut db = self.write();
        let tx = db.transaction()?;
        for (user_id, key, subject, day) in told {
            tx.execute(
                "INSERT INTO sent_notifications (user_id, key, subject, day, delay)
                 VALUES (?1, ?2, ?3, ?4, 0) ON CONFLICT DO NOTHING",
                params![user_id, key, subject, day],
            )?;
        }
        Ok(tx.commit()?)
    }
}
