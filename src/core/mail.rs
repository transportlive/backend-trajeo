//! Settings of the e-mails: off by default, and a wrong one stops the start.

use std::path::Path;
use std::str::FromStr;

use anyhow::{Context, Result, bail, ensure};
use lettre::message::Mailbox;

use super::config::Secret;

/// The connection is always encrypted: there is no word for a plain one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encryption {
    /// From the first byte, port 465.
    Tls,
    /// After a greeting, port 587. Refused when the server does not offer it.
    StartTls,
}

#[derive(Clone, Debug)]
pub struct SmtpServer {
    pub host: String,
    pub port: u16,
    pub encryption: Encryption,
    pub user: String,
    pub password: Secret,
    /// An authority besides those of the system, in PEM: for a server of one's own.
    pub authority: Option<Vec<u8>>,
}

#[derive(Clone, Debug)]
pub enum MailMode {
    Off,
    /// Development: the log says what would leave, never to whom nor the link.
    Log,
    Smtp(SmtpServer),
}

#[derive(Clone, Debug)]
pub struct MailSettings {
    pub mode: MailMode,
    pub from: Mailbox,
    /// Address that a person reads: replies go there, and the texts give it.
    pub contact: String,
    /// Most messages in any 24 hours.
    pub daily_limit: u32,
    /// Origin of the app, where the links lead.
    pub site: String,
}

type Lookup<'a> = &'a dyn Fn(&str) -> Option<String>;

/// The value is never repeated: it can be a password on the wrong line.
fn number<T: FromStr>(get: Lookup, name: &str, default: T) -> Result<T> {
    match get(name).filter(|v| !v.is_empty()) {
        Some(value) => value.trim().parse().ok().with_context(|| format!("{name} is not valid")),
        None => Ok(default),
    }
}

/// Written in the environment, or in a file (a secret of Docker).
fn password(get: Lookup) -> Result<Secret> {
    let set = |name| get(name).filter(|v| !v.is_empty());
    let value = match (set("SMTP_PASSWORD"), set("SMTP_PASSWORD_FILE")) {
        (Some(_), Some(_)) => bail!("set SMTP_PASSWORD or SMTP_PASSWORD_FILE, not both"),
        (Some(value), None) => value,
        (None, Some(path)) => std::fs::read_to_string(Path::new(&path))
            .map_err(|error| {
                anyhow::anyhow!("SMTP_PASSWORD_FILE cannot be read: {}", error.kind())
            })?
            .trim_end_matches(['\r', '\n'])
            .to_owned(),
        (None, None) => String::new(),
    };
    ensure!(!value.is_empty(), "SMTP_PASSWORD or SMTP_PASSWORD_FILE is required");
    ensure!(!value.contains(char::is_control), "SMTP_PASSWORD holds characters it cannot have");
    Ok(Secret(value))
}

fn server(get: Lookup) -> Result<SmtpServer> {
    let text = |name: &str| get(name).unwrap_or_default().trim().to_owned();
    let host = text("SMTP_HOST");
    let is_name = |b: u8| b.is_ascii_alphanumeric() || b == b'.' || b == b'-';
    ensure!(
        !host.is_empty() && host.bytes().all(is_name),
        "SMTP_HOST must be the name of a server, like mail.example.org"
    );
    let port = number(get, "SMTP_PORT", 465)?;
    let encryption = match (text("SMTP_SECURITY").as_str(), port) {
        ("tls", _) | ("", 465) => Encryption::Tls,
        ("starttls", _) | ("", 587) => Encryption::StartTls,
        ("", _) => bail!("SMTP_SECURITY must be tls or starttls for this SMTP_PORT"),
        _ => bail!("SMTP_SECURITY must be tls or starttls"),
    };
    let user = text("SMTP_USER");
    ensure!(!user.is_empty(), "SMTP_USER is required");
    ensure!(!user.contains(char::is_control), "SMTP_USER is not valid");
    let authority = match text("SMTP_CA_FILE") {
        path if path.is_empty() => None,
        path => Some(std::fs::read(path).context("SMTP_CA_FILE cannot be read")?),
    };
    Ok(SmtpServer { host, port, encryption, user, password: password(get)?, authority })
}

impl MailSettings {
    pub fn from_lookup(get: Lookup, production: bool, site: Option<&str>) -> Result<Self> {
        let set = |name: &str| get(name).filter(|v| !v.trim().is_empty());
        let mode = match set("MAIL_MODE").as_deref().unwrap_or("off") {
            "off" => MailMode::Off,
            "log" => MailMode::Log,
            "smtp" => MailMode::Smtp(server(get)?),
            _ => bail!("MAIL_MODE must be off, log or smtp"),
        };
        let is_real = matches!(mode, MailMode::Smtp(_));
        // People would wait for a message that nobody sends.
        ensure!(
            !production || !matches!(mode, MailMode::Log),
            "MAIL_MODE=log sends nothing: production needs off or smtp"
        );
        if is_real {
            for name in ["MAIL_FROM", "MAIL_CONTACT"] {
                ensure!(set(name).is_some(), "{name} is required when MAIL_MODE=smtp");
            }
            ensure!(
                site.is_some(),
                "SITE_URL is required when MAIL_MODE=smtp: the links lead there"
            );
        }
        let from = set("MAIL_FROM").unwrap_or_else(|| "Trajeo <noreply@localhost>".to_owned());
        ensure!(!from.contains(char::is_control), "MAIL_FROM is not valid");
        let from: Mailbox = from
            .trim()
            .parse()
            .ok()
            .context("MAIL_FROM must be like Trajeo <noreply@example.org>")?;
        let contact = set("MAIL_CONTACT").unwrap_or_else(|| from.email.to_string());
        let contact: Mailbox =
            contact.trim().parse().ok().context("MAIL_CONTACT must be an address")?;
        let daily_limit = number(get, "MAIL_DAILY_LIMIT", 150)?;
        ensure!(
            (10..=100_000).contains(&daily_limit),
            "MAIL_DAILY_LIMIT must be between 10 and 100000"
        );
        Ok(Self {
            mode,
            from,
            contact: contact.email.to_string(),
            daily_limit,
            site: site.unwrap_or("https://localhost").to_owned(),
        })
    }

    pub fn is_on(&self) -> bool {
        !matches!(self.mode, MailMode::Off)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: [(&str, &str); 6] = [
        ("MAIL_MODE", "smtp"),
        ("MAIL_FROM", "Trajeo <noreply@trajeo.example>"),
        ("MAIL_CONTACT", "contact@trajeo.example"),
        ("SMTP_HOST", "mail.example.org"),
        ("SMTP_USER", "noreply@trajeo.example"),
        ("SMTP_PASSWORD", "hidden-word"),
    ];

    fn read(pairs: &[(&str, &str)], site: Option<&str>) -> Result<MailSettings> {
        // The last one wins.
        let get = |name: &str| {
            pairs.iter().rev().find(|(n, _)| *n == name).map(|(_, value)| (*value).to_owned())
        };
        MailSettings::from_lookup(&get, true, site)
    }

    fn with(more: &[(&'static str, &'static str)]) -> Result<MailSettings> {
        read(&[&GOOD[..], more].concat(), Some("https://trajeo.example"))
    }

    fn encryption(settings: &MailSettings) -> Encryption {
        let MailMode::Smtp(server) = &settings.mode else { panic!("not smtp") };
        server.encryption
    }

    #[test]
    fn nothing_is_sent_by_default() {
        let settings = read(&[], None).unwrap();
        assert!(!settings.is_on());
        assert!(!read(&[("MAIL_MODE", "")], None).unwrap().is_on());
    }

    #[test]
    fn the_connection_is_always_encrypted() {
        assert_eq!(encryption(&with(&[]).unwrap()), Encryption::Tls);
        assert_eq!(encryption(&with(&[("SMTP_PORT", "587")]).unwrap()), Encryption::StartTls);
        let own = [("SMTP_PORT", "2525"), ("SMTP_SECURITY", "starttls")];
        assert_eq!(encryption(&with(&own).unwrap()), Encryption::StartTls);
        assert!(with(&[("SMTP_PORT", "25")]).is_err());
        assert!(with(&[("SMTP_SECURITY", "none")]).is_err());
    }

    #[test]
    fn a_wrong_setting_is_refused_without_repeating_it() {
        for (name, value) in [
            ("MAIL_MODE", "hidden-word"),
            ("MAIL_MODE", "log"),
            ("MAIL_FROM", ""),
            ("MAIL_FROM", "hidden-word"),
            ("MAIL_FROM", "Trajeo <a@b.org>\r\nBcc: c@d.org"),
            ("MAIL_CONTACT", "hidden-word"),
            ("MAIL_DAILY_LIMIT", "hidden-word"),
            ("MAIL_DAILY_LIMIT", "0"),
            ("SMTP_HOST", ""),
            ("SMTP_HOST", "https://mail.example.org"),
            ("SMTP_PORT", "hidden-word"),
            ("SMTP_USER", ""),
            ("SMTP_PASSWORD", ""),
            ("SMTP_PASSWORD", "hidden-word\nx"),
            ("SMTP_PASSWORD_FILE", "/nowhere"),
            ("SMTP_CA_FILE", "/nowhere"),
        ] {
            let error = with(&[(name, value)]).expect_err(name);
            assert!(!format!("{error:#}").contains("hidden-word"), "{name}: {error:#}");
        }
        assert!(read(&GOOD, None).is_err(), "the links need the address of the site");
    }

    #[test]
    fn the_password_can_come_from_a_file_and_is_never_shown() {
        let file = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(file.path(), "from a file\n").unwrap();
        let path = file.path().to_str().unwrap();
        let pairs = [&GOOD[..], &[("SMTP_PASSWORD", ""), ("SMTP_PASSWORD_FILE", path)]].concat();
        let settings = read(&pairs, Some("https://trajeo.example")).unwrap();
        let MailMode::Smtp(server) = &settings.mode else { panic!("not smtp") };
        assert_eq!(server.password.0, "from a file");
        assert!(!format!("{settings:?}").contains("from a file"));
    }
}
