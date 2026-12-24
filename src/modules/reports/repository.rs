//! Reports waiting for their settlement, and what they earned.

use rusqlite::{Row, params};

use super::model::{Credit, Progress, Report};
use crate::core::database::{Database, Result};
use crate::core::time::Day;

/// Pairs of accounts that confirmed each other are remembered for a week.
const CONFIRMATION_DAYS: Day = 7;

fn report_row(row: &Row) -> rusqlite::Result<Report> {
    Ok(Report {
        user_id: row.get(0)?,
        trip_id: row.get(1)?,
        day: row.get(2)?,
        level: row.get(3)?,
        at: row.get(4)?,
    })
}

const REPORT: &str = "SELECT user_id, trip_id, day, level, at FROM reports";

impl Database {
    pub fn put_report(&self, r: &Report) -> Result<()> {
        self.write().execute(
            "INSERT INTO reports (user_id, trip_id, day, level, at) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT DO UPDATE SET level = ?4, at = ?5",
            params![r.user_id, r.trip_id, r.day, r.level, r.at],
        )?;
        Ok(())
    }

    pub fn reports_before(&self, day: Day) -> Result<Vec<Report>> {
        self.list(
            &format!("{REPORT} WHERE day < ?1 ORDER BY day, trip_id, at"),
            &[&day],
            report_row,
        )
    }

    pub fn reports_of(&self, user_id: &str) -> Result<Vec<Report>> {
        self.list(&format!("{REPORT} WHERE user_id = ?1"), &[&user_id], report_row)
    }

    pub fn recent_confirmations(&self) -> Result<Vec<(String, String)>> {
        self.list("SELECT first_user, second_user FROM confirmations", &[], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
    }

    /// Days on which another rider confirmed a report of this user, or the reverse.
    pub fn confirmation_days(&self, user_id: &str) -> Result<Vec<Day>> {
        self.list(
            "SELECT day FROM confirmations WHERE ?1 IN (first_user, second_user) ORDER BY day",
            &[&user_id],
            |r| r.get(0),
        )
    }

    /// Applies the credits and deletes the settled reports in one transaction.
    pub fn settle(
        &self,
        credits: &[Credit],
        pairs: &[(String, String)],
        before: Day,
    ) -> Result<()> {
        let mut db = self.write();
        let tx = db.transaction()?;
        for credit in credits {
            let gain = &credit.gain;
            tx.execute(
                "INSERT INTO progress (user_id, points, confirmed, seconded, seats)
                 VALUES (?1, ?2, ?3, ?4, ?5) ON CONFLICT DO UPDATE SET points = points + ?2,
                 confirmed = confirmed + ?3, seconded = seconded + ?4, seats = seats + ?5",
                params![credit.user_id, gain.points, gain.confirmed, gain.seconded, gain.seats],
            )?;
            tx.execute(
                "UPDATE users SET trust = MIN(1.0, MAX(?3, trust + ?2)) WHERE id = ?1",
                params![
                    credit.user_id,
                    credit.trust_change,
                    crate::modules::reports::progress::TRUST_FLOOR
                ],
            )?;
        }
        for (first, second) in pairs {
            tx.execute(
                "INSERT OR REPLACE INTO confirmations (first_user, second_user, day) VALUES (?1, ?2, ?3)",
                params![first, second, before],
            )?;
        }
        tx.execute(
            "INSERT INTO progress (user_id, reports)
             SELECT user_id, COUNT(*) FROM reports WHERE day < ?1 GROUP BY user_id
             ON CONFLICT DO UPDATE SET reports = reports + excluded.reports",
            [before],
        )?;
        tx.execute("DELETE FROM reports WHERE day < ?1", [before])?;
        Ok(tx.commit()?)
    }

    pub fn progress(&self, user_id: &str) -> Result<Progress> {
        let found = self.one(
            "SELECT points, confirmed, seconded, seats, reports FROM progress WHERE user_id = ?1",
            &[&user_id],
            |r| {
                Ok(Progress {
                    points: r.get(0)?,
                    confirmed: r.get(1)?,
                    seconded: r.get(2)?,
                    seats: r.get(3)?,
                    reports: r.get(4)?,
                })
            },
        )?;
        Ok(found.unwrap_or_default())
    }

    pub fn purge_confirmations(&self, today: Day) -> Result<()> {
        let oldest = today - CONFIRMATION_DAYS;
        self.write().execute("DELETE FROM confirmations WHERE day < ?1", [oldest])?;
        Ok(())
    }
}
