//! One Sajilo at a time. The first copy listens on a loopback socket and writes
//! its port and a secret to a lock file in the data folder. A second launch reads
//! that file, hands its arguments (links, `.torrent` files, `sajilo://` links) to
//! the first copy and exits. A lock file whose copy has gone (crash, power cut)
//! is simply taken over.
//!
//! Plain TCP on 127.0.0.1 works the same on Windows, macOS and Linux with only
//! the standard library; the secret keeps other local programs from injecting
//! links.

use std::io::{BufRead as _, BufReader, Write as _};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use eframe::egui;

const LOCK_FILE: &str = "instance.lock";
/// How long a second launch waits for the first copy to answer.
const ANSWER_WAIT: Duration = Duration::from_secs(2);
/// The first copy's reply once it has the arguments.
const ACK: &str = "ok";

/// What starting up found.
pub enum Claim {
    /// Another copy is running and has the arguments: exit now.
    Forwarded,
    /// This is the only copy. Arguments other copies send arrive here.
    Primary(Inbox),
}

/// Arguments sent by later launches, and the window to raise for them.
pub struct Inbox {
    rx: mpsc::Receiver<Vec<String>>,
    tx: mpsc::Sender<Vec<String>>,
    ctx: std::sync::Arc<std::sync::OnceLock<egui::Context>>,
}

/// Puts arguments in the inbox from elsewhere in this copy (links macOS
/// hands over, links given at start), waking the window.
#[derive(Clone)]
pub struct Mailbox {
    tx: mpsc::Sender<Vec<String>>,
    ctx: std::sync::Arc<std::sync::OnceLock<egui::Context>>,
}

impl Mailbox {
    pub fn send(&self, args: Vec<String>) {
        if self.tx.send(args).is_ok()
            && let Some(ctx) = self.ctx.get()
        {
            ctx.request_repaint();
        }
    }
}

impl Inbox {
    /// Lets the listener wake the window when arguments arrive.
    pub fn attach(&self, ctx: &egui::Context) {
        let _already_set = self.ctx.set(ctx.clone());
    }

    /// Arguments that arrived since the last call. A launch with none still
    /// counts: it means "show me the window".
    pub fn drain(&self) -> Vec<Vec<String>> {
        self.rx.try_iter().collect()
    }

    /// A way to put arguments in this inbox from this copy.
    pub fn mailbox(&self) -> Mailbox {
        Mailbox {
            tx: self.tx.clone(),
            ctx: self.ctx.clone(),
        }
    }

    /// An inbox only this copy sends to, for when the listener couldn't start.
    fn closed() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            rx,
            tx,
            ctx: std::sync::Arc::default(),
        }
    }
}

/// Hands `args` to a running copy, or becomes the running copy.
pub fn claim(data_dir: &Path, args: &[String]) -> Claim {
    let lock = data_dir.join(LOCK_FILE);
    if let Some((port, secret)) = std::fs::read_to_string(&lock)
        .ok()
        .and_then(|text| parse_lock(&text))
        && forward(port, &secret, args).is_ok()
    {
        return Claim::Forwarded;
    }
    match listen(data_dir, &lock) {
        Ok(inbox) => Claim::Primary(inbox),
        Err(e) => {
            // Never refuse to start over this: run without the hand-off.
            tracing::warn!(error = format!("{e:#}"), "single instance off");
            Claim::Primary(Inbox::closed())
        }
    }
}

/// Stops being the running copy, so a copy started now opens its own window
/// instead of handing its arguments to this one, which is about to quit.
pub fn release(data_dir: &Path) {
    let _absent_is_fine = std::fs::remove_file(data_dir.join(LOCK_FILE));
}

/// Makes paths absolute: the running copy has its own working folder.
pub fn absolute_args(args: &[String]) -> Vec<String> {
    args.iter()
        .map(|arg| {
            let path = PathBuf::from(arg);
            if path.exists() {
                std::fs::canonicalize(&path)
                    .map_or_else(|_| arg.clone(), |p| p.to_string_lossy().into_owned())
            } else {
                arg.clone()
            }
        })
        .collect()
}

fn forward(port: u16, secret: &str, args: &[String]) -> std::io::Result<()> {
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let mut stream = TcpStream::connect_timeout(&address, ANSWER_WAIT)?;
    stream.set_read_timeout(Some(ANSWER_WAIT))?;
    stream.write_all(encode(secret, args).as_bytes())?;
    let mut reply = String::new();
    BufReader::new(stream).read_line(&mut reply)?;
    if reply.trim() == ACK {
        Ok(())
    } else {
        // Something else took the port since: start normally.
        Err(std::io::Error::other("no answer from the running copy"))
    }
}

fn listen(data_dir: &Path, lock: &Path) -> anyhow::Result<Inbox> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let port = listener.local_addr()?.port();
    let secret = new_secret();
    std::fs::create_dir_all(data_dir)?;
    std::fs::write(lock, format!("{port} {secret}\n"))?;
    let (tx, rx) = mpsc::channel();
    let inbox_tx = tx.clone();
    let ctx: std::sync::Arc<std::sync::OnceLock<egui::Context>> = std::sync::Arc::default();
    let wake = ctx.clone();
    std::thread::Builder::new()
        .name("single-instance".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                if let Some(args) = receive(&stream, &secret) {
                    tracing::info!(count = args.len(), "arguments from another launch");
                    if tx.send(args).is_err() {
                        break;
                    }
                    if let Some(ctx) = wake.get() {
                        ctx.request_repaint();
                    }
                }
            }
        })?;
    Ok(Inbox {
        rx,
        tx: inbox_tx,
        ctx,
    })
}

fn receive(stream: &TcpStream, secret: &str) -> Option<Vec<String>> {
    stream.set_read_timeout(Some(ANSWER_WAIT)).ok()?;
    let mut text = String::new();
    let mut reader = BufReader::new(stream);
    // The message ends with an empty line.
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).ok()? == 0 || line.trim_end().is_empty() {
            break;
        }
        text.push_str(&line);
        if text.len() > 64 * 1024 {
            return None;
        }
    }
    let args = decode(&text, secret)?;
    let mut writer = stream;
    writer.write_all(format!("{ACK}\n").as_bytes()).ok()?;
    Some(args)
}

/// A secret no other local program can guess, without a crate for randomness:
/// the standard library seeds each `RandomState` from the OS.
fn new_secret() -> String {
    use std::fmt::Write as _;
    use std::hash::{BuildHasher as _, Hasher as _};
    let mut secret = String::with_capacity(32);
    for _ in 0..2 {
        let mut hasher = std::hash::RandomState::new().build_hasher();
        hasher.write_u128(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
        );
        hasher.write_u32(std::process::id());
        let _infallible = write!(secret, "{:016x}", hasher.finish());
    }
    secret
}

/// `port secret` from the lock file.
fn parse_lock(text: &str) -> Option<(u16, String)> {
    let mut parts = text.split_whitespace();
    let port = parts.next()?.parse().ok()?;
    let secret = parts.next()?;
    (parts.next().is_none() && !secret.is_empty()).then(|| (port, secret.to_owned()))
}

/// The secret, then one argument per line, then an empty line. An argument
/// can't hold a line break; one that does is dropped.
fn encode(secret: &str, args: &[String]) -> String {
    let mut text = format!("{secret}\n");
    for arg in args
        .iter()
        .filter(|a| !a.contains(['\n', '\r']) && !a.is_empty())
    {
        text.push_str(arg);
        text.push('\n');
    }
    text.push('\n');
    text
}

/// The arguments, when the secret matches.
fn decode(text: &str, secret: &str) -> Option<Vec<String>> {
    let mut lines = text.lines();
    (lines.next()? == secret).then(|| lines.filter(|l| !l.is_empty()).map(str::to_owned).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_lock_file() {
        assert_eq!(parse_lock("5123 abc\n"), Some((5123, "abc".to_owned())));
        assert_eq!(parse_lock(""), None);
        assert_eq!(parse_lock("notaport abc"), None);
        assert_eq!(parse_lock("5123"), None);
        assert_eq!(parse_lock("5123 abc extra"), None);
    }

    #[test]
    fn passes_arguments_only_with_the_secret() {
        let args = vec![
            "magnet:?xt=urn:btih:abc".to_owned(),
            "/tmp/a b.torrent".to_owned(),
        ];
        let text = encode("s3cret", &args);
        assert_eq!(decode(&text, "s3cret"), Some(args));
        assert_eq!(decode(&text, "guess"), None);
        // No arguments: just bring the window forward.
        assert_eq!(decode(&encode("s3cret", &[]), "s3cret"), Some(vec![]));
        // A line break can't smuggle in a second argument.
        let sneaky = vec!["a\nb".to_owned(), "ok".to_owned()];
        assert_eq!(
            decode(&encode("s", &sneaky), "s"),
            Some(vec!["ok".to_owned()])
        );
    }

    #[test]
    fn a_second_launch_reaches_the_first() {
        let dir = std::env::temp_dir().join(format!("sajilo-instance-{}", std::process::id()));
        let _fresh = std::fs::remove_dir_all(&dir);
        let first = claim(&dir, &[]);
        assert!(
            matches!(first, Claim::Primary(_)),
            "the first launch is the primary"
        );
        let Claim::Primary(inbox) = first else {
            return;
        };
        let args = vec!["magnet:?xt=urn:btih:abc".to_owned()];
        assert!(matches!(claim(&dir, &args), Claim::Forwarded));
        // The listener thread delivers it just after answering.
        assert_eq!(inbox.rx.recv_timeout(ANSWER_WAIT).ok(), Some(args));
        let _cleaned = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn makes_secrets_that_differ() {
        assert_ne!(new_secret(), new_secret());
        assert_eq!(new_secret().len(), 32);
    }
}
