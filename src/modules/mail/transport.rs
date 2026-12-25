//! The way to the mail server: always encrypted, with its certificate checked.
//!
//! The steps are taken one by one, and not by the ready-made transport of the library: a
//! wrong password or a server that is down says nothing about the message, which stays.

use std::time::Duration;

use anyhow::{Context, Result};
use lettre::Message;
use lettre::transport::smtp::Error;
use lettre::transport::smtp::authentication::{Credentials, Mechanism};
use lettre::transport::smtp::client::{AsyncSmtpConnection, Certificate, TlsParameters};
use lettre::transport::smtp::extension::ClientId;
use tracing::warn;

use super::model::Outcome;
use crate::core::mail::{Encryption, SmtpServer};

/// To reach the server, then to be known by it, then to give it the message: one that
/// sends a byte now and then holds nobody longer. All of it is far below `LEASE`.
const REACH: Duration = Duration::from_secs(10);
const GREET: Duration = Duration::from_secs(30);
const GIVE: Duration = Duration::from_secs(60);

pub struct Courier {
    host: String,
    port: u16,
    encryption: Encryption,
    tls: TlsParameters,
    credentials: Credentials,
    /// How this service names itself: the domain it writes from.
    hello: ClientId,
}

impl Courier {
    pub fn new(server: &SmtpServer, domain: &str) -> Result<Self> {
        let mut tls = TlsParameters::builder(server.host.clone());
        if let Some(pem) = &server.authority {
            let authority = Certificate::from_pem(pem).ok();
            tls = tls.add_root_certificate(authority.context("SMTP_CA_FILE is not in PEM")?);
        }
        Ok(Self {
            host: server.host.clone(),
            port: server.port,
            encryption: server.encryption,
            tls: tls.build_rustls().context("TLS settings of the mail server")?,
            credentials: Credentials::new(server.user.clone(), server.password.0.clone()),
            hello: ClientId::Domain(domain.to_owned()),
        })
    }

    async fn connect(&self) -> Result<AsyncSmtpConnection, Error> {
        let first = (self.encryption == Encryption::Tls).then(|| self.tls.clone());
        let server = (self.host.as_str(), self.port);
        let mut connection =
            AsyncSmtpConnection::connect_tokio1(server, Some(REACH), &self.hello, first, None)
                .await?;
        if self.encryption == Encryption::StartTls {
            // An error when the server does not offer it: never in clear.
            connection.starttls(self.tls.clone(), &self.hello).await?;
        }
        connection.auth(&[Mechanism::Plain, Mechanism::Login], &self.credentials).await?;
        Ok(connection)
    }

    /// Never says why with the words of the server: they can hold the address.
    pub async fn send(&self, message: &Message) -> Outcome {
        let connection = tokio::time::timeout(GREET, self.connect()).await;
        let mut connection = match connection {
            Ok(Ok(connection)) => connection,
            Ok(Err(error)) => {
                warn!(code = code(&error), cause = cause(&error), "mail server not reached");
                return Outcome::Down;
            }
            Err(_) => {
                warn!(cause = "slow", "mail server not reached");
                return Outcome::Down;
            }
        };
        let bytes = message.formatted();
        let sent = tokio::time::timeout(GIVE, connection.send(message.envelope(), &bytes)).await;
        match sent {
            Ok(Ok(_)) => {
                // Delivered already, whatever happens to the goodbye.
                let _ = tokio::time::timeout(Duration::from_secs(2), connection.quit()).await;
                Outcome::Sent
            }
            Ok(Err(error)) => {
                warn!(code = code(&error), cause = cause(&error), "e-mail refused or cut");
                match &error {
                    error if error.is_permanent() || error.is_client() => Outcome::Refused,
                    error if error.is_transient() => Outcome::Later,
                    _ => Outcome::Unsure,
                }
            }
            Err(_) => {
                warn!(cause = "slow", "e-mail refused or cut");
                Outcome::Unsure
            }
        }
    }
}

fn code(error: &Error) -> Option<u16> {
    error.status().map(Into::into)
}

fn cause(error: &Error) -> &'static str {
    match error {
        error if error.is_timeout() => "timeout",
        error if error.is_tls() => "certificate or TLS",
        error if error.is_permanent() || error.is_transient() => "refusal",
        error if error.is_client() => "not supported",
        _ => "network",
    }
}
