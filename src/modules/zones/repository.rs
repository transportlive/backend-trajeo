//! Saved circles.

use rusqlite::params;

use super::model::{MAX_ZONES, Zone};
use crate::core::database::{Database, Result};

impl Database {
    pub fn zones(&self, user_id: &str) -> Result<Vec<Zone>> {
        self.list(
            "SELECT id, name, lat, lon, radius FROM zones WHERE user_id = ?1
             ORDER BY created_at, rowid",
            &[&user_id],
            |r| {
                Ok(Zone {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    lat: r.get(2)?,
                    lon: r.get(3)?,
                    radius: r.get(4)?,
                })
            },
        )
    }

    /// `false` when the user already has `MAX_ZONES`.
    pub fn add_zone(&self, user_id: &str, z: &Zone, now: i64) -> Result<bool> {
        // One statement: two requests at once cannot both take the last place.
        let added = self.write().execute(
            "INSERT INTO zones (id, user_id, name, lat, lon, radius, created_at)
             SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7
             WHERE (SELECT COUNT(*) FROM zones WHERE user_id = ?2) < ?8",
            params![z.id, user_id, z.name, z.lat, z.lon, z.radius, now, MAX_ZONES],
        )?;
        Ok(added == 1)
    }

    pub fn update_zone(&self, user_id: &str, z: &Zone) -> Result<bool> {
        let changed = self.write().execute(
            "UPDATE zones SET name = ?3, lat = ?4, lon = ?5, radius = ?6
             WHERE id = ?1 AND user_id = ?2",
            params![z.id, user_id, z.name, z.lat, z.lon, z.radius],
        )?;
        Ok(changed == 1)
    }

    pub fn delete_zone(&self, user_id: &str, id: &str) -> Result<bool> {
        let sql = "DELETE FROM zones WHERE id = ?1 AND user_id = ?2";
        Ok(self.write().execute(sql, [id, user_id])? == 1)
    }
}
