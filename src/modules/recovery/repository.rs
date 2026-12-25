//! The links of `mail_links`, and what they change in `users`.

use rusqlite::{Connection, OptionalExtension, params};

use crate::core::database::{Database, Result};
use crate::modules::mail::model::{ADDRESS, Kind, Letter, PASSWORD};
use crate::modules::mail::service::{TAKEN_BACK, forget_links, put};

/// Whose link is it, if it still works?
fn owner(db: &Connection, hash: &[u8], purpose: &str, now: i64) -> Result<Option<String>> {
    let sql = "SELECT u.id FROM mail_links l JOIN users u ON u.id = l.user_id
               WHERE l.hash = ?1 AND l.purpose = ?2 AND l.expires_at > ?3
                 AND u.suspended_at IS NULL";
    Ok(db.query_row(sql, params![hash, purpose, now], |row| row.get(0)).optional()?)
}

impl Database {
    pub fn password_link(&self, hash: &[u8], now: i64) -> Result<Option<String>> {
        owner(&self.write(), hash, PASSWORD, now)
    }

    /// Changes the password, once: of two requests with the same link, the second finds
    /// nothing. Every session ends, with their phones, and every API token: whoever knew
    /// the old password may have made some. The link proves the address.
    pub fn reset_password(&self, link: &[u8], password: &str, now: i64) -> Result<Option<String>> {
        let mut db = self.write();
        let tx = db.transaction()?;
        let Some(id) = owner(&tx, link, PASSWORD, now)? else { return Ok(None) };
        forget_links(&tx, &id)?;
        tx.execute(
            "UPDATE users SET password = ?2, email_verified_at = ifnull(email_verified_at, ?3)
             WHERE id = ?1",
            params![id, password, now],
        )?;
        tx.execute("DELETE FROM refresh_tokens WHERE user_id = ?1", [&id])?;
        tx.execute("DELETE FROM api_tokens WHERE user_id = ?1", [&id])?;
        put(&tx, &id, now, &Letter::plain(Kind::PasswordChanged))?;
        tx.commit()?;
        Ok(Some(id))
    }

    /// Takes the address from an account that never proved it. The account stays with
    /// whoever made it: nothing of it is shown.
    pub fn take_address_back(&self, link: &[u8], now: i64) -> Result<bool> {
        let mut db = self.write();
        let tx = db.transaction()?;
        let Some(id) = owner(&tx, link, PASSWORD, now)? else { return Ok(false) };
        forget_links(&tx, &id)?;
        let changed = tx.execute(
            "UPDATE users SET email = ?2 || id WHERE id = ?1 AND email_verified_at IS NULL",
            params![id, TAKEN_BACK],
        )?;
        if changed == 0 {
            return Ok(false);
        }
        // What waits for the former address goes with it.
        tx.execute("DELETE FROM mails WHERE user_id = ?1", [&id])?;
        tx.commit()?;
        Ok(true)
    }

    /// Only with a link sent to this account: that of somebody else proves nothing.
    pub fn verify_address(&self, user_id: &str, link: &[u8], now: i64) -> Result<bool> {
        let mut db = self.write();
        let tx = db.transaction()?;
        let owner = owner(&tx, link, ADDRESS, now)?;
        if owner.as_deref() != Some(user_id) {
            return Ok(false);
        }
        tx.execute(
            "DELETE FROM mail_links WHERE user_id = ?1 AND purpose = ?2",
            [user_id, ADDRESS],
        )?;
        tx.execute("UPDATE users SET email_verified_at = ?2 WHERE id = ?1", params![user_id, now])?;
        tx.commit()?;
        Ok(true)
    }
}
