//! Accounts, sessions and remembered devices.

use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params};

use super::model::{
    Act, Acted, Activity, Changes, Kind, MAX_KNOWN_DEVICES, OPERATOR, REFUSED_PASSWORD, Rotation,
    User,
};
use crate::core::database::{Database, Result, StoreError, unique};
use crate::core::time::{Day, local_day};
use crate::modules::mail::model::{Kind as Mail, Language, Letter};
use crate::modules::mail::service::{forget_links, put};

const KNOWN_DEVICE_DAYS: Day = 180;

fn user_row(row: &Row) -> rusqlite::Result<User> {
    Ok(User {
        id: row.get(0)?,
        email: row.get(1)?,
        password: row.get(2)?,
        display_name: row.get(3)?,
        moderator: row.get(4)?,
        created_at: row.get(5)?,
        terms_version: row.get(6)?,
        terms_accepted_at: row.get(7)?,
        gamification: row.get(8)?,
        trust: row.get(9)?,
        kind: Kind::parse(&row.get::<_, String>(10)?),
        suspended_at: row.get(11)?,
        language: Language::parse(&row.get::<_, String>(12)?),
        verified_at: row.get(13)?,
        session: None,
    })
}

const USER: &str = "SELECT id, email, password, display_name, moderator, created_at, terms_version,
    terms_accepted_at, gamification, trust, kind, suspended_at, language,
    email_verified_at FROM users";

/// Would the service have no working admin without this account?
fn is_last_admin(tx: &Transaction, id: &str) -> rusqlite::Result<bool> {
    tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM users WHERE id = ?1 AND kind = 'admin'
             AND suspended_at IS NULL)
           AND NOT EXISTS (SELECT 1 FROM users WHERE id <> ?1 AND kind = 'admin'
             AND suspended_at IS NULL)",
        [id],
        |row| row.get(0),
    )
}

/// Asked again where the act is written: he may have been suspended since the request
/// came in.
pub fn may_act(db: &Connection, admin: &str) -> rusqlite::Result<bool> {
    if admin == OPERATOR {
        return Ok(true);
    }
    db.query_row(
        "SELECT EXISTS (SELECT 1 FROM users WHERE id = ?1 AND kind = 'admin'
           AND suspended_at IS NULL)",
        [admin],
        |row| row.get(0),
    )
}

/// With a new password: whoever knew the old one may have signed in, made tokens, and
/// have a device that is let in more easily. The televisions stay: they show a board and
/// open nothing of the account.
pub fn close_everything(db: &Connection, id: &str) -> rusqlite::Result<usize> {
    db.execute("DELETE FROM refresh_tokens WHERE user_id = ?1", [id])?;
    db.execute("DELETE FROM api_tokens WHERE user_id = ?1", [id])?;
    db.execute("DELETE FROM known_devices WHERE user_id = ?1", [id])
}

/// With the name of the admin at this moment.
pub fn write_log(
    db: &Connection,
    act: &Act,
    account: &str,
    action: &str,
) -> rusqlite::Result<usize> {
    db.execute(
        "INSERT INTO admin_log (at, admin, account, action, reason, admin_name)
         VALUES (?1, ?2, ?3, ?4, ?5,
           ifnull((SELECT display_name FROM users WHERE id = ?2), ''))",
        params![act.at, act.admin, account, action, act.reason],
    )
}

/// The ids of the photos whose files must go, or why nothing was deleted.
pub type Erased = std::result::Result<Vec<String>, Acted>;

/// Why this admin does nothing to this account.
fn refusal(tx: &Transaction, act: &Act, user: &User) -> rusqlite::Result<Option<Acted>> {
    if !may_act(tx, &act.admin)? {
        return Ok(Some(Acted::NotAdmin));
    }
    let is_other = act.admin != OPERATOR && act.admin != user.id && user.kind == Kind::Admin;
    Ok(is_other.then_some(Acted::OtherAdmin))
}

impl Database {
    /// `asks_proof`: asks at once whether the address is theirs.
    pub fn create_user(&self, user: &User, today: Day, asks_proof: bool) -> Result<()> {
        let mut db = self.write();
        let tx = db.transaction()?;
        unique(tx.execute(
            "INSERT INTO users (id, email, password, display_name, moderator, created_at,
             terms_version, terms_accepted_at, gamification, trust, last_active_day, kind,
             language)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                user.id,
                user.email,
                user.password,
                user.display_name,
                user.moderator,
                user.created_at,
                user.terms_version,
                user.terms_accepted_at,
                user.gamification,
                user.trust,
                today,
                user.kind.as_str(),
                user.language.as_str()
            ],
        ))?;
        if asks_proof {
            put(&tx, &user.id, user.created_at, &Letter::plain(Mail::Address))?;
        }
        Ok(tx.commit()?)
    }

    pub fn user_by_email(&self, email: &str) -> Result<Option<User>> {
        self.one(&format!("{USER} WHERE email = ?1"), &[&email], user_row)
    }

    pub fn user(&self, id: &str) -> Result<Option<User>> {
        self.one(&format!("{USER} WHERE id = ?1"), &[&id], user_row)
    }

    /// The user, if this session of theirs is still open and nobody suspended them.
    pub fn session_user(&self, id: &str, session: &str, now: i64) -> Result<Option<User>> {
        let sql = format!(
            "{USER} WHERE id = ?1 AND suspended_at IS NULL AND EXISTS (SELECT 1 FROM refresh_tokens t
             WHERE t.family = ?2 AND t.user_id = ?1 AND t.expires_at > ?3)"
        );
        let found = self.one(&sql, &[&id, &session, &now], user_row)?;
        Ok(found.map(|user| User { session: Some(session.to_owned()), ..user }))
    }

    /// Changes everything or nothing. A new password also ends every session,
    /// with their phones, and every API token, and forgets the devices. `Conflict` when another account has the new address.
    /// Returns the account as it is then, `None` when it is gone. The address that the
    /// account had hears of it; a new one has to be proved.
    pub fn update_user(&self, id: &str, changes: &Changes, now: i64) -> Result<Option<User>> {
        let mut db = self.write();
        let tx = db.transaction()?;
        if changes.password.is_some() {
            put(&tx, id, now, &Letter::plain(Mail::PasswordChanged))?;
        }
        if changes.email.is_some() {
            put(&tx, id, now, &Letter::plain(Mail::AddressChanged))?;
        }
        if changes.password.is_some() || changes.email.is_some() {
            forget_links(&tx, id)?;
        }
        unique(tx.execute(
            "UPDATE users SET email = ifnull(?2, email), display_name = ifnull(?3, display_name),
             gamification = ifnull(?4, gamification), language = ifnull(?5, language),
             email_verified_at = CASE WHEN ?2 IS NULL THEN email_verified_at END WHERE id = ?1",
            params![
                id,
                changes.email,
                changes.display_name,
                changes.gamification,
                changes.language.map(Language::as_str)
            ],
        ))?;
        if let Some(language) = changes.language {
            // The alerts of its commutes speak the same one.
            let sql = "UPDATE commute_rules SET language = ?2 WHERE user_id = ?1";
            tx.execute(sql, params![id, language.as_str()])?;
        }
        if let Some(password) = &changes.password {
            tx.execute("UPDATE users SET password = ?2 WHERE id = ?1", params![id, password])?;
            close_everything(&tx, id)?;
        }
        if changes.email.is_some() {
            put(&tx, id, now, &Letter::plain(Mail::Address))?;
        }
        let user = tx.query_row(&format!("{USER} WHERE id = ?1"), [id], user_row).optional()?;
        tx.commit()?;
        Ok(user)
    }

    pub fn is_known_device(&self, user_id: &str, hash: &[u8]) -> Result<bool> {
        let sql = "SELECT 1 FROM known_devices WHERE user_id = ?1 AND hash = ?2";
        Ok(self.one(sql, &[&user_id, &hash], |_| Ok(()))?.is_some())
    }

    pub fn remember_device(&self, user_id: &str, hash: &[u8], today: Day) -> Result<()> {
        let mut db = self.write();
        let tx = db.transaction()?;
        tx.execute(
            "INSERT INTO known_devices (user_id, hash, last_day) VALUES (?1, ?2, ?3)
             ON CONFLICT DO UPDATE SET last_day = ?3",
            params![user_id, hash, today],
        )?;
        tx.execute(
            "DELETE FROM known_devices WHERE user_id = ?1 AND hash <> ?2 AND hash NOT IN
             (SELECT hash FROM known_devices WHERE user_id = ?1 AND hash <> ?2
              ORDER BY last_day DESC LIMIT ?3)",
            params![user_id, hash, MAX_KNOWN_DEVICES - 1],
        )?;
        Ok(tx.commit()?)
    }

    pub fn set_moderator(&self, id: &str, moderator: bool) -> Result<bool> {
        let changed = self
            .write()
            .execute("UPDATE users SET moderator = ?2 WHERE id = ?1", params![id, moderator])?;
        Ok(changed == 1)
    }

    /// Between the two kinds that everyone may choose. `false` when the account has
    /// another one, whatever the request says, or boards that nobody would see.
    pub fn choose_kind(&self, id: &str, kind: Kind) -> Result<bool> {
        let changed = self.write().execute(
            "UPDATE users SET kind = ?2 WHERE id = ?1 AND kind IN ('user', 'merchant')
             AND ?2 IN ('user', 'merchant')
             AND (?2 = 'merchant' OR NOT EXISTS (SELECT 1 FROM boards WHERE user_id = ?1))",
            [id, kind.as_str()],
        )?;
        Ok(changed == 1)
    }

    /// By an admin or a command.
    pub fn set_kind(&self, id: &str, kind: Kind, act: &Act) -> Result<Acted> {
        self.act(id, act, &format!("kind:{}", kind.as_str()), |tx, user| {
            if user.kind == kind {
                return Ok(Acted::Same);
            }
            if is_last_admin(tx, id)? {
                return Ok(Acted::LastAdmin);
            }
            tx.execute("UPDATE users SET kind = ?2 WHERE id = ?1", [id, kind.as_str()])?;
            Ok(Acted::Done)
        })
    }

    /// Ends the sessions, with their phones, and the API tokens. The display links
    /// ask for the state of their owner each time: they stop too.
    pub fn suspend(&self, id: &str, act: &Act) -> Result<Acted> {
        self.act(id, act, "suspended", |tx, user| {
            if user.suspended_at.is_some() {
                return Ok(Acted::Same);
            }
            if is_last_admin(tx, id)? {
                return Ok(Acted::LastAdmin);
            }
            tx.execute("UPDATE users SET suspended_at = ?2 WHERE id = ?1", params![id, act.at])?;
            tx.execute("DELETE FROM refresh_tokens WHERE user_id = ?1", [id])?;
            tx.execute("DELETE FROM api_tokens WHERE user_id = ?1", [id])?;
            forget_links(tx, id)?;
            put(tx, id, act.at, &Letter::because(Mail::Suspended, &act.reason))?;
            Ok(Acted::Done)
        })
    }

    pub fn reactivate(&self, id: &str, act: &Act) -> Result<Acted> {
        self.act(id, act, "reactivated", |tx, user| {
            if user.suspended_at.is_none() {
                return Ok(Acted::Same);
            }
            tx.execute("UPDATE users SET suspended_at = NULL WHERE id = ?1", [id])?;
            put(tx, id, act.at, &Letter::plain(Mail::Reactivated))?;
            Ok(Acted::Done)
        })
    }

    /// Does it and writes it down, or neither.
    fn act(
        &self,
        id: &str,
        act: &Act,
        action: &str,
        work: impl FnOnce(&Transaction, &User) -> Result<Acted>,
    ) -> Result<Acted> {
        let mut db = self.write();
        let tx = db.transaction()?;
        let user = tx.query_row(&format!("{USER} WHERE id = ?1"), [id], user_row).optional()?;
        let Some(user) = user else { return Ok(Acted::Unknown) };
        if let Some(refusal) = refusal(&tx, act, &user)? {
            return Ok(refusal);
        }
        let outcome = work(&tx, &user)?;
        if outcome == Acted::Done {
            write_log(&tx, act, id, action)?;
            tx.commit()?;
        }
        Ok(outcome)
    }

    /// Returns the ids of the photos whose files must be deleted. `Conflict` for the
    /// last admin.
    pub fn delete_user(&self, id: &str) -> Result<Vec<String>> {
        self.erase_user(id, None)?.map_err(|_| StoreError::Conflict)
    }

    /// The same by an admin: written in the log.
    pub fn delete_user_as(&self, id: &str, act: &Act) -> Result<Erased> {
        self.erase_user(id, Some(act))
    }

    /// One line for each: `Rule::PasswordTotal` bounds how many there are.
    pub fn log_refused_password(&self, admin: &str, at: i64) -> Result<()> {
        let act = Act { at, admin: admin.to_owned(), reason: String::new() };
        write_log(&self.write(), &act, admin, REFUSED_PASSWORD)?;
        Ok(())
    }

    /// Ends one session of the account.
    pub fn end_session(&self, user_id: &str, session: &str) -> Result<()> {
        let sql = "DELETE FROM refresh_tokens WHERE user_id = ?1 AND family = ?2";
        self.write().execute(sql, [user_id, session])?;
        Ok(())
    }

    fn erase_user(&self, id: &str, act: Option<&Act>) -> Result<Erased> {
        let mut db = self.write();
        let tx = db.transaction()?;
        if let Some(act) = act {
            let user = tx.query_row(&format!("{USER} WHERE id = ?1"), [id], user_row).optional()?;
            let Some(user) = user else { return Ok(Err(Acted::Unknown)) };
            if let Some(refusal) = refusal(&tx, act, &user)? {
                return Ok(Err(refusal));
            }
        }
        if is_last_admin(&tx, id)? {
            return Ok(Err(Acted::LastAdmin));
        }
        // First the log: an admin who deletes his own account still has a name here.
        if let Some(act) = act {
            write_log(&tx, act, id, "deleted")?;
        }
        forget_links(&tx, id)?;
        // Whoever deletes their own account knows it.
        if let Some(act) = act.filter(|act| act.admin != id) {
            put(&tx, id, act.at, &Letter::because(Mail::Deleted, &act.reason))?;
        }
        let photos = tx
            .prepare("SELECT id FROM photos WHERE user_id = ?1")?
            .query_map([id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        // Everything else follows through ON DELETE CASCADE.
        tx.execute("DELETE FROM users WHERE id = ?1", [id])?;
        tx.commit()?;
        Ok(Ok(photos))
    }

    pub fn inactive_users(&self, before: Day) -> Result<Vec<String>> {
        self.list("SELECT id FROM users WHERE last_active_day < ?1", &[&before], |r| r.get(0))
    }

    /// Opens a session; the user is then active on that day. `false`, and no session,
    /// when the account was suspended or deleted since it was read.
    pub fn add_refresh_token(
        &self,
        hash: &[u8],
        user_id: &str,
        family: &str,
        expires_at: i64,
        now: i64,
    ) -> Result<bool> {
        let mut db = self.write();
        let tx = db.transaction()?;
        let added = tx.execute(
            "INSERT INTO refresh_tokens (hash, user_id, family, expires_at)
             SELECT ?1, id, ?3, ?4 FROM users WHERE id = ?2 AND suspended_at IS NULL",
            params![hash, user_id, family, expires_at],
        )?;
        if added == 0 {
            return Ok(false);
        }
        tx.execute(
            "UPDATE users SET last_active_day = ?2 WHERE id = ?1",
            params![user_id, local_day(now)],
        )?;
        tx.commit()?;
        Ok(true)
    }

    pub fn rotate_refresh_token(
        &self,
        old: &[u8],
        new: &[u8],
        expires_at: i64,
        now: i64,
    ) -> Result<Rotation> {
        let mut db = self.write();
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let found: Option<(String, String, i64, bool)> = tx
            .query_row(
                "SELECT user_id, family, expires_at, used FROM refresh_tokens WHERE hash = ?1",
                [old],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        let result = match found {
            None => Rotation::Unknown,
            Some((_, family, _, true)) => {
                tx.execute("DELETE FROM refresh_tokens WHERE family = ?1", [family])?;
                Rotation::Reused
            }
            Some((_, _, expiry, _)) if expiry <= now => Rotation::Unknown,
            Some((user_id, family, _, _)) => {
                tx.execute("UPDATE refresh_tokens SET used = 1 WHERE hash = ?1", [old])?;
                tx.execute(
                    "INSERT INTO refresh_tokens (hash, user_id, family, expires_at) VALUES (?1, ?2, ?3, ?4)",
                    params![new, user_id, family, expires_at],
                )?;
                tx.execute(
                    "UPDATE users SET last_active_day = ?2 WHERE id = ?1",
                    params![user_id, local_day(now)],
                )?;
                Rotation::Done { user_id, session: family }
            }
        };
        tx.commit()?;
        Ok(result)
    }

    pub fn revoke_session(&self, hash: &[u8]) -> Result<()> {
        self.write().execute(
            "DELETE FROM refresh_tokens WHERE family IN
             (SELECT family FROM refresh_tokens WHERE hash = ?1)",
            [hash],
        )?;
        Ok(())
    }

    /// What the service keeps about a user besides what the user entered.
    pub fn activity(&self, user_id: &str) -> Result<Activity> {
        Ok(Activity {
            last_active: self
                .one("SELECT last_active_day FROM users WHERE id = ?1", &[&user_id], |r| r.get(0))?
                .unwrap_or_default(),
            sessions: self.list(
                "SELECT expires_at FROM refresh_tokens WHERE user_id = ?1 AND used = 0",
                &[&user_id],
                |r| r.get(0),
            )?,
            known_devices: self.list(
                "SELECT last_day FROM known_devices WHERE user_id = ?1 ORDER BY last_day",
                &[&user_id],
                |r| r.get(0),
            )?,
        })
    }

    pub fn purge_accounts(&self, now: i64, today: Day) -> Result<()> {
        let db = self.write();
        db.execute("DELETE FROM refresh_tokens WHERE expires_at <= ?1", [now])?;
        let oldest = today - KNOWN_DEVICE_DAYS;
        db.execute("DELETE FROM known_devices WHERE last_day < ?1", [oldest])?;
        Ok(())
    }
}
