//! Saved ways.

use rusqlite::params;

use super::model::{Commute, MAX_COMMUTES};
use crate::core::database::{Database, Result};

impl Database {
    pub fn commutes(&self, user_id: &str) -> Result<Vec<Commute>> {
        self.list(
            "SELECT id, name, from_stop, to_stop, routes, days, from_minute, to_minute
             FROM commutes WHERE user_id = ?1 ORDER BY created_at, rowid",
            &[&user_id],
            |r| {
                let routes: String = r.get(4)?;
                Ok(Commute {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    from_stop: r.get(2)?,
                    to_stop: r.get(3)?,
                    routes: serde_json::from_str(&routes).unwrap_or_default(),
                    days: r.get(5)?,
                    from_minute: r.get(6)?,
                    to_minute: r.get(7)?,
                })
            },
        )
    }

    /// `false` when the user already has `MAX_COMMUTES`.
    pub fn add_commute(&self, user_id: &str, c: &Commute, now: i64) -> Result<bool> {
        let added = self.write().execute(
            "INSERT INTO commutes (id, user_id, name, from_stop, to_stop, routes, days,
             from_minute, to_minute, created_at)
             SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10
             WHERE (SELECT COUNT(*) FROM commutes WHERE user_id = ?2) < ?11",
            params![
                c.id,
                user_id,
                c.name,
                c.from_stop,
                c.to_stop,
                serde_json::to_string(&c.routes)?,
                c.days,
                c.from_minute,
                c.to_minute,
                now,
                MAX_COMMUTES
            ],
        )?;
        Ok(added == 1)
    }

    pub fn update_commute(&self, user_id: &str, c: &Commute) -> Result<bool> {
        let changed = self.write().execute(
            "UPDATE commutes SET name = ?3, from_stop = ?4, to_stop = ?5, routes = ?6, days = ?7,
             from_minute = ?8, to_minute = ?9 WHERE id = ?1 AND user_id = ?2",
            params![
                c.id,
                user_id,
                c.name,
                c.from_stop,
                c.to_stop,
                serde_json::to_string(&c.routes)?,
                c.days,
                c.from_minute,
                c.to_minute
            ],
        )?;
        Ok(changed == 1)
    }

    pub fn delete_commute(&self, user_id: &str, id: &str) -> Result<bool> {
        let sql = "DELETE FROM commutes WHERE id = ?1 AND user_id = ?2";
        Ok(self.write().execute(sql, [id, user_id])? == 1)
    }
}
