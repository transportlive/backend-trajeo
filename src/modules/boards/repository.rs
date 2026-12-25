//! Table `boards`.

use rusqlite::{Row, params};

use super::model::{Board, Content, Displayed, UNUSED_DAYS};
use crate::core::database::{Database, Result};
use crate::core::time::Day;
use crate::modules::accounts::model::Kind;

const BOARD: &str = "SELECT b.id, b.name, b.content, b.created_at, b.updated_at,
    b.link_created_at, b.link_used_day FROM boards b";

fn board(row: &Row) -> rusqlite::Result<Board> {
    let content: String = row.get(2)?;
    let content = serde_json::from_str(&content).map_err(|error| {
        let kind = rusqlite::types::Type::Text;
        rusqlite::Error::FromSqlConversionFailure(2, kind, Box::new(error))
    })?;
    Ok(Board {
        id: row.get(0)?,
        name: row.get(1)?,
        content,
        created_at: row.get(3)?,
        updated_at: row.get(4)?,
        link_created_at: row.get(5)?,
        link_used: row.get(6)?,
        televisions: Vec::new(),
    })
}

/// A board, then its owner, his kind and how many of his boards are older.
pub(super) fn displayed(row: &Row) -> rusqlite::Result<Displayed> {
    Ok(Displayed {
        board: board(row)?,
        owner: row.get(7)?,
        owner_kind: Kind::parse(&row.get::<_, String>(8)?),
        older: row.get(9)?,
        television: None,
    })
}

impl Database {
    pub fn boards(&self, user_id: &str) -> Result<Vec<Board>> {
        let sql = format!("{BOARD} WHERE b.user_id = ?1 ORDER BY b.created_at, b.rowid");
        let mut televisions = self.televisions(user_id)?;
        let mut boards = self.list(&sql, &[&user_id], board)?;
        for board in &mut boards {
            board.televisions = televisions.remove(&board.id).unwrap_or_default();
        }
        Ok(boards)
    }

    pub fn board(&self, user_id: &str, id: &str) -> Result<Option<Board>> {
        Ok(self.boards(user_id)?.into_iter().find(|board| board.id == id))
    }

    /// `false` when the account has as many as it may.
    pub fn add_board(&self, user_id: &str, new: &Board, most: u32) -> Result<bool> {
        // One statement: two requests at once cannot both take the last place.
        let added = self.write().execute(
            "INSERT INTO boards (id, user_id, name, content, created_at, updated_at)
             SELECT ?1, ?2, ?3, ?4, ?5, ?5
             WHERE (SELECT COUNT(*) FROM boards WHERE user_id = ?2) < ?6",
            params![
                new.id,
                user_id,
                new.name,
                serde_json::to_string(&new.content)?,
                new.created_at,
                most
            ],
        )?;
        Ok(added == 1)
    }

    pub fn change_board(
        &self,
        user_id: &str,
        id: &str,
        (name, content): (&str, &Content),
        now: i64,
    ) -> Result<bool> {
        let changed = self.write().execute(
            "UPDATE boards SET name = ?3, content = ?4, updated_at = ?5
             WHERE id = ?1 AND user_id = ?2",
            params![id, user_id, name, serde_json::to_string(content)?, now],
        )?;
        Ok(changed == 1)
    }

    pub fn delete_board(&self, user_id: &str, id: &str) -> Result<bool> {
        let sql = "DELETE FROM boards WHERE id = ?1 AND user_id = ?2";
        Ok(self.write().execute(sql, [id, user_id])? == 1)
    }

    /// A new secret takes the place of the old one, which opens nothing any more;
    /// `None` only removes it.
    pub fn set_board_link(
        &self,
        user_id: &str,
        id: &str,
        hash: Option<&[u8]>,
        now: i64,
    ) -> Result<bool> {
        let changed = self.write().execute(
            "UPDATE boards SET link_hash = ?3, link_used_day = NULL,
               link_created_at = CASE WHEN ?3 IS NULL THEN NULL ELSE ?4 END
             WHERE id = ?1 AND user_id = ?2",
            params![id, user_id, hash, now],
        )?;
        Ok(changed == 1)
    }

    /// Nothing for the board of a suspended account.
    pub fn displayed_board(&self, hash: &[u8]) -> Result<Option<Displayed>> {
        let sql = "SELECT b.id, b.name, b.content, b.created_at, b.updated_at,
              b.link_created_at, b.link_used_day, u.id, u.kind,
              (SELECT COUNT(*) FROM boards o WHERE o.user_id = b.user_id
                 AND (o.created_at, o.rowid) < (b.created_at, b.rowid))
            FROM boards b JOIN users u ON u.id = b.user_id
            WHERE b.link_hash = ?1 AND u.suspended_at IS NULL";
        self.one(sql, &[&hash], displayed)
    }

    /// Once a day for each link. The account is in use too: it is not deleted for
    /// inactivity while its screen is on.
    pub fn touch_board_link(&self, id: &str, owner: &str, today: Day) -> Result<()> {
        let mut db = self.write();
        let tx = db.transaction()?;
        tx.execute("UPDATE boards SET link_used_day = ?2 WHERE id = ?1", params![id, today])?;
        tx.execute(
            "UPDATE users SET last_active_day = MAX(last_active_day, ?2) WHERE id = ?1",
            params![owner, today],
        )?;
        Ok(tx.commit()?)
    }

    pub fn purge_board_links(&self, now: i64, today: Day) -> Result<()> {
        self.write().execute(
            "UPDATE boards SET link_hash = NULL, link_created_at = NULL, link_used_day = NULL
             WHERE link_hash IS NOT NULL AND ifnull(link_used_day < ?1, link_created_at < ?2)",
            params![today - UNUSED_DAYS, now - i64::from(UNUSED_DAYS) * 86_400],
        )?;
        Ok(())
    }
}
