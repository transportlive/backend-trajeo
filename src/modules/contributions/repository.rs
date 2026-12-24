//! The requests, and the log of what was decided.

use rusqlite::{OptionalExtension, Row, Transaction, params};

use super::model::{
    Change, Contribution, DAYS_ANSWERED, DAYS_UNANSWERED, Draft, Kept, Kind, Language,
    MOST_WAITING, Request, Sector, Sender, Spoken, State, Wish,
};
use crate::core::database::{DAY_SECONDS, Database, Result};
use crate::core::random::random_id;

const COLUMNS: &str = "id, kind, language, name, sector, contact, request, wishes, languages, \
     email, message, created_at, state, decided_at, note";

fn joined<T: Copy>(values: &[T], word: fn(T) -> &'static str) -> String {
    values.iter().map(|value| word(*value)).collect::<Vec<_>>().join(" ")
}

fn separate<T>(words: &str, parse: fn(&str) -> Option<T>) -> Vec<T> {
    words.split(' ').filter_map(parse).collect()
}

/// A word that this version does not know: written by a later one.
fn known<T>(row: &Row, column: usize, parse: fn(&str) -> Option<T>) -> rusqlite::Result<T> {
    let word: String = row.get(column)?;
    parse(&word).ok_or_else(|| {
        let kind = rusqlite::types::Type::Text;
        rusqlite::Error::FromSqlConversionFailure(column, kind, format!("unknown {word}").into())
    })
}

fn contribution(row: &Row) -> rusqlite::Result<Contribution> {
    let sender = match known(row, 1, Kind::parse)? {
        Kind::Person => Sender::Person {
            github: row.get(3)?,
            wishes: separate(&row.get::<_, String>(7)?, Wish::parse),
            languages: separate(&row.get::<_, String>(8)?, Spoken::parse),
        },
        Kind::Institution => Sender::Institution {
            organisation: row.get(3)?,
            sector: known(row, 4, Sector::parse)?,
            contact: row.get(5)?,
            request: known(row, 6, Request::parse)?,
        },
    };
    Ok(Contribution {
        id: row.get(0)?,
        draft: Draft {
            language: known(row, 2, Language::parse)?,
            sender,
            email: row.get(9)?,
            message: row.get(10)?,
        },
        created_at: row.get(11)?,
        state: known(row, 12, State::parse)?,
        decided_at: row.get(13)?,
        note: row.get(14)?,
    })
}

/// Who did what, and never what the request says.
fn write_log(tx: &Transaction, now: i64, moderator: &str, id: &str, decision: &str) -> Result<()> {
    tx.execute(
        "INSERT INTO moderation_log (at, moderator, subject, decision, reason)
         VALUES (?1, ?2, ?3, ?4, '')",
        params![now, moderator, format!("contribution:{id}"), decision],
    )?;
    Ok(())
}

/// Makes room for a newcomer: deletes the oldest waiting request that repeats an
/// earlier one, by the same name or with the same text. The first of them stays, so
/// that nobody removes the request of another by copying his name.
fn drop_a_repeat(tx: &Transaction) -> Result<bool> {
    let count = tx.execute(
        "DELETE FROM contributions WHERE rowid = (
           SELECT later.rowid FROM contributions later
           WHERE later.state = 'new' AND later.note = '' AND EXISTS (
             SELECT 1 FROM contributions first
             WHERE first.state = 'new' AND first.kind = later.kind AND first.rowid < later.rowid
               AND (first.name = later.name COLLATE NOCASE OR first.message = later.message))
           ORDER BY later.rowid LIMIT 1)",
        [],
    )?;
    Ok(count > 0)
}

impl Database {
    pub fn add_contribution(&self, draft: &Draft, now: i64) -> Result<Kept> {
        let none = (None::<&str>, None::<&str>, None::<&str>);
        let ((sector, contact, request), wishes, languages) = match &draft.sender {
            Sender::Person { wishes, languages, .. } => {
                (none, joined(wishes, Wish::as_str), joined(languages, Spoken::as_str))
            }
            Sender::Institution { sector, contact, request, .. } => {
                let own = (Some(sector.as_str()), Some(contact.as_str()), Some(request.as_str()));
                (own, String::new(), String::new())
            }
        };
        let (kind, name) = (draft.sender.kind().as_str(), draft.sender.name());
        let mut db = self.write();
        let tx = db.transaction()?;
        let is_known: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM contributions WHERE state = 'new' AND kind = ?1
               AND name = ?2 AND email IS ?3 AND message = ?4)",
            params![kind, name, draft.email, draft.message],
            |row| row.get(0),
        )?;
        if is_known {
            return Ok(Kept::Known);
        }
        let waiting: u32 =
            tx.query_row("SELECT COUNT(*) FROM contributions WHERE state = 'new'", [], |row| {
                row.get(0)
            })?;
        if waiting >= MOST_WAITING && !drop_a_repeat(&tx)? {
            return Ok(Kept::Full);
        }
        tx.execute(
            &format!(
                "INSERT INTO contributions ({COLUMNS})
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, 'new', NULL, '')"
            ),
            params![
                random_id(),
                kind,
                draft.language.as_str(),
                name,
                sector,
                contact,
                request,
                wishes,
                languages,
                draft.email,
                draft.message,
                now
            ],
        )?;
        tx.commit()?;
        Ok(Kept::Added)
    }

    /// The newest first.
    pub fn contributions(
        &self,
        state: Option<State>,
        offset: u32,
        limit: u32,
    ) -> Result<Vec<Contribution>> {
        self.list(
            &format!(
                "SELECT {COLUMNS} FROM contributions WHERE ?1 IS NULL OR state = ?1
                 ORDER BY created_at DESC, id LIMIT ?3 OFFSET ?2"
            ),
            &[&state.map(State::as_str), &offset, &limit],
            contribution,
        )
    }

    pub fn contribution(&self, id: &str) -> Result<Option<Contribution>> {
        self.one(
            &format!("SELECT {COLUMNS} FROM contributions WHERE id = ?1"),
            &[&id],
            contribution,
        )
    }

    pub fn waiting_contributions(&self) -> Result<u32> {
        let sql = "SELECT COUNT(*) FROM contributions WHERE state = 'new'";
        Ok(self.one(sql, &[], |row| row.get(0))?.unwrap_or(0))
    }

    /// Nothing happens when it does not exist any more.
    pub fn change_contribution(
        &self,
        id: &str,
        change: &Change,
        moderator: &str,
        now: i64,
    ) -> Result<()> {
        let mut db = self.write();
        let tx = db.transaction()?;
        let sql = "SELECT state FROM contributions WHERE id = ?1";
        let before: Option<String> = tx.query_row(sql, [id], |row| row.get(0)).optional()?;
        let Some(before) = before else { return Ok(()) };
        if let Some(note) = &change.note {
            tx.execute("UPDATE contributions SET note = ?2 WHERE id = ?1", params![id, note])?;
        }
        // The time to keep it starts again with a new state only.
        if let Some(state) = change.state.filter(|state| state.as_str() != before) {
            let decided_at = (state != State::New).then_some(now);
            tx.execute(
                "UPDATE contributions SET state = ?2, decided_at = ?3 WHERE id = ?1",
                params![id, state.as_str(), decided_at],
            )?;
            write_log(&tx, now, moderator, id, state.as_str())?;
        }
        tx.commit()?;
        Ok(())
    }

    /// `false` when it did not exist.
    pub fn delete_contribution(&self, id: &str, moderator: &str, now: i64) -> Result<bool> {
        let mut db = self.write();
        let tx = db.transaction()?;
        let is_deleted = tx.execute("DELETE FROM contributions WHERE id = ?1", [id])? == 1;
        if is_deleted {
            write_log(&tx, now, moderator, id, "deleted")?;
        }
        tx.commit()?;
        Ok(is_deleted)
    }

    pub fn purge_contributions(&self, now: i64) -> Result<()> {
        self.write().execute(
            "DELETE FROM contributions
             WHERE decided_at < ?1 OR (decided_at IS NULL AND created_at < ?2)",
            [now - DAYS_ANSWERED * DAY_SECONDS, now - DAYS_UNANSWERED * DAY_SECONDS],
        )?;
        Ok(())
    }
}
