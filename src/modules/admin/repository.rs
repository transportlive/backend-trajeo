//! Reads the accounts and the log, and keeps the totals of each day.

use rusqlite::{Row, params};

use super::model::*;
use crate::core::database::{DAY_SECONDS, Database, Result};
use crate::core::time::Day;
use crate::modules::accounts::model::Kind;

const ACCOUNT: &str = "SELECT id, email, display_name, kind, moderator, created_at, suspended_at,
    (SELECT COUNT(*) FROM boards b WHERE b.user_id = users.id) FROM users";

const ENTRY: &str = "SELECT l.at, l.admin, ifnull(nullif(l.admin_name, ''), a.display_name), l.account, u.display_name, l.action,
    l.reason FROM admin_log l LEFT JOIN users a ON a.id = l.admin
    LEFT JOIN users u ON u.id = l.account";

fn account(row: &Row) -> rusqlite::Result<Account> {
    Ok(Account {
        id: row.get(0)?,
        email: row.get(1)?,
        display_name: row.get(2)?,
        kind: Kind::parse(&row.get::<_, String>(3)?),
        moderator: row.get(4)?,
        created_at: row.get(5)?,
        suspended_at: row.get(6)?,
        boards: row.get(7)?,
    })
}

fn entry(row: &Row) -> rusqlite::Result<Entry> {
    Ok(Entry {
        at: row.get(0)?,
        admin: row.get(1)?,
        admin_name: row.get(2)?,
        account: row.get(3)?,
        account_name: row.get(4)?,
        action: row.get(5)?,
        reason: row.get(6)?,
    })
}

impl Database {
    pub fn search_accounts(
        &self,
        search: &Search,
        (offset, limit): (u32, u32),
    ) -> Result<Vec<Account>> {
        // `instr` and not LIKE: what is typed is never a pattern.
        self.list(
            &format!(
                "{ACCOUNT} WHERE (?1 = '' OR instr(lower_all(email), ?1) OR id = ?2
                   OR instr(lower_all(display_name), ?1))
                 AND (?3 IS NULL OR kind = ?3)
                 AND (?4 IS NULL OR (suspended_at IS NOT NULL) = ?4)
                 ORDER BY created_at DESC, id LIMIT ?6 OFFSET ?5"
            ),
            &[
                &search.text,
                &search.id,
                &search.kind.map(Kind::as_str),
                &search.is_suspended,
                &offset,
                &limit,
            ],
            account,
        )
    }

    pub fn account(&self, id: &str) -> Result<Option<Account>> {
        self.one(&format!("{ACCOUNT} WHERE id = ?1"), &[&id], account)
    }

    /// One more account whose page this admin opened today.
    pub fn count_opened(&self, admin: &str, today: Day) -> Result<()> {
        self.write().execute(
            "INSERT INTO admin_reads VALUES (?2, ?1, 1)
             ON CONFLICT DO UPDATE SET opened = opened + 1",
            params![admin, today],
        )?;
        Ok(())
    }

    /// What this admin did, whole: it is his own copy.
    pub fn acts_of(&self, admin: &str) -> Result<Vec<Entry>> {
        self.list(&format!("{ENTRY} WHERE l.admin = ?1 ORDER BY l.id DESC"), &[&admin], entry)
    }

    /// The newest first; about one account or all of them.
    pub fn admin_log(
        &self,
        about: Option<&str>,
        (offset, limit): (u32, u32),
    ) -> Result<Vec<Entry>> {
        self.list(
            &format!(
                "{ENTRY} WHERE ?1 IS NULL OR l.account = ?1 ORDER BY l.id DESC LIMIT ?3 OFFSET ?2"
            ),
            &[&about, &offset, &limit],
            entry,
        )
    }

    pub fn totals(&self) -> Result<Totals> {
        let kinds = self.list("SELECT kind, COUNT(*) FROM users GROUP BY kind", &[], |row| {
            Ok((Kind::parse(&row.get::<_, String>(0)?), row.get(1)?))
        })?;
        let found = self.one(
            "SELECT (SELECT COUNT(*) FROM users WHERE suspended_at IS NOT NULL),
               (SELECT COUNT(*) FROM users WHERE moderator),
               (SELECT COUNT(*) FROM administration_requests WHERE state = 'new'),
               (SELECT COUNT(*) FROM boards),
               (SELECT COUNT(*) FROM boards WHERE link_hash IS NOT NULL),
               (SELECT COUNT(*) FROM api_tokens WHERE expires_at > unixepoch()),
               (SELECT COUNT(*) FROM televisions)",
            &[],
            |row| {
                Ok(Totals {
                    kinds: Vec::new(),
                    suspended: row.get(0)?,
                    moderators: row.get(1)?,
                    waiting_requests: row.get(2)?,
                    boards: row.get(3)?,
                    links: row.get(4)?,
                    api_tokens: row.get(5)?,
                    televisions: row.get(6)?,
                })
            },
        )?;
        Ok(Totals { kinds, ..found.unwrap_or_default() })
    }

    pub fn usage_since(&self, day: Day) -> Result<Vec<Total>> {
        let sql = "SELECT day, name, value FROM usage_days WHERE day >= ?1 ORDER BY day";
        self.list(sql, &[&day], |row| {
            Ok(Total { day: row.get(0)?, name: row.get(1)?, value: row.get(2)? })
        })
    }

    pub fn add_usage(&self, day: Day, counted: &Counted) -> Result<()> {
        let mut db = self.write();
        let tx = db.transaction()?;
        for (name, value) in [(REQUESTS, counted.requests), (ERRORS, counted.errors)] {
            tx.execute(
                "INSERT INTO usage_days VALUES (?1, ?2, ?3)
                 ON CONFLICT DO UPDATE SET value = value + excluded.value",
                params![day, name, value as i64],
            )?;
        }
        for (name, value) in [(MOST_LIVE, counted.live), (MOST_DISPLAYS, counted.displays)] {
            tx.execute(
                "INSERT INTO usage_days VALUES (?1, ?2, ?3)
                 ON CONFLICT DO UPDATE SET value = MAX(value, excluded.value)",
                params![day, name, value as i64],
            )?;
        }
        Ok(tx.commit()?)
    }

    pub fn purge_admin(&self, now: i64, today: Day) -> Result<()> {
        let mut db = self.write();
        let tx = db.transaction()?;
        // One line for a day that is over, and none for an account.
        tx.execute(
            "INSERT INTO admin_log (at, admin, account, action, reason, admin_name)
             SELECT ?1, r.admin, '', 'opened:' || r.opened, '', ifnull(u.display_name, '')
             FROM admin_reads r LEFT JOIN users u ON u.id = r.admin WHERE r.day < ?2
             ORDER BY r.day, r.admin",
            params![now, today],
        )?;
        tx.execute("DELETE FROM admin_reads WHERE day < ?1", [today])?;
        tx.commit()?;
        // The database itself refuses to lose a younger line.
        db.execute("DELETE FROM admin_log WHERE at <= ?1", [now - LOG_DAYS * DAY_SECONDS])?;
        db.execute("DELETE FROM usage_days WHERE day < ?1", [today - USAGE_DAYS])?;
        Ok(())
    }
}
