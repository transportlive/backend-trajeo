//! Followed lines and stops.

use rusqlite::{OptionalExtension, Row, params};

use super::model::{Favorite, FavoriteKind, MAX_FAVORITES};
use crate::core::database::{Database, Result};
use crate::modules::mail::model::Language;

fn favorite_row(row: &Row) -> rusqlite::Result<Favorite> {
    let kind: String = row.get(1)?;
    Ok(Favorite {
        user_id: row.get(0)?,
        kind: FavoriteKind::parse(&kind).unwrap_or(FavoriteKind::Route),
        id: row.get(2)?,
        alerts: row.get(3)?,
        delay_minutes: row.get(4)?,
        days: row.get(5)?,
        from_minute: row.get(6)?,
        to_minute: row.get(7)?,
        created_at: row.get(8)?,
        language: Language::parse(&row.get::<_, String>(9)?),
    })
}

const FAVORITE: &str = "SELECT user_id, kind, id, alerts, delay_minutes, days, from_minute,
    to_minute, created_at, (SELECT language FROM users WHERE users.id = user_id) FROM favorites";

impl Database {
    pub fn favorites(&self, user_id: &str) -> Result<Vec<Favorite>> {
        self.list(
            &format!("{FAVORITE} WHERE user_id = ?1 ORDER BY created_at, id"),
            &[&user_id],
            favorite_row,
        )
    }

    /// When it was first saved, or `None` for a new one past the limit.
    pub fn put_favorite(&self, f: &Favorite) -> Result<Option<i64>> {
        // One statement: two requests at once cannot both take the last place.
        let sql = "INSERT INTO favorites (user_id, kind, id, alerts, delay_minutes, days,
             from_minute, to_minute, created_at) SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9
             WHERE EXISTS (SELECT 1 FROM favorites WHERE user_id = ?1 AND kind = ?2 AND id = ?3)
             OR (SELECT COUNT(*) FROM favorites WHERE user_id = ?1) < ?10
             ON CONFLICT DO UPDATE SET alerts = ?4, delay_minutes = ?5, days = ?6,
             from_minute = ?7, to_minute = ?8 RETURNING created_at";
        let values = params![
            f.user_id,
            f.kind.as_str(),
            f.id,
            f.alerts,
            f.delay_minutes,
            f.days,
            f.from_minute,
            f.to_minute,
            f.created_at,
            MAX_FAVORITES
        ];
        Ok(self.write().query_row(sql, values, |r| r.get(0)).optional()?)
    }

    pub fn delete_favorite(&self, user_id: &str, kind: FavoriteKind, id: &str) -> Result<bool> {
        let deleted = self.write().execute(
            "DELETE FROM favorites WHERE user_id = ?1 AND kind = ?2 AND id = ?3",
            params![user_id, kind.as_str(), id],
        )?;
        Ok(deleted == 1)
    }

    /// Favourites that ask for notifications and whose user has a device.
    pub fn notifying_favorites(&self) -> Result<Vec<Favorite>> {
        let sql = format!(
            "{FAVORITE} WHERE (alerts = 1 OR delay_minutes IS NOT NULL)
             AND user_id IN (SELECT user_id FROM devices)"
        );
        self.list(&sql, &[], favorite_row)
    }
}
