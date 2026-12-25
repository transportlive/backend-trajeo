//! Table `televisions`.

use std::collections::HashMap;

use rusqlite::{Row, params};

use super::super::model::Displayed;
use super::super::repository::displayed;
use super::model::{Asking, Television, UNCLAIMED_SECONDS};
use crate::core::database::{Database, Result};
use crate::core::time::Day;
use crate::modules::boards::model::UNUSED_DAYS;

const TELEVISION: &str = "SELECT t.id, t.board_id, t.name, t.created_at, t.used_day
    FROM televisions t JOIN boards b ON b.id = t.board_id";

fn television(row: &Row) -> rusqlite::Result<Television> {
    Ok(Television {
        id: row.get(0)?,
        board_id: row.get(1)?,
        name: row.get(2)?,
        created_at: row.get(3)?,
        used: row.get(4)?,
    })
}

/// What the owner confirmed.
pub struct NewTelevision<'a> {
    pub television: &'a Television,
    pub user_id: &'a str,
    /// Hash of the secret that waits.
    pub waiting: &'a [u8],
    /// How many the account may have.
    pub most: u32,
}

impl Database {
    /// Those of an account, by board.
    pub fn televisions(&self, user_id: &str) -> Result<HashMap<String, Vec<Television>>> {
        let sql = format!("{TELEVISION} WHERE b.user_id = ?1 ORDER BY t.created_at, t.rowid");
        let mut by_board: HashMap<_, Vec<_>> = HashMap::new();
        for found in self.list(&sql, &[&user_id], television)? {
            by_board.entry(found.board_id.clone()).or_default().push(found);
        }
        Ok(by_board)
    }

    /// `false` when the account has as many as it may, or the board is gone.
    pub fn add_television(&self, new: &NewTelevision) -> Result<bool> {
        // One statement: two requests at once cannot both take the last place.
        let added = self.write().execute(
            "INSERT INTO televisions (id, board_id, name, waiting_hash, created_at)
             SELECT ?1, b.id, ?3, ?4, ?5 FROM boards b WHERE b.id = ?2 AND b.user_id = ?6
               AND (SELECT COUNT(*) FROM televisions t JOIN boards o ON o.id = t.board_id
                    WHERE o.user_id = ?6) < ?7",
            params![
                new.television.id,
                new.television.board_id,
                new.television.name,
                new.waiting,
                new.television.created_at,
                new.user_id,
                new.most
            ],
        )?;
        Ok(added == 1)
    }

    /// Gives a connected television the secret with which it shows its board. Again if it
    /// asks again: an answer can be lost on its way. Until it was used once.
    pub fn claim_television(&self, waiting: &[u8], hash: &[u8], now: i64) -> Result<bool> {
        let changed = self.write().execute(
            "UPDATE televisions SET hash = ?2 WHERE waiting_hash = ?1 AND created_at > ?3",
            params![waiting, hash, now - UNCLAIMED_SECONDS],
        )?;
        Ok(changed == 1)
    }

    pub fn is_television_connected(&self, waiting: &[u8], now: i64) -> Result<bool> {
        let sql = "SELECT 1 FROM televisions WHERE waiting_hash = ?1 AND created_at > ?2";
        let found = self.one(sql, &[&waiting, &(now - UNCLAIMED_SECONDS)], |_| Ok(()))?;
        Ok(found.is_some())
    }

    pub fn disconnect_television(&self, user_id: &str, board: &str, id: &str) -> Result<bool> {
        let gone = self.write().execute(
            "DELETE FROM televisions WHERE id = ?1 AND board_id = ?2
               AND EXISTS (SELECT 1 FROM boards WHERE id = ?2 AND user_id = ?3)",
            [id, board, user_id],
        )?;
        Ok(gone == 1)
    }

    /// By the television itself.
    pub fn leave_television(&self, hash: &[u8]) -> Result<bool> {
        Ok(self.write().execute("DELETE FROM televisions WHERE hash = ?1", [hash])? == 1)
    }

    /// Nothing for the board of a suspended account.
    pub fn television_board(&self, hash: &[u8]) -> Result<Option<Displayed>> {
        let sql = "SELECT b.id, b.name, b.content, b.created_at, b.updated_at,
              b.link_created_at, b.link_used_day, u.id, u.kind,
              (SELECT COUNT(*) FROM boards o WHERE o.user_id = b.user_id
                 AND (o.created_at, o.rowid) < (b.created_at, b.rowid)),
              t.id, t.used_day,
              (SELECT COUNT(*) FROM televisions s JOIN boards o ON o.id = s.board_id
                 WHERE o.user_id = b.user_id
                 AND (s.created_at, s.rowid) < (t.created_at, t.rowid))
            FROM televisions t JOIN boards b ON b.id = t.board_id JOIN users u ON u.id = b.user_id
            WHERE t.hash = ?1 AND u.suspended_at IS NULL";
        self.one(sql, &[&hash], |row| {
            let asking = Asking { id: row.get(10)?, used: row.get(11)?, older: row.get(12)? };
            Ok(Displayed { television: Some(asking), ..displayed(row)? })
        })
    }

    /// Once a day for each. The account is in use too, as for a link. The secret that
    /// waited is over: the television has the other one.
    pub fn touch_television(&self, id: &str, owner: &str, today: Day) -> Result<()> {
        let mut db = self.write();
        let tx = db.transaction()?;
        tx.execute(
            "UPDATE televisions SET used_day = ?2, waiting_hash = NULL WHERE id = ?1",
            params![id, today],
        )?;
        tx.execute(
            "UPDATE users SET last_active_day = MAX(last_active_day, ?2) WHERE id = ?1",
            params![owner, today],
        )?;
        Ok(tx.commit()?)
    }

    /// Those that never came for their secret, and those that nobody has watched for long.
    pub fn purge_televisions(&self, now: i64, today: Day) -> Result<()> {
        self.write().execute(
            "DELETE FROM televisions WHERE ifnull(used_day < ?1, created_at <= ?2)",
            params![today - UNUSED_DAYS, now - UNCLAIMED_SECONDS],
        )?;
        Ok(())
    }
}
