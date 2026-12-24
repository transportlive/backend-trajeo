//! Phones, and what was already sent to whom.

use rusqlite::{OptionalExtension, TransactionBehavior, params};

use super::model::{
    DELAY_STEP, Device, MAX_DEVICES, MAX_PER_SUBJECT_AND_DAY, Sending, SentNotification,
};
use crate::core::database::{Database, Result};
use crate::core::time::Day;

/// Notifications about a trip say which one was followed: kept for the time
/// needed to avoid repeats. Alerts can last for weeks.
const TRIP_NOTIFICATION_DAYS: Day = 2;

const ALERT_NOTIFICATION_DAYS: Day = 60;

impl Database {
    pub fn devices(&self, user_id: &str) -> Result<Vec<Device>> {
        self.list("SELECT push_token, platform FROM devices WHERE user_id = ?1", &[&user_id], |r| {
            Ok(Device { push_token: r.get(0)?, platform: r.get(1)? })
        })
    }

    /// `false` for a new phone past the limit.
    pub fn put_device(&self, user_id: &str, session: &str, device: &Device) -> Result<bool> {
        // A phone that changes hands takes its token to the new account and session.
        let added = self.write().execute(
            "INSERT INTO devices (push_token, user_id, platform, session) SELECT ?1, ?2, ?3, ?5
             WHERE EXISTS (SELECT 1 FROM devices WHERE push_token = ?1 AND user_id = ?2)
             OR (SELECT COUNT(*) FROM devices WHERE user_id = ?2) < ?4
             ON CONFLICT DO UPDATE SET user_id = ?2, platform = ?3, session = ?5",
            params![device.push_token, user_id, device.platform, MAX_DEVICES, session],
        )?;
        Ok(added == 1)
    }

    /// `user_id` = `None` when the push service says the token is dead.
    pub fn delete_device(&self, user_id: Option<&str>, push_token: &str) -> Result<bool> {
        let deleted = self.write().execute(
            "DELETE FROM devices WHERE push_token = ?1 AND (?2 IS NULL OR user_id = ?2)",
            params![push_token, user_id],
        )?;
        Ok(deleted == 1)
    }

    pub fn sent_notifications(&self, user_id: &str) -> Result<Vec<SentNotification>> {
        self.list(
            "SELECT key, subject, day, delay FROM sent_notifications WHERE user_id = ?1
             ORDER BY day",
            &[&user_id],
            |r| {
                Ok(SentNotification {
                    key: r.get(0)?,
                    subject: r.get(1)?,
                    day: r.get(2)?,
                    delay: r.get(3)?,
                })
            },
        )
    }

    /// Checks the repeat rules and records the sending. `false` = do not send.
    pub fn claim_notification(&self, s: &Sending) -> Result<bool> {
        let mut db = self.write();
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let last: Option<i64> = tx
            .query_row(
                "SELECT delay FROM sent_notifications WHERE user_id = ?1 AND key = ?2",
                params![s.user_id, s.key],
                |r| r.get(0),
            )
            .optional()?;
        if last.is_some_and(|delay| s.delay < delay + DELAY_STEP) {
            return Ok(false);
        }
        let today: i64 = tx.query_row(
            "SELECT COUNT(*) FROM sent_notifications WHERE user_id = ?1 AND subject = ?2 AND day = ?3",
            params![s.user_id, s.subject, s.day],
            |r| r.get(0),
        )?;
        if last.is_none() && today >= MAX_PER_SUBJECT_AND_DAY {
            return Ok(false);
        }
        tx.execute(
            "INSERT INTO sent_notifications (user_id, key, subject, day, delay)
             VALUES (?1, ?2, ?3, ?4, ?5) ON CONFLICT DO UPDATE SET delay = ?5",
            params![s.user_id, s.key, s.subject, s.day, s.delay],
        )?;
        tx.commit()?;
        Ok(true)
    }

    /// Forgets a claim whose message could not leave, so that it is tried again.
    pub fn release_notification(&self, user_id: &str, key: &str) -> Result<()> {
        self.write().execute(
            "DELETE FROM sent_notifications WHERE user_id = ?1 AND key = ?2",
            params![user_id, key],
        )?;
        Ok(())
    }

    pub fn purge_notifications(&self, today: Day) -> Result<()> {
        self.write().execute(
            "DELETE FROM sent_notifications
             WHERE day < CASE WHEN key LIKE 'alert:%' THEN ?1 ELSE ?2 END",
            [today - ALERT_NOTIFICATION_DAYS, today - TRIP_NOTIFICATION_DAYS],
        )?;
        Ok(())
    }
}
