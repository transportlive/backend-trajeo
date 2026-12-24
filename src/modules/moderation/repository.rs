//! Decisions, and their log.

use rusqlite::{OptionalExtension, params};

use super::model::Decision;
use crate::core::database::{DAY_SECONDS, Database, Result};
use crate::modules::photos::model::PhotoStatus;

const MODERATION_LOG_DAYS: i64 = 365;

impl Database {
    /// Sets the status and writes the moderation log. `false` when the photo
    /// was not in the `from` status.
    pub fn decide_photo(
        &self,
        id: &str,
        from: PhotoStatus,
        to: PhotoStatus,
        reason: &str,
        moderator: &str,
        now: i64,
    ) -> Result<bool> {
        let mut db = self.write();
        let tx = db.transaction()?;
        let changed = tx.execute(
            "UPDATE photos SET status = ?3, reason = ?4, decided_at = ?5 WHERE id = ?1 AND status = ?2",
            params![id, from.as_str(), to.as_str(), reason, now],
        )?;
        if changed == 1 {
            tx.execute(
                "INSERT INTO moderation_log (at, moderator, subject, decision, reason) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![now, moderator, format!("photo:{id}"), to.as_str(), reason],
            )?;
        }
        tx.commit()?;
        Ok(changed == 1)
    }

    /// Decides a notice, and with `whole_photo` the other open ones about the
    /// same photo. `false` when it was already decided.
    pub fn decide_notice(
        &self,
        id: &str,
        decision: &str,
        reason: &str,
        moderator: &str,
        now: i64,
        whole_photo: bool,
    ) -> Result<bool> {
        let mut db = self.write();
        let tx = db.transaction()?;
        let photo: Option<String> = tx
            .query_row(
                "SELECT photo_id FROM notices WHERE id = ?1 AND decided_at IS NULL",
                [id],
                |r| r.get(0),
            )
            .optional()?;
        let Some(photo) = photo else { return Ok(false) };
        let decided: Vec<String> = tx
            .prepare(
                "UPDATE notices SET decision = ?2, decision_reason = ?3, decided_at = ?4,
                 network = NULL WHERE decided_at IS NULL AND (id = ?1 OR (?5 AND photo_id = ?6))
                 RETURNING id",
            )?
            .query_map(params![id, decision, reason, now, whole_photo, photo], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        for id in decided {
            tx.execute(
                "INSERT INTO moderation_log (at, moderator, subject, decision, reason) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![now, moderator, format!("notice:{id}"), decision, reason],
            )?;
        }
        tx.commit()?;
        Ok(true)
    }

    pub fn decisions_of(&self, moderator: &str) -> Result<Vec<Decision>> {
        self.list(
            "SELECT at, subject, decision, reason FROM moderation_log WHERE moderator = ?1
             ORDER BY at",
            &[&moderator],
            |r| {
                Ok(Decision {
                    at: r.get(0)?,
                    subject: r.get(1)?,
                    decision: r.get(2)?,
                    reason: r.get(3)?,
                })
            },
        )
    }

    pub fn purge_moderation_log(&self, now: i64) -> Result<()> {
        let oldest = now - MODERATION_LOG_DAYS * DAY_SECONDS;
        self.write().execute("DELETE FROM moderation_log WHERE at < ?1", [oldest])?;
        Ok(())
    }
}
