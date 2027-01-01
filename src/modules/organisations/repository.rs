//! Table `administration_requests`.

use rusqlite::{OptionalExtension, Row, Transaction, params};

use super::model::{Asked, DAYS_KEPT, Decided, Draft, MOST_WAITING, Request, Sent, State};
use crate::core::database::{DAY_SECONDS, Database, Result};
use crate::core::random::random_id;
use crate::modules::accounts::model::Act;
use crate::modules::accounts::service::{may_act, write_log};
use crate::modules::mail::model::{Content, Kind as Mail, Letter};
use crate::modules::mail::service::put;

const REQUEST: &str = "SELECT r.user_id, r.organisation, r.position, r.email, r.reason,
    r.created_at, r.state, r.decided_at, r.answer, u.display_name, u.email, r.request_id
    FROM administration_requests r JOIN users u ON u.id = r.user_id";

fn asked(row: &Row) -> rusqlite::Result<Asked> {
    Ok(Asked {
        request: Request {
            id: row.get(11)?,
            user_id: row.get(0)?,
            draft: Draft {
                organisation: row.get(1)?,
                position: row.get(2)?,
                email: row.get(3)?,
                reason: row.get(4)?,
            },
            created_at: row.get(5)?,
            state: State::parse(&row.get::<_, String>(6)?),
            decided_at: row.get(7)?,
            answer: row.get(8)?,
        },
        display_name: row.get(9)?,
        account_email: row.get(10)?,
    })
}

/// The person reads it by e-mail too.
fn write_to(tx: &Transaction, user_id: &str, state: State, act: &Act) -> Result<()> {
    let kind = if state == State::Accepted { Mail::RequestAccepted } else { Mail::RequestRefused };
    let organisation = tx.query_row(
        "SELECT organisation FROM administration_requests WHERE user_id = ?1",
        [user_id],
        |row| row.get(0),
    )?;
    let Letter { kind, content } = Letter::because(kind, &act.reason);
    let content = Content { organisation: Some(organisation), ..content };
    put(tx, user_id, act.at, &Letter { kind, content })
}

fn answer(tx: &Transaction, user_id: &str, state: State, act: &Act) -> Result<()> {
    tx.execute(
        "UPDATE administration_requests SET state = ?2, decided_at = ?3, answer = ?4
         WHERE user_id = ?1",
        params![user_id, state.as_str(), act.at, act.reason],
    )?;
    if state == State::Accepted {
        // An admin who asked before being one stays an admin.
        tx.execute(
            "UPDATE users SET kind = 'administration'
             WHERE id = ?1 AND kind IN ('user', 'merchant')",
            [user_id],
        )?;
    }
    write_to(tx, user_id, state, act)?;
    // The answer stays with the request, and leaves with it.
    let act = Act { reason: String::new(), ..act.clone() };
    write_log(tx, &act, user_id, &format!("request:{}", state.as_str()))?;
    Ok(())
}

impl Database {
    pub fn administration_request(&self, user_id: &str) -> Result<Option<Request>> {
        let found = self.one(&format!("{REQUEST} WHERE r.user_id = ?1"), &[&user_id], asked)?;
        Ok(found.map(|asked| asked.request))
    }

    /// Takes the place of an earlier one that was answered.
    pub fn ask_for_administration(&self, id: &str, draft: &Draft, now: i64) -> Result<Sent> {
        let mut db = self.write();
        let tx = db.transaction()?;
        let waiting: u32 = tx.query_row(
            "SELECT COUNT(*) FROM administration_requests WHERE state = 'new'",
            [],
            |row| row.get(0),
        )?;
        if waiting >= MOST_WAITING {
            return Ok(Sent::Full);
        }
        // One statement decides: whoever asks twice at once has one request.
        let added = tx.execute(
            "INSERT INTO administration_requests
               (user_id, organisation, position, email, reason, created_at, state,
                request_id)
             SELECT id, ?2, ?3, ?4, ?5, ?6, 'new', ?7 FROM users
             WHERE id = ?1 AND kind IN ('user', 'merchant')
             ON CONFLICT (user_id) DO UPDATE SET organisation = excluded.organisation,
               position = excluded.position, email = excluded.email, reason = excluded.reason,
               created_at = excluded.created_at, state = 'new', decided_at = NULL, answer = '',
               request_id = excluded.request_id
             WHERE state <> 'new'",
            params![
                id,
                draft.organisation,
                draft.position,
                draft.email,
                draft.reason,
                now,
                random_id()
            ],
        )?;
        tx.commit()?;
        Ok(if added == 1 { Sent::Done } else { Sent::Refused })
    }

    /// Only while nobody has answered.
    pub fn withdraw_administration_request(&self, user_id: &str) -> Result<bool> {
        let sql = "DELETE FROM administration_requests WHERE user_id = ?1 AND state = 'new'";
        Ok(self.write().execute(sql, [user_id])? == 1)
    }

    /// Those that wait come first, the oldest before the others.
    pub fn administration_requests(
        &self,
        state: Option<State>,
        (offset, limit): (u32, u32),
    ) -> Result<Vec<Asked>> {
        self.list(
            &format!(
                "{REQUEST} WHERE ?1 IS NULL OR r.state = ?1
                 ORDER BY r.state <> 'new', ifnull(-r.decided_at, r.created_at), r.user_id
                 LIMIT ?3 OFFSET ?2"
            ),
            &[&state.map(State::as_str), &offset, &limit],
            asked,
        )
    }

    pub fn waiting_administration_requests(&self) -> Result<u32> {
        let sql = "SELECT COUNT(*) FROM administration_requests WHERE state = 'new'";
        Ok(self.one(sql, &[], |row| row.get(0))?.unwrap_or(0))
    }

    /// Answers the request that was read, gives the kind and writes the log, or nothing
    /// of it.
    pub fn decide_administration_request(
        &self,
        user_id: &str,
        request_id: &str,
        state: State,
        act: &Act,
    ) -> Result<Decided> {
        let mut db = self.write();
        let tx = db.transaction()?;
        if !may_act(&tx, &act.admin)? {
            return Ok(Decided::NotAdmin);
        }
        let waiting: Option<String> = tx
            .query_row(
                "SELECT request_id FROM administration_requests WHERE user_id = ?1 AND state = 'new'",
                [user_id],
                |row| row.get(0),
            )
            .optional()?;
        match waiting {
            None => return Ok(Decided::Unknown),
            Some(waiting) if waiting != request_id => return Ok(Decided::Changed),
            Some(_) => answer(&tx, user_id, state, act)?,
        }
        tx.commit()?;
        Ok(Decided::Done)
    }

    /// The same answer to several. Those that changed since stay. `None` when whoever
    /// answers is not an admin any more.
    pub fn refuse_administration_requests(
        &self,
        request_ids: &[String],
        act: &Act,
    ) -> Result<Option<u32>> {
        let mut db = self.write();
        let tx = db.transaction()?;
        if !may_act(&tx, &act.admin)? {
            return Ok(None);
        }
        let mut refused = 0;
        for request_id in request_ids {
            let user: Option<String> = tx
                .query_row(
                    "SELECT user_id FROM administration_requests
                     WHERE request_id = ?1 AND state = 'new'",
                    [request_id],
                    |row| row.get(0),
                )
                .optional()?;
            if let Some(user) = user {
                answer(&tx, &user, State::Refused, act)?;
                refused += 1;
            }
        }
        tx.commit()?;
        Ok(Some(refused))
    }

    /// What an administration wrote stays as long as it is one.
    pub fn purge_administration_requests(&self, now: i64) -> Result<()> {
        self.write().execute(
            "DELETE FROM administration_requests WHERE ifnull(decided_at, created_at) < ?1
             AND NOT (state = 'accepted' AND EXISTS (SELECT 1 FROM users u
               WHERE u.id = administration_requests.user_id AND u.kind = 'administration'))",
            [now - DAYS_KEPT * DAY_SECONDS],
        )?;
        Ok(())
    }
}
