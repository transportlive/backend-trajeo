//! Tables `mails`, `mail_sendings`, `mail_links` and `mail_state`.

use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};
use sha2::{Digest, Sha256};

use super::model::{
    Content, Kind, LEASE, Language, Letter, MOST_ASKED, MOST_ATTEMPTS, MOST_LINKS, Part, Pending,
    Ready, SHARES, ShareUse, Waiting,
};
use crate::core::database::{DAY_SECONDS, Database, Result};
use crate::core::random::{random_id, random_token};
use crate::core::time::Day;

/// Whose address starts so has none: its owner took it back. Not an address, so nobody
/// can sign up with it.
pub const TAKEN_BACK: &str = "taken-back:";

const HOUR_SECONDS: i64 = 3_600;

/// Writes to the owner of an account, in the transaction of what happened. Nothing when
/// e-mails are off, or when the account has no address any more.
///
/// An address that nobody proved may be that of a stranger: they learn neither the reason
/// nor the organisation, and nothing at all when the account leaves for another address.
pub fn put(db: &Connection, user_id: &str, now: i64, letter: &Letter) -> Result<()> {
    let bare = serde_json::to_string(&Content::default())?;
    // The account goes away with the transaction, and its message must not.
    let is_kept = letter.kind != Kind::Deleted;
    if letter.kind == Kind::Address {
        // Asked twice: one message.
        db.execute("DELETE FROM mails WHERE user_id = ?1 AND kind = 'address'", [user_id])?;
    }
    db.prepare_cached(
        "INSERT INTO mails (message_id, kind, user_id, address, language, content, next_at,
                            expires_at, part)
         SELECT ?2, ?3, CASE WHEN ?4 THEN id END, email, language,
                CASE WHEN email_verified_at IS NULL THEN ?5 ELSE ?6 END, ?7, ?8,
                CASE WHEN email_verified_at IS NULL THEN ?10 ELSE ?11 END
         FROM users WHERE id = ?1 AND substr(email, 1, 11) <> ?9
           AND (?3 <> 'addressChanged' OR email_verified_at IS NOT NULL)
           AND EXISTS (SELECT 1 FROM mail_state WHERE is_on)",
    )?
    .execute(params![
        user_id,
        random_id(),
        letter.kind.as_str(),
        is_kept,
        bare,
        serde_json::to_string(&letter.content)?,
        now,
        now + letter.kind.worth(),
        TAKEN_BACK,
        letter.kind.part(false).as_str(),
        letter.kind.part(true).as_str(),
    ])?;
    Ok(())
}

/// The links sent before, or about to be, say nothing any more: the address or the
/// password changed.
pub fn forget_links(db: &Connection, user_id: &str) -> rusqlite::Result<usize> {
    db.execute(
        "DELETE FROM mails WHERE kind IN ('password', 'address')
         AND address = (SELECT email FROM users WHERE id = ?1)",
        [user_id],
    )?;
    db.execute("DELETE FROM mail_links WHERE user_id = ?1", [user_id])
}

fn waiting(row: &Row) -> rusqlite::Result<(Option<Kind>, String, Waiting)> {
    let kind = Kind::parse(&row.get::<_, String>(2)?);
    let mail = Waiting {
        id: row.get(0)?,
        message_id: row.get(1)?,
        kind: kind.unwrap_or(Kind::Password),
        user_id: row.get(3)?,
        address: row.get(4)?,
        language: Language::parse(&row.get::<_, String>(5)?),
        content: Content::default(),
        attempts: row.get::<_, u32>(7)? + 1,
        part: Part::parse(&row.get::<_, String>(8)?),
    };
    Ok((kind, row.get(6)?, mail))
}

/// May this mailbox receive one more of this part, and may this account cause it?
fn is_allowed(
    tx: &Transaction,
    mailbox: &[u8],
    account: Option<&[u8]>,
    part: Part,
    now: i64,
) -> rusqlite::Result<bool> {
    let most = part.allowance();
    let mut count = tx.prepare_cached(
        "SELECT COUNT(*) FROM mail_sendings WHERE mailbox = ?1 AND part = ?2 AND at > ?3",
    )?;
    let mut since = |at: i64| -> rusqlite::Result<u32> {
        count.query_row(params![mailbox, part.as_str(), at], |row| row.get(0))
    };
    let has_room = (most.gap == 0 || since(now - most.gap)? == 0)
        && since(now - HOUR_SECONDS)? < most.hour
        && since(now - DAY_SECONDS)? < most.day;
    let caused: u32 = tx
        .prepare_cached(
            "SELECT COUNT(*) FROM mail_sendings WHERE account = ?1 AND part = ?2 AND at > ?3",
        )?
        .query_row(params![account, part.as_str(), now - DAY_SECONDS], |row| row.get(0))?;
    Ok(has_room && caused < most.account)
}

/// How each share of the limit stands.
fn shares(db: &Connection, daily_limit: u32, now: i64) -> rusqlite::Result<Vec<ShareUse>> {
    let sent: Vec<(String, u32)> = db
        .prepare_cached("SELECT part, COUNT(*) FROM mail_sendings WHERE at > ?1 GROUP BY part")?
        .query_map([now - DAY_SECONDS], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let of = |part: Part| {
        sent.iter().find(|(name, _)| name == part.as_str()).map_or(0, |(_, count)| *count)
    };
    Ok(SHARES.iter().map(|share| share.used(daily_limit, of)).collect())
}

/// The account that a message is about, as it is now.
struct Owner {
    id: String,
    language: Language,
    is_suspended: bool,
    is_proved: bool,
}

fn owner(tx: &Transaction, mail: &Waiting) -> rusqlite::Result<Option<Owner>> {
    let read = |row: &Row| {
        Ok(Owner {
            id: row.get(0)?,
            language: Language::parse(&row.get::<_, String>(1)?),
            is_suspended: row.get(2)?,
            is_proved: row.get(3)?,
        })
    };
    // The link of an address is for the one that the account has at this moment.
    tx.query_row(
        "SELECT id, language, suspended_at IS NOT NULL, email_verified_at IS NOT NULL FROM users WHERE email = ?1
           AND (?2 IS NULL OR (id = ?2 AND email_verified_at IS NULL AND suspended_at IS NULL))",
        params![mail.address, mail.user_id],
        read,
    )
    .optional()
}

/// The secret is random: a plain hash is enough to keep it.
pub fn link_hash(secret: &str) -> [u8; 32] {
    Sha256::digest(secret.as_bytes()).into()
}

/// Makes the secret of a link, and keeps its hash.
fn add_link(
    tx: &Transaction,
    user_id: &str,
    (purpose, seconds): (&str, i64),
    now: i64,
) -> rusqlite::Result<String> {
    let secret = random_token();
    tx.execute(
        "INSERT INTO mail_links (hash, user_id, purpose, expires_at) VALUES (?1, ?2, ?3, ?4)",
        params![link_hash(&secret).as_slice(), user_id, purpose, now + seconds],
    )?;
    tx.execute(
        "DELETE FROM mail_links WHERE user_id = ?1 AND purpose = ?2 AND rowid NOT IN
           (SELECT rowid FROM mail_links WHERE user_id = ?1 AND purpose = ?2
            ORDER BY rowid DESC LIMIT ?3)",
        params![user_id, purpose, MOST_LINKS],
    )?;
    Ok(secret)
}

impl Database {
    /// At each start. What waited for a service that sends nothing any more goes away.
    pub fn open_mail(&self, is_on: bool) -> Result<()> {
        let mut db = self.write();
        let tx = db.transaction()?;
        tx.execute("UPDATE mail_state SET is_on = ?1", [is_on])?;
        if !is_on {
            tx.execute("DELETE FROM mails", [])?;
        }
        Ok(tx.commit()?)
    }

    pub fn put_mail(&self, user_id: &str, now: i64, letter: &Letter) -> Result<()> {
        put(&self.write(), user_id, now, letter)
    }

    /// The same work whether an account has this address or not: that is looked up when
    /// the message leaves. `false` when too many questions wait.
    pub fn ask_password(&self, address: &str, device: Option<String>, now: i64) -> Result<bool> {
        let content = Content { device, ..Content::default() };
        let added = self.write().execute(
            "INSERT INTO mails (message_id, kind, address, language, content, next_at, expires_at,
                                part)
             SELECT ?1, ?2, ?3, 'fr', ?4, ?5, ?6, ?8
             WHERE (SELECT COUNT(*) FROM mails WHERE kind = ?2) < ?7",
            params![
                random_id(),
                Kind::Password.as_str(),
                address,
                serde_json::to_string(&content)?,
                now,
                now + Kind::Password.worth(),
                MOST_ASKED,
                Part::Password.as_str(),
            ],
        )?;
        Ok(added == 1)
    }

    /// Tells the admins, once a day at most, how many requests wait. Only at an address
    /// that they proved.
    pub fn remind_admins(&self, count: u32, today: Day, now: i64) -> Result<()> {
        let mut db = self.write();
        let tx = db.transaction()?;
        let is_new = tx.execute(
            "UPDATE mail_state SET reminded_day = ?1 WHERE is_on AND reminded_day < ?1",
            [today],
        )?;
        if is_new == 0 {
            return Ok(());
        }
        let admins: Vec<String> = tx
            .prepare(
                "SELECT id FROM users WHERE kind = 'admin' AND suspended_at IS NULL
                 AND email_verified_at IS NOT NULL",
            )?
            .query_map([], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let content = Content { count: Some(count), ..Content::default() };
        for admin in admins {
            put(&tx, &admin, now, &Letter { kind: Kind::Waiting, content: content.clone() })?;
        }
        Ok(tx.commit()?)
    }

    /// Takes the next message: nobody else does before `LEASE`. With `true` when something
    /// waits for room in its share of the day.
    pub fn take_mail(&self, daily_limit: u32, now: i64) -> Result<(Option<Waiting>, bool)> {
        let mut db = self.write();
        let tx = db.transaction()?;
        tx.execute(
            "DELETE FROM mails WHERE expires_at <= ?1 OR (attempts >= ?2 AND next_at <= ?1)",
            params![now, MOST_ATTEMPTS],
        )?;
        let shares = shares(&tx, daily_limit, now)?;
        let is_open = |part: &Part| shares.iter().any(|share| share.is_open(*part));
        let mut open: Vec<&str> =
            Part::ALL.iter().filter(|p| is_open(p)).map(|p| p.as_str()).collect();
        if is_open(&Part::PasswordKnown) {
            // Which one it is appears when it is prepared.
            open.push(Part::Password.as_str());
        }
        let found = tx
            .query_row(
                "SELECT id, message_id, kind, user_id, address, language, content, attempts, part
                 FROM mails WHERE next_at <= ?1 AND part IN (SELECT value FROM json_each(?2))
                 ORDER BY kind <> 'password', next_at, id LIMIT 1",
                params![now, serde_json::to_string(&open)?],
                waiting,
            )
            .optional()?;
        let Some((kind, content, mut mail)) = found else {
            let is_held = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM mails WHERE next_at <= ?1)",
                [now],
                |row| row.get(0),
            )?;
            tx.commit()?;
            return Ok((None, is_held));
        };
        if kind.is_none() {
            // Written by a later version.
            tx.execute("DELETE FROM mails WHERE id = ?1", [mail.id])?;
            tx.commit()?;
            return Ok((None, false));
        }
        tx.execute(
            "UPDATE mails SET attempts = attempts + 1, next_at = ?2 WHERE id = ?1",
            [mail.id, now + LEASE],
        )?;
        tx.commit()?;
        mail.content = serde_json::from_str(&content).unwrap_or_default();
        Ok((Some(mail), false))
    }

    /// What this message says now, with its link, counted as sent. `None`, and no row left,
    /// when there is nobody to write to, when the mailbox received enough, when the account
    /// caused enough, or when no room is left for such a question about a password.
    ///
    /// `pseudonym`: what a device is called for an account, see `known_devices`, and an
    /// account in the counts.
    pub fn prepare_mail(
        &self,
        mail: &Waiting,
        mailbox: &[u8],
        pseudonym: impl Fn(&[&str]) -> [u8; 16],
        daily_limit: u32,
        now: i64,
    ) -> Result<Option<Ready>> {
        let mut db = self.write();
        let tx = db.transaction()?;
        let mut kind = mail.kind;
        let mut language = mail.language;
        let mut account = mail.user_id.clone();
        let mut part = mail.part;
        if kind.link().is_some() {
            let Some(owner) = owner(&tx, mail)? else { return forget(tx, mail.id) };
            language = owner.language;
            if kind == Kind::Password {
                if owner.is_suspended {
                    kind = Kind::PasswordSuspended;
                }
                let known =
                    mail.content.device.as_ref().map(|name| pseudonym(&["known", &owner.id, name]));
                let is_known: bool = tx.query_row(
                    "SELECT EXISTS (SELECT 1 FROM known_devices WHERE user_id = ?1 AND hash = ?2)",
                    params![owner.id, known],
                    |row| row.get(0),
                )?;
                part = if is_known { Part::PasswordKnown } else { kind.part(owner.is_proved) };
                if !shares(&tx, daily_limit, now)?.iter().any(|share| share.is_open(part)) {
                    return forget(tx, mail.id);
                }
            }
            account = Some(owner.id);
        }
        let caused_by = account.as_ref().map(|id| pseudonym(&["mail", id]));
        let caused_by = caused_by.as_ref().map(<[u8; 16]>::as_slice);
        if !is_allowed(&tx, mailbox, caused_by, part, now)? {
            return forget(tx, mail.id);
        }
        let link = match (kind.link(), account) {
            (Some(link), Some(id)) => Some(add_link(&tx, &id, link, now)?),
            _ => None,
        };
        tx.execute(
            "INSERT INTO mail_sendings (at, mailbox, account, part) VALUES (?1, ?2, ?3, ?4)",
            params![now, mailbox, caused_by, part.as_str()],
        )?;
        let sending = tx.last_insert_rowid();
        tx.commit()?;
        let content = mail.content.clone();
        Ok(Some(Ready { kind, address: mail.address.clone(), language, content, link, sending }))
    }

    /// It left, or never will.
    pub fn end_mail(&self, id: i64) -> Result<()> {
        self.write().execute("DELETE FROM mails WHERE id = ?1", [id])?;
        Ok(())
    }

    /// Tried again at that time. `is_attempt`: does this one count?
    pub fn postpone_mail(&self, id: i64, next_at: i64, is_attempt: bool) -> Result<()> {
        self.write().execute(
            "UPDATE mails SET next_at = ?2, attempts = attempts - ?3 WHERE id = ?1",
            params![id, next_at, !is_attempt],
        )?;
        Ok(())
    }

    /// It surely did not leave.
    pub fn uncount_sending(&self, sending: i64) -> Result<()> {
        self.write().execute("DELETE FROM mail_sendings WHERE id = ?1", [sending])?;
        Ok(())
    }

    /// May this account ask for one more link to its address?
    pub fn may_receive(&self, mailbox: &[u8], account: &[u8], now: i64) -> Result<bool> {
        let mut db = self.write();
        Ok(is_allowed(&db.transaction()?, mailbox, Some(account), Part::Address, now)?)
    }

    pub fn mail_shares(&self, daily_limit: u32, now: i64) -> Result<Vec<ShareUse>> {
        Ok(shares(&self.write(), daily_limit, now)?)
    }

    pub fn waiting_mails(&self, user_id: &str) -> Result<Vec<Pending>> {
        self.list(
            "SELECT kind, content, expires_at FROM mails WHERE user_id = ?1 ORDER BY id",
            &[&user_id],
            |row| {
                let content = serde_json::from_str(&row.get::<_, String>(1)?).unwrap_or_default();
                Ok(Pending { kind: row.get(0)?, content, kept_until: row.get(2)? })
            },
        )
    }

    pub fn purge_mail(&self, now: i64) -> Result<()> {
        let db = self.write();
        db.execute("DELETE FROM mails WHERE expires_at <= ?1", [now])?;
        db.execute("DELETE FROM mail_links WHERE expires_at <= ?1", [now])?;
        db.execute("DELETE FROM mail_sendings WHERE at <= ?1", [now - DAY_SECONDS])?;
        Ok(())
    }
}

fn forget(tx: Transaction, id: i64) -> Result<Option<Ready>> {
    tx.execute("DELETE FROM mails WHERE id = ?1", [id])?;
    tx.commit()?;
    Ok(None)
}
