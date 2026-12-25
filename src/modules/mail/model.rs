//! What an e-mail can say, and how long it is worth sending.

use serde::{Deserialize, Serialize};

const MINUTE: i64 = 60;
const HOUR: i64 = 3_600;

/// Of the texts written by the server.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Language {
    #[default]
    Fr,
    Nl,
    En,
}

impl Language {
    pub const ALL: [Self; 3] = [Self::Fr, Self::Nl, Self::En];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Fr => "fr",
            Self::Nl => "nl",
            Self::En => "en",
        }
    }

    pub fn parse(word: &str) -> Self {
        Self::ALL.into_iter().find(|l| l.as_str() == word).unwrap_or_default()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Somebody forgot the password of the account with this address, if there is one.
    Password,
    /// The same for a suspended account: no link.
    PasswordSuspended,
    /// Is this address yours?
    Address,
    PasswordChanged,
    /// To the former address.
    AddressChanged,
    Suspended,
    Reactivated,
    Deleted,
    RequestAccepted,
    RequestRefused,
    /// To the admins: requests wait.
    Waiting,
}

impl Kind {
    pub const ALL: [Self; 11] = [
        Self::Password,
        Self::PasswordSuspended,
        Self::Address,
        Self::PasswordChanged,
        Self::AddressChanged,
        Self::Suspended,
        Self::Reactivated,
        Self::Deleted,
        Self::RequestAccepted,
        Self::RequestRefused,
        Self::Waiting,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Password => "password",
            Self::PasswordSuspended => "passwordSuspended",
            Self::Address => "address",
            Self::PasswordChanged => "passwordChanged",
            Self::AddressChanged => "addressChanged",
            Self::Suspended => "suspended",
            Self::Reactivated => "reactivated",
            Self::Deleted => "deleted",
            Self::RequestAccepted => "requestAccepted",
            Self::RequestRefused => "requestRefused",
            Self::Waiting => "waiting",
        }
    }

    pub fn parse(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.as_str() == word)
    }

    /// Seconds after which it is not sent any more.
    pub fn worth(self) -> i64 {
        match self {
            // As long as its link: the person has asked again since.
            Self::Password | Self::PasswordSuspended => PASSWORD_LINK,
            Self::Address | Self::Waiting => 12 * HOUR,
            _ => 72 * HOUR,
        }
    }

    /// Purpose of its link, and how long this one works.
    pub fn link(self) -> Option<(&'static str, i64)> {
        match self {
            Self::Password => Some((PASSWORD, PASSWORD_LINK)),
            Self::Address => Some((ADDRESS, 24 * HOUR)),
            _ => None,
        }
    }
}

/// Purposes of the links.
pub const PASSWORD: &str = "password";
pub const ADDRESS: &str = "address";

const PASSWORD_LINK: i64 = 30 * MINUTE;

/// What the text needs besides its kind. Never the name of an account: whoever signs up
/// with the address of somebody else would write to them.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Content {
    /// Reason of an admin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub organisation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u32>,
    /// The device that asked for a new password, as it names itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Letter {
    pub kind: Kind,
    pub content: Content,
}

impl Letter {
    pub fn plain(kind: Kind) -> Self {
        Self { kind, content: Content::default() }
    }

    /// With the reason of an admin, if he gave one.
    pub fn because(kind: Kind, reason: &str) -> Self {
        let text = Some(reason.to_owned()).filter(|reason| !reason.is_empty());
        Self { kind, content: Content { text, ..Content::default() } }
    }
}

/// A row of the queue, taken by the task that sends.
#[derive(Clone, Debug)]
pub struct Waiting {
    pub id: i64,
    pub message_id: String,
    pub kind: Kind,
    pub user_id: Option<String>,
    pub address: String,
    pub language: Language,
    pub content: Content,
    pub attempts: u32,
}

/// In the copy that a person asks for.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Pending {
    pub kind: String,
    pub content: Content,
    /// Deleted then, sent or not.
    pub kept_until: i64,
}

/// Ready to leave.
#[derive(Debug)]
pub struct Ready {
    pub kind: Kind,
    pub address: String,
    pub language: Language,
    pub content: Content,
    /// Where its button leads, with the secret after the `#`.
    pub link: Option<String>,
    /// Row that counts it, taken back when it surely did not leave.
    pub sending: i64,
}

/// What became of an attempt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Sent,
    /// The server refuses this message for good.
    Refused,
    /// The server refuses it for now.
    Later,
    /// It was cut or silent: the message may have left.
    Unsure,
    /// Nobody answers, or not as it should: nothing left, and nothing else would.
    Down,
}

/// How long a row that was taken stays so. Longer than any attempt: after a stop in the
/// middle of a sending, it is tried again.
pub const LEASE: i64 = 10 * MINUTE;

/// Attempts for one message, and those that may each have delivered it: a server that
/// cuts at the end every time must not fill a mailbox with copies.
pub const MOST_ATTEMPTS: u32 = 6;
pub const MOST_UNSURE: u32 = 3;

/// Wait after each attempt.
pub fn pause_after(attempts: u32) -> i64 {
    let minutes = [1, 5, 30, 120, 360];
    minutes[(attempts.max(1) as usize - 1).min(minutes.len() - 1)] * MINUTE
}

/// Questions about a forgotten password that may wait at the same time.
pub const MOST_ASKED: u32 = 500;

/// What one mailbox receives, whoever asks: seconds between two messages, how many in an
/// hour, then in a day.
pub struct Allowance {
    pub name: &'static str,
    pub gap: i64,
    pub hour: u32,
    pub day: u32,
}

/// A device that signed in to the account has its own: strangers who ask again and again
/// do not use up the one of the owner.
pub const PASSWORD_KNOWN: Allowance =
    Allowance { name: "password:known", gap: 50, hour: 3, day: 5 };

impl Kind {
    pub fn allowance(self) -> Allowance {
        match self {
            Self::Password | Self::PasswordSuspended => {
                Allowance { name: PASSWORD, gap: 50, hour: 3, day: 5 }
            }
            Self::Address => Allowance { name: ADDRESS, gap: 50, hour: 3, day: 6 },
            _ => Allowance { name: "notice", gap: 0, hour: 6, day: 10 },
        }
    }
}

/// Links of one kind that work at the same time for an account: the last ones.
pub const MOST_LINKS: u32 = 5;
