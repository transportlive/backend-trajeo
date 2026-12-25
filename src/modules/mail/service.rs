//! The task that sends what waits, and what the other modules ask of it.

use std::time::Duration;

use anyhow::{Context, Result};
use lettre::Message;
use sha2::{Digest, Sha256};
use tracing::{info, warn};

use super::model::{
    Kind, Letter, MOST_ATTEMPTS, MOST_UNSURE, Outcome, Ready, Waiting, pause_after,
};
use super::render;
pub use super::repository::{TAKEN_BACK, forget_links, link_hash, put};
use super::texts::texts;
use super::transport::Courier;
use crate::app::App;
use crate::core::clock::real_now;
use crate::core::config::Config;
use crate::core::database::{Database, Result as StoreResult};
use crate::core::mail::{MailMode, MailSettings};

/// Without anything to send.
const REST: Duration = Duration::from_secs(5);
/// When the server does not answer: longer and longer, up to the last one.
const FIRST_PAUSE: Duration = Duration::from_secs(30);
const LONGEST_PAUSE: Duration = Duration::from_secs(900);

/// The e-mails of this server: its settings, and the way out.
pub struct Post {
    settings: MailSettings,
    /// `None` when nothing really leaves.
    courier: Option<Courier>,
    /// Of the hashes of the mailboxes.
    key: [u8; 32],
}

impl Post {
    /// Refuses settings that cannot work. Contacts nobody.
    pub fn open(config: &Config, store: &Database) -> Result<Self> {
        let settings = config.mail.clone();
        let courier = match &settings.mode {
            MailMode::Smtp(server) => Some(Courier::new(server, settings.from.email.domain())?),
            MailMode::Off | MailMode::Log => None,
        };
        store.open_mail(settings.is_on()).context("queue of the e-mails")?;
        let key = Sha256::digest(format!("mailbox:{}", config.jwt_secret.0)).into();
        Ok(Self { settings, courier, key })
    }

    pub fn is_on(&self) -> bool {
        self.settings.is_on()
    }

    /// Stands for an address in the counts: means nothing without the secret of this
    /// server.
    pub fn mailbox(&self, address: &str) -> [u8; 32] {
        let mut hash = Sha256::new();
        hash.update(self.key);
        hash.update(address.as_bytes());
        hash.finalize().into()
    }

    fn message(&self, mail: &Waiting, ready: &Ready) -> Option<Message> {
        let texts = texts(ready, &self.settings);
        render::message(&self.settings, &ready.address, &mail.message_id, ready.language, &texts)
    }

    async fn send(&self, message: &Message) -> Outcome {
        match &self.courier {
            Some(courier) => courier.send(message).await,
            None => Outcome::Sent,
        }
    }
}

/// An address as it is shown: nothing for an account that lost its own.
pub fn shown_address(address: &str) -> &str {
    if address.starts_with(TAKEN_BACK) { "" } else { address }
}

/// How the queue stands after a pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pass {
    /// Nothing more to send for now.
    Empty,
    /// The server does not answer.
    Down,
    /// The limit of the day is reached, and something waits.
    Full,
}

/// Sends what is due, one message after the other.
pub async fn send_due(app: &App) -> StoreResult<Pass> {
    let limit = app.post.settings.daily_limit;
    loop {
        let now = real_now();
        let (mail, is_full) = app.store(move |s| s.take_mail(limit, now)).await?;
        let Some(mail) = mail else {
            return Ok(if is_full { Pass::Full } else { Pass::Empty });
        };
        if send_one(app, mail).await? == Outcome::Down {
            return Ok(Pass::Down);
        }
    }
}

async fn send_one(app: &App, mail: Waiting) -> StoreResult<Outcome> {
    let (id, attempts, kind) = (mail.id, mail.attempts, mail.kind.as_str());
    let Some(ready) = prepare(app, &mail).await? else { return Ok(Outcome::Sent) };
    let outcome = match app.post.message(&mail, &ready) {
        Some(message) => app.post.send(&message).await,
        None => Outcome::Refused,
    };
    let language = ready.language.as_str();
    // Never the address, nor what is written.
    match outcome {
        Outcome::Sent => info!(mail = id, kind, language, "e-mail sent"),
        other => warn!(mail = id, kind, attempts, outcome = ?other, "e-mail not sent"),
    }
    let sending = ready.sending;
    let settle = move |s: &Database| {
        if matches!(outcome, Outcome::Refused | Outcome::Later | Outcome::Down) {
            s.uncount_sending(sending)?;
        }
        let most = if outcome == Outcome::Unsure { MOST_UNSURE } else { MOST_ATTEMPTS };
        match outcome {
            Outcome::Sent | Outcome::Refused => s.end_mail(id),
            Outcome::Later | Outcome::Unsure if attempts >= most => s.end_mail(id),
            Outcome::Later | Outcome::Unsure => {
                s.postpone_mail(id, real_now() + pause_after(attempts), true)
            }
            Outcome::Down => s.postpone_mail(id, real_now(), false),
        }
    };
    app.store(settle).await?;
    Ok(outcome)
}

async fn prepare(app: &App, mail: &Waiting) -> StoreResult<Option<Ready>> {
    let (mail, mailbox) = (mail.clone(), app.post.mailbox(&mail.address));
    let tokens = app.tokens.clone();
    let work = move |s: &Database| {
        let device = |user: &str, name: &str| tokens.pseudonym(&["known", user, name]);
        s.prepare_mail(&mail, &mailbox, device, real_now())
    };
    app.store(work).await
}

/// Sends as long as the service runs. Nothing here can stop it.
pub async fn deliver(app: std::sync::Arc<App>) {
    let mut pause = FIRST_PAUSE;
    let mut is_told = false;
    loop {
        let rest = match send_due(&app).await {
            Ok(Pass::Empty) => {
                (pause, is_told) = (FIRST_PAUSE, false);
                REST
            }
            Ok(Pass::Full) => {
                if !is_told {
                    warn!("MAIL_DAILY_LIMIT is reached: e-mails wait");
                }
                is_told = true;
                REST
            }
            Ok(Pass::Down) => {
                let this = pause;
                pause = (pause * 2).min(LONGEST_PAUSE);
                this
            }
            Err(error) => {
                warn!(%error, "queue of the e-mails not read");
                FIRST_PAUSE
            }
        };
        tokio::time::sleep(rest).await;
    }
}

/// Asks the owner of an account to prove its address.
pub fn ask_for_proof(store: &Database, user_id: &str, now: i64) -> StoreResult<()> {
    store.put_mail(user_id, now, &Letter::plain(Kind::Address))
}
