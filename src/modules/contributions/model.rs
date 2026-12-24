//! A request, and what became of it.

use serde::{Deserialize, Serialize};

/// Requests that wait for an answer. Beyond, the form is closed: nobody would
/// read them, and a flood must not fill the disk.
pub const MOST_WAITING: u32 = 500;
/// Six months for a request that nobody answered, a year after the answer.
pub const DAYS_UNANSWERED: i64 = 183;
pub const DAYS_ANSWERED: i64 = 365;

/// The words of the contract are also those of the database.
macro_rules! words {
    ($(#[$doc:meta])* $name:ident { $($variant:ident = $word:literal),+ $(,)? }) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
        pub enum $name { $(#[serde(rename = $word)] $variant),+ }

        impl $name {
            pub const ALL: &[Self] = &[$(Self::$variant),+];

            pub fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $word),+ }
            }

            pub fn parse(word: &str) -> Option<Self> {
                Self::ALL.iter().copied().find(|known| known.as_str() == word)
            }
        }
    };
}

words!(Kind { Person = "person", Institution = "institution" });
words!(
    /// Language of the form, and of the page that answers.
    Language { French = "fr", Dutch = "nl", English = "en" }
);
words!(State { New = "new", Answered = "answered", Accepted = "accepted", Refused = "refused" });
words!(
    /// What a person would like to do.
    Wish {
        Code = "code",
        Translation = "translation",
        Design = "design",
        Testing = "testing",
        Data = "data",
        Documentation = "documentation",
        Other = "other",
    }
);
words!(
    /// Languages that a person speaks.
    Spoken { French = "fr", Dutch = "nl", German = "de", English = "en", Other = "other" }
);
words!(Sector {
    Transport = "transport",
    Municipality = "municipality",
    University = "university",
    Press = "press",
    Association = "association",
    Other = "other",
});
words!(
    /// What an institution asks for.
    Request {
        Source = "source",
        Audit = "audit",
        Data = "data",
        Partnership = "partnership",
        Other = "other",
    }
);

/// What only one of the two forms asks.
#[derive(Clone, Debug, PartialEq)]
pub enum Sender {
    Person { github: String, wishes: Vec<Wish>, languages: Vec<Spoken> },
    Institution { organisation: String, sector: Sector, contact: String, request: Request },
}

impl Sender {
    pub fn kind(&self) -> Kind {
        match self {
            Self::Person { .. } => Kind::Person,
            Self::Institution { .. } => Kind::Institution,
        }
    }

    /// Who asks, in a list.
    pub fn name(&self) -> &str {
        match self {
            Self::Person { github, .. } => github,
            Self::Institution { organisation, .. } => organisation,
        }
    }
}

/// Checked, not kept yet. Never the address of the network.
#[derive(Clone, Debug, PartialEq)]
pub struct Draft {
    pub language: Language,
    pub sender: Sender,
    pub email: Option<String>,
    pub message: String,
}

#[derive(Clone, Debug)]
pub struct Contribution {
    pub id: String,
    pub draft: Draft,
    pub created_at: i64,
    pub state: State,
    /// Last change of the state; none while the request is new.
    pub decided_at: Option<i64>,
    /// For the moderators. The sender can ask to read it.
    pub note: String,
}

impl Contribution {
    /// When it is deleted by itself, unless its state changes again.
    pub fn expires_at(&self) -> i64 {
        let day = 86_400;
        match self.decided_at {
            Some(at) => at + DAYS_ANSWERED * day,
            None => self.created_at + DAYS_UNANSWERED * day,
        }
    }
}

/// What became of a draft.
#[derive(Debug, PartialEq, Eq)]
pub enum Kept {
    Added,
    /// The same one is already waiting: a button pressed twice.
    Known,
    /// Too many are waiting.
    Full,
}

/// What a moderator changes.
#[derive(Clone, Debug, Default)]
pub struct Change {
    pub state: Option<State>,
    pub note: Option<String>,
}
