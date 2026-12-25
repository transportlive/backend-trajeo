//! A small mail server for the tests: TLS with a certificate made on the spot, and
//! every way to be unhelpful. Nothing here leaves the computer.

use std::net::SocketAddr;
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bus_backend::core::clock::Clock;
use bus_backend::modules::mail::service::{Pass, send_due};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::ServerConfig;
use tokio_rustls::rustls::pki_types::pem::PemObject;
use tokio_rustls::rustls::pki_types::{CertificateDer, PrivateKeyDer};

use super::{Bench, now};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mood {
    Kind,
    /// Says nothing at all once connected.
    Silent,
    WrongPassword,
    /// 550 for the recipient, for good.
    Refuses,
    /// 451, come back later.
    Busy,
    /// Takes the message, and goes away without a word.
    CutsAfterMessage,
    /// Goes away in the middle of the commands.
    CutsAtRecipient,
    /// The same as `Kind`, but the last word takes forever.
    HangsAfterMessage,
    /// Offers no encryption.
    InClear,
}

/// What the server received: envelope, then the message as it came.
#[derive(Clone, Debug)]
pub struct Received {
    pub to: String,
    pub raw: String,
}

#[derive(Default)]
struct Seen {
    received: Vec<Received>,
    connections: usize,
    /// Commands that came without encryption.
    in_clear: Vec<String>,
}

pub struct MailServer {
    pub port: u16,
    mood: Arc<Mutex<Mood>>,
    seen: Arc<Mutex<Seen>>,
    task: JoinHandle<()>,
    pub dir: tempfile::TempDir,
}

fn openssl(dir: &Path, arguments: &str) {
    let done = Command::new("openssl").args(arguments.split(' ')).current_dir(dir).output();
    let done = done.expect("openssl is needed by these tests");
    assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
}

/// An authority of its own, and a certificate for `localhost`.
fn certificates(dir: &Path) -> ServerConfig {
    let curve = "-newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes";
    std::fs::write(
        dir.join("leaf.ext"),
        "subjectAltName=DNS:localhost\nbasicConstraints=CA:FALSE\nextendedKeyUsage=serverAuth\n",
    )
    .unwrap();
    openssl(dir, &format!("req -x509 {curve} -keyout ca.key -out ca.pem -days 2 -subj /CN=Test"));
    openssl(dir, &format!("req {curve} -keyout leaf.key -out leaf.csr -subj /CN=localhost"));
    openssl(
        dir,
        "x509 -req -in leaf.csr -CA ca.pem -CAkey ca.key -CAcreateserial -out leaf.pem -days 2 -extfile leaf.ext",
    );
    let chain = CertificateDer::pem_file_iter(dir.join("leaf.pem")).unwrap();
    let chain = chain.collect::<Result<_, _>>().unwrap();
    let key = PrivateKeyDer::from_pem_file(dir.join("leaf.key")).unwrap();
    let provider = Arc::new(tokio_rustls::rustls::crypto::aws_lc_rs::default_provider());
    ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(chain, key)
        .unwrap()
}

trait Stream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Stream for T {}

struct Talk {
    mood: Arc<Mutex<Mood>>,
    seen: Arc<Mutex<Seen>>,
    tls: TlsAcceptor,
}

impl Talk {
    fn mood(&self) -> Mood {
        *self.mood.lock().unwrap()
    }

    /// `None` when the talk is over; the stream when TLS must start on it.
    async fn hold(
        &self,
        stream: Box<dyn Stream>,
        is_encrypted: bool,
    ) -> std::io::Result<Option<Box<dyn Stream>>> {
        let mut stream = BufReader::new(stream);
        let (mut to, mut line) = (String::new(), String::new());
        loop {
            line.clear();
            if stream.read_line(&mut line).await? == 0 {
                return Ok(None);
            }
            if !is_encrypted {
                self.seen.lock().unwrap().in_clear.push(line.trim().to_owned());
            }
            let word = line.split([' ', '\r']).next().unwrap_or_default().to_uppercase();
            let mood = self.mood();
            let answer = match word.as_str() {
                "EHLO" if is_encrypted => "250-localhost\r\n250 AUTH PLAIN LOGIN\r\n",
                "EHLO" if mood == Mood::InClear => "250-localhost\r\n250 AUTH PLAIN LOGIN\r\n",
                "EHLO" => "250-localhost\r\n250 STARTTLS\r\n",
                "STARTTLS" => {
                    stream.write_all(b"220 go\r\n").await?;
                    return Ok(Some(stream.into_inner()));
                }
                "AUTH" if mood == Mood::WrongPassword => "535 wrong\r\n",
                "AUTH" => "235 welcome\r\n",
                "RCPT" => {
                    to = line.trim().trim_start_matches("RCPT TO:").trim_matches(['<', '>']).into();
                    match mood {
                        Mood::Refuses => "550 nobody here\r\n",
                        Mood::Busy => "451 later\r\n",
                        Mood::CutsAtRecipient => return Ok(None),
                        _ => "250 ok\r\n",
                    }
                }
                "DATA" => {
                    stream.write_all(b"354 speak\r\n").await?;
                    let mut raw = String::new();
                    loop {
                        line.clear();
                        if stream.read_line(&mut line).await? == 0 {
                            return Ok(None);
                        }
                        if line == ".\r\n" {
                            break;
                        }
                        raw.push_str(line.strip_prefix('.').unwrap_or(&line));
                    }
                    self.seen.lock().unwrap().received.push(Received { to: to.clone(), raw });
                    match mood {
                        Mood::CutsAfterMessage => return Ok(None),
                        Mood::HangsAfterMessage => std::future::pending().await,
                        _ => "250 taken\r\n",
                    }
                }
                "QUIT" => {
                    stream.write_all(b"221 bye\r\n").await?;
                    return Ok(None);
                }
                _ => "250 ok\r\n",
            };
            stream.write_all(answer.as_bytes()).await?;
        }
    }

    async fn serve(&self, stream: tokio::net::TcpStream, is_implicit: bool) -> std::io::Result<()> {
        self.seen.lock().unwrap().connections += 1;
        if self.mood() == Mood::Silent {
            std::future::pending::<()>().await;
        }
        let greeting = b"220 localhost\r\n";
        if !is_implicit {
            let mut stream: Box<dyn Stream> = Box::new(stream);
            stream.write_all(greeting).await?;
            let Some(stream) = self.hold(stream, false).await? else { return Ok(()) };
            let stream = self.tls.accept(stream).await?;
            return self.hold(Box::new(stream), true).await.map(|_| ());
        }
        let mut stream = self.tls.accept(stream).await?;
        stream.write_all(greeting).await?;
        self.hold(Box::new(stream), true).await.map(|_| ())
    }
}

impl MailServer {
    /// `is_implicit`: encrypted from the first byte, or after STARTTLS.
    pub async fn start(is_implicit: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let tls = TlsAcceptor::from(Arc::new(certificates(dir.path())));
        let listener = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0))).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let mood = Arc::new(Mutex::new(Mood::Kind));
        let seen = Arc::<Mutex<Seen>>::default();
        let talk = Arc::new(Talk { mood: mood.clone(), seen: seen.clone(), tls });
        let task = tokio::spawn(async move {
            // Dropped with the server: the talks end too.
            let mut talks = tokio::task::JoinSet::new();
            loop {
                let (stream, _) = listener.accept().await.unwrap();
                let talk = talk.clone();
                talks.spawn(async move {
                    let _ = talk.serve(stream, is_implicit).await;
                });
            }
        });
        Self { port, mood, seen, task, dir }
    }

    pub fn is(&self, mood: Mood) {
        *self.mood.lock().unwrap() = mood;
    }

    /// Nobody listens any more.
    pub fn stop(&self) {
        self.task.abort();
    }

    pub fn connections(&self) -> usize {
        self.seen.lock().unwrap().connections
    }

    pub fn said_in_clear(&self) -> Vec<String> {
        self.seen.lock().unwrap().in_clear.clone()
    }

    pub fn received(&self) -> Vec<Received> {
        self.seen.lock().unwrap().received.clone()
    }

    /// What came since the last call.
    pub fn take(&self) -> Vec<Received> {
        std::mem::take(&mut self.seen.lock().unwrap().received)
    }

    /// A service that writes through this server.
    pub fn bench(&self) -> Bench {
        self.bench_with(&[])
    }

    pub fn bench_with(&self, more: &[(&str, &str)]) -> Bench {
        let (port, authority) = (self.port.to_string(), self.dir.path().join("ca.pem"));
        let mut settings = more.to_vec();
        settings.extend([
            ("MAIL_MODE", "smtp"),
            ("MAIL_FROM", "Trajeo <noreply@trajeo.example>"),
            ("MAIL_CONTACT", "contact@trajeo.example"),
            ("SITE_URL", "https://trajeo.example"),
            ("SMTP_HOST", "localhost"),
            ("SMTP_PORT", &port),
            ("SMTP_SECURITY", "tls"),
            ("SMTP_USER", "noreply@trajeo.example"),
            ("SMTP_PASSWORD", "only for this test"),
            ("SMTP_CA_FILE", authority.to_str().unwrap()),
        ]);
        Bench::with(&settings, Clock::Fixed(now()))
    }

    /// Sends what waits, and returns what arrived.
    pub async fn deliver(&self, bench: &Bench) -> Vec<Received> {
        self.pass(bench).await;
        self.take()
    }

    pub async fn pass(&self, bench: &Bench) -> Pass {
        let pass = tokio::time::timeout(Duration::from_secs(60), send_due(&bench.app));
        pass.await.expect("the sending never ends").unwrap()
    }
}

fn unquoted(text: &str) -> String {
    let text = text.replace("=\r\n", "");
    let (bytes, mut out, mut at) = (text.as_bytes(), Vec::new(), 0);
    while at < bytes.len() {
        if bytes[at] == b'=' {
            out.push(u8::from_str_radix(&text[at + 1..at + 3], 16).unwrap());
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8(out).unwrap()
}

impl Received {
    /// The headers of the message, not those of its parts.
    pub fn head(&self) -> &str {
        self.raw.split_once("\r\n\r\n").unwrap().0
    }

    /// One header, on one line.
    pub fn header(&self, name: &str) -> String {
        let head = self.head().replace("\r\n ", " ");
        let start = format!("{name}: ");
        head.lines().find_map(|line| line.strip_prefix(&start)).unwrap_or_default().to_owned()
    }

    fn part(&self, kind: &str) -> String {
        let after = self.raw.split(&format!("Content-Type: {kind}")).nth(1).unwrap();
        let (head, body) = after.split_once("\r\n\r\n").unwrap();
        let body = body.split("\r\n--").next().unwrap();
        if head.contains("quoted-printable") {
            return unquoted(body).replace("\r\n", "\n");
        }
        assert!(!head.contains("base64"), "{head}");
        body.replace("\r\n", "\n")
    }

    pub fn text(&self) -> String {
        self.part("text/plain")
    }

    pub fn html(&self) -> String {
        self.part("text/html")
    }

    /// The secret of its link, after the `#`.
    pub fn secret(&self) -> String {
        let text = self.text();
        let link = text.lines().find(|line| line.starts_with("https://trajeo.example/account/"));
        link.expect("no link").split_once('#').unwrap().1.to_owned()
    }
}
