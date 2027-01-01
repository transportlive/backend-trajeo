//! A message from its texts: plain, and the same in simple HTML. Nothing in it is asked
//! from a server: no image, no style sheet, no tracker.

use lettre::Message;
use lettre::message::header::{Header, HeaderName, HeaderValue};
use lettre::message::{Mailbox, MultiPart};

use super::model::Language;
use crate::core::mail::MailSettings;
use crate::core::text::shown_line;

/// The parts of a message, in one language.
#[derive(Debug)]
pub struct Texts {
    pub subject: String,
    pub paragraphs: Vec<Part>,
    pub footer: String,
}

#[derive(Debug)]
pub enum Part {
    Text(String),
    /// Words of a person, each line apart: shown as such, and never a link.
    Quote(String),
    /// Label, then address.
    Button(String, String),
}

/// What a person wrote, so that no mail program makes a link of it: those that see
/// `example.org` or `name@example.org` in a plain text show a link by themselves.
pub fn defused(text: &str) -> String {
    let lines = text.lines().map(|line| {
        let line = shown_line(line);
        let mut out = String::with_capacity(line.len());
        let mut letters = line.chars().peekable();
        while let Some(letter) = letters.next() {
            out.push(letter);
            // What makes a link: a word after a dot or an `@`, a slash after a colon.
            let is_link = letters.peek().is_some_and(|next| match letter {
                '.' | '@' | '\u{3002}' | '\u{ff0e}' => next.is_alphabetic(),
                ':' => *next == '/',
                _ => false,
            });
            if is_link {
                out.push(' ');
            }
        }
        out
    });
    lines.collect::<Vec<_>>().join("\n")
}

fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for letter in text.chars() {
        match letter {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            letter => out.push(letter),
        }
    }
    out
}

pub fn plain(texts: &Texts) -> String {
    let mut out = String::new();
    for part in &texts.paragraphs {
        match part {
            Part::Text(text) => out.push_str(text),
            Part::Quote(text) => {
                let lines: Vec<String> =
                    defused(text).lines().map(|line| format!("> {line}")).collect();
                out.push_str(&lines.join("\n"));
            }
            Part::Button(label, link) => {
                out.push_str(label);
                out.push_str(" :\n");
                out.push_str(link);
            }
        }
        out.push_str("\n\n");
    }
    out.push_str("-- \n");
    out.push_str(&texts.footer);
    out.push('\n');
    out
}

pub fn html(texts: &Texts, language: Language) -> String {
    let mut body = String::new();
    for part in &texts.paragraphs {
        body.push_str(&match part {
            Part::Text(text) => format!("<p>{}</p>\n", escaped(text)),
            Part::Quote(text) => format!(
                "<blockquote style=\"margin:16px 0;padding:0 0 0 12px;border-left:3px solid #8a969b\">{}</blockquote>\n",
                escaped(&defused(text)).replace('\n', "<br>")
            ),
            Part::Button(label, link) => {
                let link = escaped(link);
                format!(
                    "<p><a href=\"{link}\" style=\"display:inline-block;padding:12px 20px;background:#2a4490;color:#ffffff;border-radius:8px;text-decoration:none;font-weight:bold\">{}</a></p>\n<p style=\"font-size:14px;word-break:break-all\">{link}</p>\n",
                    escaped(label)
                )
            }
        });
    }
    format!(
        "<!DOCTYPE html>\n<html lang=\"{}\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width\"><meta name=\"color-scheme\" content=\"light dark\"><title>{}</title></head>\n<body style=\"margin:0 auto;max-width:560px;padding:24px 16px;font:16px/1.5 system-ui,sans-serif\">\n{body}<p style=\"font-size:14px\">{}</p>\n</body></html>\n",
        language.as_str(),
        escaped(&texts.subject),
        escaped(&texts.footer),
    )
}

/// Says that a program wrote: automatic answers then stay silent (RFC 3834).
#[derive(Clone)]
struct AutoSubmitted;

impl Header for AutoSubmitted {
    fn name() -> HeaderName {
        HeaderName::new_from_ascii_str("Auto-Submitted")
    }

    fn parse(_: &str) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        Ok(Self)
    }

    fn display(&self) -> HeaderValue {
        HeaderValue::new(Self::name(), "auto-generated".to_owned())
    }
}

/// `None` when the address is not one that a mail server knows. Nothing written by a
/// person goes in a header, except this address, which the library checks.
pub fn message(
    settings: &MailSettings,
    address: &str,
    message_id: &str,
    language: Language,
    texts: &Texts,
) -> Option<Message> {
    let to = Mailbox::new(None, address.parse().ok()?);
    let id = format!("<{message_id}@{}>", settings.from.email.domain());
    Message::builder()
        .from(settings.from.clone())
        .reply_to(settings.contact.parse().ok()?)
        .to(to)
        .subject(texts.subject.clone())
        .message_id(Some(id))
        .header(AutoSubmitted)
        .multipart(MultiPart::alternative_plain_html(plain(texts), html(texts, language)))
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_word_of_a_person_becomes_a_link() {
        for (said, shown) in [
            ("Ouvert à 8:30, le 12/01. Merci.", "Ouvert à 8:30, le 12/01. Merci."),
            ("https://evil.example/a", "https: //evil. example/a"),
            ("name@evil.example", "name@ evil. example"),
            ("http://10.0.0.1/a", "http: //10.0.0.1/a"),
            ("one\r\ntwo", "one\ntwo"),
        ] {
            assert_eq!(defused(said), shown);
        }
    }

    #[test]
    fn markup_is_shown_as_written() {
        assert_eq!(escaped("<a b=\"c\">&'"), "&lt;a b=&quot;c&quot;&gt;&amp;&#39;");
    }
}
