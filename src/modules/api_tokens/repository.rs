//! Tables `api_tokens` and `api_usage`.

use rusqlite::{Row, params};

use super::model::{ApiToken, DataAccess, KEEP_EXPIRED, MAX_TOKENS, Usage};
use crate::core::database::{Database, Result};
use crate::core::time::Day;

fn token_row(r: &Row) -> rusqlite::Result<ApiToken> {
    Ok(ApiToken {
        id: r.get(0)?,
        name: r.get(1)?,
        prefix: r.get(2)?,
        created_at: r.get(3)?,
        expires_at: r.get(4)?,
        last_used: r.get(5)?,
    })
}

impl Database {
    /// `false` when the user already has `MAX_TOKENS` that work, or was suspended.
    pub fn add_api_token(&self, user_id: &str, hash: &[u8], token: &ApiToken) -> Result<bool> {
        // One statement: two requests at once cannot both take the last place.
        let added = self.write().execute(
            "INSERT INTO api_tokens (id, user_id, hash, prefix, name, created_at, expires_at)
             SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7
             WHERE (SELECT COUNT(*) FROM api_tokens WHERE user_id = ?2 AND expires_at > ?6) < ?8
               AND EXISTS (SELECT 1 FROM users WHERE id = ?2 AND suspended_at IS NULL)",
            params![
                token.id,
                user_id,
                hash,
                token.prefix,
                token.name,
                token.created_at,
                token.expires_at,
                MAX_TOKENS
            ],
        )?;
        Ok(added == 1)
    }

    pub fn api_tokens(&self, user_id: &str) -> Result<Vec<ApiToken>> {
        self.list(
            "SELECT id, name, prefix, created_at, expires_at, last_used_day FROM api_tokens
             WHERE user_id = ?1 ORDER BY created_at DESC, id",
            &[&user_id],
            token_row,
        )
    }

    /// Whose token it is, if it still works.
    pub fn api_access(&self, hash: &[u8], now: i64) -> Result<Option<DataAccess>> {
        let sql = "SELECT id, user_id, last_used_day FROM api_tokens
                   WHERE hash = ?1 AND expires_at > ?2 AND EXISTS
                     (SELECT 1 FROM users WHERE id = user_id AND suspended_at IS NULL)";
        self.one(sql, &[&hash, &now], |r| {
            Ok(DataAccess { token_id: r.get(0)?, user_id: r.get(1)?, last_used: r.get(2)? })
        })
    }

    /// Once a day for each token. The account is in use too: it is not deleted
    /// for inactivity.
    pub fn touch_api_token(&self, access: &DataAccess, today: Day) -> Result<()> {
        let mut db = self.write();
        let tx = db.transaction()?;
        tx.execute(
            "UPDATE api_tokens SET last_used_day = ?2 WHERE id = ?1",
            params![access.token_id, today],
        )?;
        tx.execute(
            "UPDATE users SET last_active_day = MAX(last_active_day, ?2) WHERE id = ?1",
            params![access.user_id, today],
        )?;
        Ok(tx.commit()?)
    }

    pub fn delete_api_token(&self, user_id: &str, id: &str) -> Result<bool> {
        let sql = "DELETE FROM api_tokens WHERE id = ?1 AND user_id = ?2";
        Ok(self.write().execute(sql, [id, user_id])? == 1)
    }

    pub fn api_usage(&self, user_id: &str) -> Result<Option<Usage>> {
        let sql = "SELECT day, used FROM api_usage WHERE user_id = ?1";
        self.one(sql, &[&user_id], |r| Ok(Usage { day: r.get(0)?, used: r.get(1)? }))
    }

    /// Never lowers the count of a day: requests at once may save out of order.
    pub fn reserve_api_usage(&self, user_id: &str, usage: Usage) -> Result<()> {
        // Nothing is written for an account deleted in the meantime.
        self.write().execute(
            "INSERT INTO api_usage (user_id, day, used) SELECT id, ?2, ?3 FROM users WHERE id = ?1
             ON CONFLICT (user_id) DO UPDATE SET
               used = CASE WHEN day = excluded.day THEN MAX(used, excluded.used)
                           ELSE excluded.used END,
               day = excluded.day",
            params![user_id, usage.day, usage.used],
        )?;
        Ok(())
    }

    /// Replaces what was reserved by what was used, unless more was reserved since.
    pub fn settle_api_usage(&self, settled: &[(String, Usage, u32)]) -> Result<()> {
        let mut db = self.write();
        let tx = db.transaction()?;
        for (user_id, usage, reserved) in settled {
            tx.execute(
                "UPDATE api_usage SET used = ?3 WHERE user_id = ?1 AND day = ?2 AND used = ?4",
                params![user_id, usage.day, usage.used, reserved],
            )?;
        }
        Ok(tx.commit()?)
    }

    pub fn purge_api_access(&self, now: i64, today: Day) -> Result<()> {
        let db = self.write();
        db.execute("DELETE FROM api_tokens WHERE expires_at <= ?1", [now - KEEP_EXPIRED])?;
        db.execute("DELETE FROM api_usage WHERE day < ?1", [today])?;
        Ok(())
    }
}
