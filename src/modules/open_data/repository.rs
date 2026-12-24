//! Monthly punctuality counters.

use std::io::Write;

use rusqlite::params;

use super::model::{Punctuality, PunctualityKey};
use crate::core::database::{Database, Result};

impl Database {
    pub fn add_punctuality(&self, rows: &[(PunctualityKey, Punctuality)]) -> Result<()> {
        let mut db = self.write();
        let tx = db.transaction()?;
        {
            let mut statement = tx.prepare_cached(
                "INSERT INTO punctuality (month, route_id, stop_id, hour, passages, delay_sum, on_time)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) ON CONFLICT DO UPDATE SET
                 passages = passages + ?5, delay_sum = delay_sum + ?6, on_time = on_time + ?7",
            )?;
            for (key, value) in rows {
                statement.execute(params![
                    key.month,
                    key.route_id,
                    key.stop_id,
                    key.hour,
                    value.passages,
                    value.delay_sum,
                    value.on_time
                ])?;
            }
        }
        Ok(tx.commit()?)
    }

    pub fn punctuality_months(&self) -> Result<Vec<String>> {
        self.list("SELECT DISTINCT month FROM punctuality ORDER BY month", &[], |r| r.get(0))
    }

    /// Writes a month as CSV, without the cells below `minimum` passages.
    pub fn export_punctuality(
        &self,
        month: &str,
        minimum: i64,
        out: &mut dyn Write,
    ) -> Result<u64> {
        let db = self.read();
        let mut statement = db.prepare_cached(
            "SELECT route_id, stop_id, hour, passages, delay_sum, on_time FROM punctuality
             WHERE month = ?1 AND passages >= ?2",
        )?;
        let mut rows = statement.query(params![month, minimum])?;
        let mut count = 0;
        while let Some(row) = rows.next()? {
            let (route, stop): (String, String) = (row.get(0)?, row.get(1)?);
            let (hour, passages): (i64, i64) = (row.get(2)?, row.get(3)?);
            let (delay, on_time): (i64, i64) = (row.get(4)?, row.get(5)?);
            let share = on_time as f64 / passages as f64;
            writeln!(
                out,
                "{month},{route},{stop},{hour},{passages},{},{share:.3}",
                delay / passages
            )?;
            count += 1;
        }
        Ok(count)
    }
}
