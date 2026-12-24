//! Accounts, sessions and remembered devices.

use rusqlite::{OptionalExtension, Row, TransactionBehavior, params};

use super::model::{Activity, MAX_KNOWN_DEVICES, Rotation, User};
use crate::core::database::{DAY_SECONDS, Database, Result, unique};
use crate::core::time::Day;
use crate::modules::notifications::model::SentNotification;

const KNOWN_DEVICE_DAYS: Day = 180;

fn user_row(row: &Row) -> rusqlite::Result<User> {
    Ok(User {
        id: row.get(0)?,
        email: row.get(1)?,
        password: row.get(2)?,
        display_name: row.get(3)?,
        moderator: row.get(4)?,
        created_at: row.get(5)?,
        terms_version: row.get(6)?,
        terms_accepted_at: row.get(7)?,
        gamification: row.get(8)?,
        trust: row.get(9)?,
    })
}

const USER: &str = "SELECT id, email, password, display_name, moderator, created_at, terms_version,
    terms_accepted_at, gamification, trust FROM users";

impl Database {
    pub fn create_user(&self, user: &User, today: Day) -> Result<()> {
        unique(self.write().execute(
            "INSERT INTO users (id, email, password, display_name, moderator, created_at,
             terms_version, terms_accepted_at, gamification, trust, last_active_day)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                user.id,
                user.email,
                user.password,
                user.display_name,
                user.moderator,
                user.created_at,
                user.terms_version,
                user.terms_accepted_at,
                user.gamification,
                user.trust,
                today
            ],
        ))
    }

    pub fn user_by_email(&self, email: &str) -> Result<Option<User>> {
        self.one(&format!("{USER} WHERE email = ?1"), &[&email], user_row)
    }

    pub fn user(&self, id: &str) -> Result<Option<User>> {
        self.one(&format!("{USER} WHERE id = ?1"), &[&id], user_row)
    }

    /// The user, if this session of theirs is still open.
    pub fn session_user(&self, id: &str, session: &str, now: i64) -> Result<Option<User>> {
        let sql = format!(
            "{USER} WHERE id = ?1 AND EXISTS (SELECT 1 FROM refresh_tokens t
             WHERE t.family = ?2 AND t.user_id = ?1 AND t.expires_at > ?3)"
        );
        self.one(&sql, &[&id, &session, &now], user_row)
    }

    pub fn update_user(&self, id: &str, display_name: &str, gamification: bool) -> Result<()> {
        self.write().execute(
            "UPDATE users SET display_name = ?2, gamification = ?3 WHERE id = ?1",
            params![id, display_name, gamification],
        )?;
        Ok(())
    }

    /// Also ends every session.
    pub fn set_password(&self, id: &str, password: &str) -> Result<()> {
        let mut db = self.write();
        let tx = db.transaction()?;
        tx.execute("UPDATE users SET password = ?2 WHERE id = ?1", params![id, password])?;
        tx.execute("DELETE FROM refresh_tokens WHERE user_id = ?1", [id])?;
        Ok(tx.commit()?)
    }

    /// `Conflict` when another account has this address.
    pub fn set_email(&self, id: &str, email: &str) -> Result<()> {
        unique(
            self.write().execute("UPDATE users SET email = ?2 WHERE id = ?1", params![id, email]),
        )
    }

    pub fn is_known_device(&self, user_id: &str, hash: &[u8]) -> Result<bool> {
        let sql = "SELECT 1 FROM known_devices WHERE user_id = ?1 AND hash = ?2";
        Ok(self.one(sql, &[&user_id, &hash], |_| Ok(()))?.is_some())
    }

    pub fn remember_device(&self, user_id: &str, hash: &[u8], today: Day) -> Result<()> {
        let mut db = self.write();
        let tx = db.transaction()?;
        tx.execute(
            "INSERT INTO known_devices (user_id, hash, last_day) VALUES (?1, ?2, ?3)
             ON CONFLICT DO UPDATE SET last_day = ?3",
            params![user_id, hash, today],
        )?;
        tx.execute(
            "DELETE FROM known_devices WHERE user_id = ?1 AND hash <> ?2 AND hash NOT IN
             (SELECT hash FROM known_devices WHERE user_id = ?1 AND hash <> ?2
              ORDER BY last_day DESC LIMIT ?3)",
            params![user_id, hash, MAX_KNOWN_DEVICES - 1],
        )?;
        Ok(tx.commit()?)
    }

    pub fn set_moderator(&self, id: &str, moderator: bool) -> Result<bool> {
        let changed = self
            .write()
            .execute("UPDATE users SET moderator = ?2 WHERE id = ?1", params![id, moderator])?;
        Ok(changed == 1)
    }

    /// Returns the ids of the photos whose files must be deleted.
    pub fn delete_user(&self, id: &str) -> Result<Vec<String>> {
        let mut db = self.write();
        let tx = db.transaction()?;
        let photos = tx
            .prepare("SELECT id FROM photos WHERE user_id = ?1")?
            .query_map([id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        // Everything else follows through ON DELETE CASCADE.
        tx.execute("DELETE FROM users WHERE id = ?1", [id])?;
        tx.commit()?;
        Ok(photos)
    }

    pub fn inactive_users(&self, before: Day) -> Result<Vec<String>> {
        self.list("SELECT id FROM users WHERE last_active_day < ?1", &[&before], |r| r.get(0))
    }

    /// Opens a session; the user is then active on that day.
    pub fn add_refresh_token(
        &self,
        hash: &[u8],
        user_id: &str,
        family: &str,
        expires_at: i64,
        now: i64,
    ) -> Result<()> {
        let mut db = self.write();
        let tx = db.transaction()?;
        tx.execute(
            "INSERT INTO refresh_tokens (hash, user_id, family, expires_at) VALUES (?1, ?2, ?3, ?4)",
            params![hash, user_id, family, expires_at],
        )?;
        tx.execute(
            "UPDATE users SET last_active_day = ?2 WHERE id = ?1",
            params![user_id, now / DAY_SECONDS],
        )?;
        Ok(tx.commit()?)
    }

    pub fn rotate_refresh_token(
        &self,
        old: &[u8],
        new: &[u8],
        expires_at: i64,
        now: i64,
    ) -> Result<Rotation> {
        let mut db = self.write();
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let found: Option<(String, String, i64, bool)> = tx
            .query_row(
                "SELECT user_id, family, expires_at, used FROM refresh_tokens WHERE hash = ?1",
                [old],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        let result = match found {
            None => Rotation::Unknown,
            Some((_, family, _, true)) => {
                tx.execute("DELETE FROM refresh_tokens WHERE family = ?1", [family])?;
                Rotation::Reused
            }
            Some((_, _, expiry, _)) if expiry <= now => Rotation::Unknown,
            Some((user_id, family, _, _)) => {
                tx.execute("UPDATE refresh_tokens SET used = 1 WHERE hash = ?1", [old])?;
                tx.execute(
                    "INSERT INTO refresh_tokens (hash, user_id, family, expires_at) VALUES (?1, ?2, ?3, ?4)",
                    params![new, user_id, family, expires_at],
                )?;
                tx.execute(
                    "UPDATE users SET last_active_day = ?2 WHERE id = ?1",
                    params![user_id, now / DAY_SECONDS],
                )?;
                Rotation::Done { user_id, session: family }
            }
        };
        tx.commit()?;
        Ok(result)
    }

    pub fn revoke_session(&self, hash: &[u8]) -> Result<()> {
        self.write().execute(
            "DELETE FROM refresh_tokens WHERE family IN
             (SELECT family FROM refresh_tokens WHERE hash = ?1)",
            [hash],
        )?;
        Ok(())
    }

    /// What the service keeps about a user besides what the user entered.
    pub fn activity(&self, user_id: &str) -> Result<Activity> {
        Ok(Activity {
            last_active: self
                .one("SELECT last_active_day FROM users WHERE id = ?1", &[&user_id], |r| r.get(0))?
                .unwrap_or_default(),
            sessions: self.list(
                "SELECT expires_at FROM refresh_tokens WHERE user_id = ?1 AND used = 0",
                &[&user_id],
                |r| r.get(0),
            )?,
            notifications: self.list(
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
            )?,
            confirmations: self.list(
                "SELECT day FROM confirmations WHERE ?1 IN (first_user, second_user) ORDER BY day",
                &[&user_id],
                |r| r.get(0),
            )?,
            known_devices: self.list(
                "SELECT last_day FROM known_devices WHERE user_id = ?1 ORDER BY last_day",
                &[&user_id],
                |r| r.get(0),
            )?,
        })
    }

    pub fn purge_accounts(&self, now: i64, today: Day) -> Result<()> {
        let db = self.write();
        db.execute("DELETE FROM refresh_tokens WHERE expires_at <= ?1", [now])?;
        let oldest = today - KNOWN_DEVICE_DAYS;
        db.execute("DELETE FROM known_devices WHERE last_day < ?1", [oldest])?;
        Ok(())
    }
}
