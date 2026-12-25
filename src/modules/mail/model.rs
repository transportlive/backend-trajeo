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
    pub part: Part,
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
/// hour, then in a day. And how many one account causes in a day, to any mailbox.
pub struct Allowance {
    pub gap: i64,
    pub hour: u32,
    pub day: u32,
    pub account: u32,
}

/// Messages that use the same part of the limit of the day, and that are counted
/// together for a mailbox.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// A new password, for an address that nobody proved: anyone can make such accounts.
    PasswordNew,
    Password,
    /// The same for a device that signed in to the account: strangers who ask again and
    /// again do not use up the one of the owner.
    PasswordKnown,
    Address,
    /// What a person changed, told to an address that nobody proved.
    ChangeNew,
    Change,
    /// What an admin decided, and what admins must do.
    Notice,
}

impl Part {
    pub const ALL: [Self; 7] = [
        Self::PasswordNew,
        Self::Password,
        Self::PasswordKnown,
        Self::Address,
        Self::ChangeNew,
        Self::Change,
        Self::Notice,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::PasswordNew => "password:new",
            Self::Password => "password",
            Self::PasswordKnown => "password:known",
            Self::Address => "address",
            Self::ChangeNew => "change:new",
            Self::Change => "change",
            Self::Notice => "notice",
        }
    }

    pub fn parse(word: &str) -> Self {
        Self::ALL.into_iter().find(|part| part.as_str() == word).unwrap_or(Self::Notice)
    }

    pub fn allowance(self) -> Allowance {
        let any = u32::MAX;
        match self {
            // Not counted for an account: a stranger who asks would shut its owner out.
            Self::PasswordNew | Self::Password | Self::PasswordKnown => {
                Allowance { gap: 50, hour: 3, day: 5, account: any }
            }
            Self::Address => Allowance { gap: 50, hour: 3, day: 6, account: 6 },
            Self::ChangeNew => Allowance { gap: 0, hour: 2, day: 2, account: 2 },
            Self::Change => Allowance { gap: 0, hour: 4, day: 6, account: 6 },
            Self::Notice => Allowance { gap: 0, hour: 6, day: 10, account: any },
        }
    }
}

impl Kind {
    /// The one of a password is only known when the message leaves.
    pub fn part(self, is_proved: bool) -> Part {
        match self {
            Self::Password | Self::PasswordSuspended if is_proved => Part::Password,
            Self::Password | Self::PasswordSuspended => Part::PasswordNew,
            Self::Address => Part::Address,
            Self::PasswordChanged | Self::AddressChanged if is_proved => Part::Change,
            Self::PasswordChanged | Self::AddressChanged => Part::ChangeNew,
            _ => Part::Notice,
        }
    }
}

/// Of the limit of the day. No share can use another one.
pub struct Share {
    pub name: &'static str,
    percent: u32,
    /// From what anyone can cause to what matters most: percents of the share that may be
    /// used by this part and those before it together.
    parts: &'static [(Part, u32)],
}

pub const SHARES: [Share; 3] = [
    Share {
        name: "passwords",
        percent: 50,
        parts: &[(Part::PasswordNew, 50), (Part::Password, 80), (Part::PasswordKnown, 100)],
    },
    Share { name: "confirmations", percent: 30, parts: &[(Part::Address, 100)] },
    Share {
        name: "notices",
        percent: 20,
        parts: &[(Part::ChangeNew, 35), (Part::Change, 70), (Part::Notice, 100)],
    },
];

/// Above this, the owner of the service is told.
const NEARLY: u32 = 80;

/// How a share stands.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareUse {
    pub name: &'static str,
    pub sent: u32,
    pub most: u32,
    /// The share, or what is open to new accounts in it, is almost used.
    pub is_nearly_full: bool,
    #[serde(skip)]
    open: Vec<Part>,
}

impl Share {
    /// `sent`: how many left in 24 hours, for each part.
    pub fn used(&self, daily_limit: u32, sent: impl Fn(Part) -> u32) -> ShareUse {
        let most = daily_limit * self.percent / 100;
        let (mut total, mut is_nearly_full) = (0, false);
        let mut rooms = Vec::with_capacity(self.parts.len());
        for (part, percent) in self.parts {
            total += sent(*part);
            let room = (most * percent).div_ceil(100);
            is_nearly_full |= total * 100 >= room * NEARLY;
            rooms.push((*part, total < room));
        }
        // What is full for a part is full for those that come before it.
        let is_open = |at: usize| rooms[at..].iter().all(|(_, has_room)| *has_room);
        let open = (0..rooms.len()).filter(|at| is_open(*at)).map(|at| rooms[at].0).collect();
        ShareUse { name: self.name, sent: total, most, is_nearly_full, open }
    }
}

impl ShareUse {
    pub fn is_open(&self, part: Part) -> bool {
        self.open.contains(&part)
    }
}

/// Links of one kind that work at the same time for an account: the last ones.
pub const MOST_LINKS: u32 = 5;
