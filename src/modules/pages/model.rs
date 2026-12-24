//! Languages, and what a page says before it becomes HTML.

use serde_json::Value;

use crate::core::time::Day;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Language {
    Fr,
    Nl,
    En,
}

impl Language {
    pub const ALL: [Self; 3] = [Self::Fr, Self::Nl, Self::En];

    pub fn code(self) -> &'static str {
        self.of("fr", "nl", "en")
    }

    pub fn parse(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|l| l.code() == code)
    }

    /// The first language of an operator that we also have; French otherwise.
    pub fn first_of(codes: &[&str]) -> Self {
        codes.iter().find_map(|code| Self::parse(code)).unwrap_or(Self::Fr)
    }

    /// One text among its three versions.
    pub fn of<T>(self, fr: T, nl: T, en: T) -> T {
        match self {
            Self::Fr => fr,
            Self::Nl => nl,
            Self::En => en,
        }
    }
}

/// A link of the site: its text and its path.
#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    pub text: String,
    pub path: String,
}

impl Link {
    pub fn new(text: impl Into<String>, path: impl Into<String>) -> Self {
        Self { text: text.into(), path: path.into() }
    }
}

/// A page, without what is the same for all of them.
#[derive(Clone, Debug)]
pub struct Document {
    pub language: Language,
    pub path: String,
    /// Same content in the other languages, this one included. Empty = only one.
    pub alternates: Vec<(Language, String)>,
    pub title: String,
    pub description: String,
    /// From the first page of the site to this one.
    pub trail: Vec<Link>,
    /// Worth a place in a search engine.
    pub is_indexed: bool,
    /// Day of the last change of what it says.
    pub updated: Option<Day>,
    /// HTML of the content, `<h1>` included.
    pub body: String,
    /// Structured data; the trail is added.
    pub data: Vec<Value>,
}

/// What an address leads to.
pub enum Answer {
    Page(Box<Document>),
    /// The page has another address, given as a path.
    Moved(String),
    Missing {
        language: Language,
        /// It existed.
        is_gone: bool,
    },
}

/// The only place where these pages take the name of the app from.
pub const APP_NAME: &str = "Trajeo";

/// A file that anyone may download.
#[derive(Clone, Debug)]
pub struct DataFile {
    /// `2026-11`.
    pub period: String,
    /// Path on the API.
    pub url: String,
    pub bytes: u64,
    pub license: &'static str,
}
