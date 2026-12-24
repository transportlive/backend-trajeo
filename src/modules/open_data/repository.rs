//! Monthly punctuality counters.

use std::io::Write;

use rusqlite::{Row, params};

use super::model::{Punctuality, PunctualityKey};
use crate::core::database::{Database, Result};
use crate::core::figures;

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

    /// Forgets the counters of a month. An hour at a time: the others can write
    /// meanwhile, and the log of the database stays small.
    pub fn delete_punctuality(&self, month: &str) -> Result<()> {
        for hour in 0..24 {
            let sql = "DELETE FROM punctuality WHERE month = ?1 AND hour = ?2";
            self.write().execute(sql, params![month, hour])?;
        }
        Ok(())
    }

    /// Writes a month as CSV, without the cells below `minimum` passages, by route,
    /// stop and hour.
    pub fn export_punctuality(
        &self,
        month: &str,
        minimum: i64,
        out: &mut dyn Write,
    ) -> Result<u64> {
        // The table has the hour first. Its hours are read side by side: sorting a
        // month would take a temporary file larger than the /tmp of the container.
        let db = self.read();
        let sql = "SELECT route_id, stop_id, passages, delay_sum, on_time FROM punctuality
             WHERE month = ?1 AND hour = ?2 AND passages >= ?3 ORDER BY route_id, stop_id";
        let mut statements =
            (0..24).map(|_| db.prepare(sql)).collect::<rusqlite::Result<Vec<_>>>()?;
        let mut hours = Vec::new();
        for (hour, statement) in statements.iter_mut().enumerate() {
            hours.push(statement.query_map(params![month, hour as i64, minimum], cell)?);
        }
        let mut heads = Vec::new();
        for rows in &mut hours {
            heads.push(rows.next().transpose()?);
        }
        let mut count = 0;
        loop {
            let known = (0..).zip(&heads).filter_map(|(hour, head)| Some((hour, head.as_ref()?)));
            // The first of equals: the smallest hour.
            let first = known.min_by_key(|(_, cell)| (&cell.route, &cell.stop));
            let Some((hour, Cell { route, stop, passages, delay, on_time })) = first else {
                return Ok(count);
            };
            let hour: usize = hour;
            let share = figures::share(*on_time as f64 / *passages as f64, *passages as u64);
            let delay = delay / passages;
            // One daily trip can be alone in its cell.
            let rounded = figures::count(*passages as u64).unwrap_or(figures::MINIMUM);
            writeln!(out, "{month},{route},{stop},{hour},{rounded},{delay},{share:.3}")?;
            count += 1;
            heads[hour] = hours[hour].next().transpose()?;
        }
    }
}

struct Cell {
    route: String,
    stop: String,
    passages: i64,
    delay: i64,
    on_time: i64,
}

fn cell(row: &Row) -> rusqlite::Result<Cell> {
    Ok(Cell {
        route: row.get(0)?,
        stop: row.get(1)?,
        passages: row.get(2)?,
        delay: row.get(3)?,
        on_time: row.get(4)?,
    })
}
