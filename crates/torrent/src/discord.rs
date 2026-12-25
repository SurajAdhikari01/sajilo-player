//! "Watching …" on the viewer's Discord profile, only when they turn it on.
//!
//! Speaks to the Discord app on this computer over its local socket (a named
//! pipe on Windows): frames of a number, a length and JSON. Nothing goes over
//! the network from here.

use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::Duration;

use anyhow::Context as _;
use serde_json::{Value, json};

/// Try again this long after Discord wasn't there, or went away.
const AGAIN: Duration = Duration::from_secs(20);
/// Longest text Discord takes.
const LONGEST: usize = 128;

/// The application's id at Discord, built in with `SAJILO_DISCORD_CLIENT_ID`.
#[must_use]
pub fn app_id() -> Option<&'static str> {
    option_env!("SAJILO_DISCORD_CLIENT_ID").filter(|id| !id.is_empty())
}

/// What to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Activity {
    /// The film or series.
    pub title: String,
    /// The episode, for a series.
    pub episode: Option<String>,
    /// When it began and will end if nobody pauses (unix seconds); `None`
    /// while paused.
    pub span: Option<(u64, u64)>,
}

impl Activity {
    /// Whether both look the same on the profile: a second or two of drift is
    /// no news.
    fn like(&self, other: &Self) -> bool {
        let near = match (self.span, other.span) {
            (Some((a, x)), Some((b, y))) => a.abs_diff(b) <= 3 && x.abs_diff(y) <= 3,
            (None, None) => true,
            _ => false,
        };
        near && self.title == other.title && self.episode == other.episode
    }
}

/// The profile's line, kept up to date by a thread of its own.
#[derive(Default)]
pub struct Presence {
    sender: Option<Sender<Option<Activity>>>,
    shown: Option<Activity>,
}

impl Presence {
    /// Shows `activity`, or nothing. Cheap when nothing changed.
    pub fn show(&mut self, activity: Option<Activity>) {
        let same = match (&self.shown, &activity) {
            (Some(a), Some(b)) => a.like(b),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        let Some(id) = app_id() else {
            return;
        };
        let sender = self.sender.get_or_insert_with(|| {
            let (sender, activities) = channel();
            let started = std::thread::Builder::new()
                .name("discord".to_owned())
                .spawn(move || keep_shown(id, &activities, &connect));
            if let Err(e) = started {
                tracing::warn!(error = %e, "starting Discord presence");
            }
            sender
        });
        self.shown.clone_from(&activity);
        if sender.send(activity).is_err() {
            self.sender = None;
        }
    }
}

trait Socket: Read + Write {}
impl<T: Read + Write> Socket for T {}

/// Sends each activity, again after Discord starts or restarts.
fn keep_shown(
    id: &str,
    activities: &Receiver<Option<Activity>>,
    connect: &dyn Fn(&str) -> anyhow::Result<Box<dyn Socket>>,
) {
    let mut socket: Option<Box<dyn Socket>> = None;
    let mut wanted: Option<Activity> = None;
    let mut sent = true;
    loop {
        // Nothing to send: wait for news. Something unsent: try again later.
        let news = if sent {
            activities
                .recv()
                .map_err(|_| RecvTimeoutError::Disconnected)
        } else {
            activities.recv_timeout(AGAIN)
        };
        match news {
            Ok(activity) => wanted = activity,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        if socket.is_none() {
            // No line to take down when there is no connection.
            if wanted.is_none() {
                sent = true;
                continue;
            }
            match connect(id) {
                Ok(open) => socket = Some(open),
                Err(e) => tracing::debug!(error = format!("{e:#}"), "Discord isn't there"),
            }
        }
        sent = socket
            .as_mut()
            .is_some_and(|s| tell(s.as_mut(), wanted.as_ref()).is_ok());
        if !sent {
            socket = None;
        }
    }
}

/// Opens Discord's socket and says who is calling.
fn connect(id: &str) -> anyhow::Result<Box<dyn Socket>> {
    for path in places() {
        #[cfg(unix)]
        let open = std::os::unix::net::UnixStream::connect(&path).inspect(|s| {
            let _answers_are_only_checked = s.set_read_timeout(Some(Duration::from_secs(5)));
        });
        #[cfg(not(unix))]
        let open = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path);
        if let Ok(mut open) = open {
            greet(&mut open, id)?;
            return Ok(Box::new(open));
        }
    }
    anyhow::bail!("no Discord socket")
}

/// Where Discord may listen: ten numbers in the system's temporary folder, or
/// in the folder of its Flatpak or Snap.
fn places() -> Vec<PathBuf> {
    if cfg!(windows) {
        return (0..10)
            .map(|n| PathBuf::from(format!(r"\\.\pipe\discord-ipc-{n}")))
            .collect();
    }
    let mut dirs: Vec<PathBuf> = ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP"]
        .iter()
        .filter_map(std::env::var_os)
        .map(PathBuf::from)
        .collect();
    dirs.push(PathBuf::from("/tmp"));
    dirs.iter()
        .flat_map(|dir| {
            [
                dir.clone(),
                dir.join("app/com.discordapp.Discord"),
                dir.join("snap.discord"),
            ]
        })
        .flat_map(|dir| (0..10).map(move |n| dir.join(format!("discord-ipc-{n}"))))
        .filter(|path| path.exists())
        .collect()
}

fn greet(socket: &mut dyn Socket, id: &str) -> anyhow::Result<()> {
    write_frame(socket, 0, &json!({"v": 1, "client_id": id}))?;
    let answer = read_frame(socket)?;
    anyhow::ensure!(
        answer.get("evt").and_then(Value::as_str) == Some("READY"),
        "Discord refused: {answer}"
    );
    Ok(())
}

fn tell(socket: &mut dyn Socket, activity: Option<&Activity>) -> anyhow::Result<()> {
    write_frame(socket, 1, &request(activity))?;
    let answer = read_frame(socket)?;
    if answer.get("evt").and_then(Value::as_str) == Some("ERROR") {
        // Asking the same again would fail the same.
        tracing::info!(%answer, "Discord didn't take the activity");
    }
    Ok(())
}

/// The order that sets the profile's line, or clears it.
fn request(activity: Option<&Activity>) -> Value {
    static NONCE: AtomicU64 = AtomicU64::new(1);
    let shown = activity.map(|a| {
        // Type 3 reads "Watching".
        let mut shown = json!({"type": 3, "details": fitted(&a.title)});
        let state = match (&a.episode, a.span) {
            (Some(episode), Some(_)) => Some(fitted(episode)),
            (Some(episode), None) => Some(fitted(&format!("{episode} (paused)"))),
            (None, None) => Some("Paused".to_owned()),
            (None, Some(_)) => None,
        };
        if let Some(state) = state {
            shown["state"] = Value::String(state);
        }
        if let Some((start, end)) = a.span {
            shown["timestamps"] = json!({"start": start, "end": end});
        }
        shown
    });
    json!({
        "cmd": "SET_ACTIVITY",
        "args": {"pid": std::process::id(), "activity": shown},
        "nonce": NONCE.fetch_add(1, Ordering::Relaxed).to_string(),
    })
}

/// `text` in the 2 to 128 characters Discord takes.
fn fitted(text: &str) -> String {
    let mut out: String = text.chars().take(LONGEST).collect();
    while out.chars().count() < 2 {
        out.push(' ');
    }
    out
}

fn write_frame(socket: &mut dyn Socket, kind: u32, body: &Value) -> anyhow::Result<()> {
    let body = body.to_string();
    let mut frame = Vec::with_capacity(body.len() + 8);
    frame.extend(kind.to_le_bytes());
    frame.extend(u32::try_from(body.len())?.to_le_bytes());
    frame.extend(body.as_bytes());
    // In one piece: Windows pipes keep the pieces apart.
    socket.write_all(&frame)?;
    socket.flush()?;
    Ok(())
}

fn read_frame(socket: &mut dyn Socket) -> anyhow::Result<Value> {
    let mut head = [0; 8];
    socket
        .read_exact(&mut head)
        .context("reading from Discord")?;
    let [_, _, _, _, a, b, c, d] = head;
    let length = u32::from_le_bytes([a, b, c, d]);
    anyhow::ensure!(length < 1 << 20, "not Discord");
    let mut body = vec![0; usize::try_from(length)?];
    socket.read_exact(&mut body)?;
    Ok(serde_json::from_slice(&body)?)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::net::UnixStream;

    fn film() -> Activity {
        Activity {
            title: "Sintel".to_owned(),
            episode: None,
            span: Some((100, 988)),
        }
    }

    #[test]
    fn a_little_drift_is_no_news() {
        let drifted = Activity {
            span: Some((102, 990)),
            ..film()
        };
        assert!(film().like(&drifted));
        assert!(!film().like(&Activity {
            span: None,
            ..film()
        }));
        assert!(!film().like(&Activity {
            span: Some((160, 1048)),
            ..film()
        }));
    }

    #[test]
    fn says_what_is_watched_and_when_it_is_paused() {
        let order = request(Some(&film()));
        let shown = &order["args"]["activity"];
        assert_eq!(shown["type"], 3);
        assert_eq!(shown["details"], "Sintel");
        assert_eq!(shown["timestamps"]["end"], 988);
        let paused = Activity {
            title: "M".to_owned(),
            episode: Some("S1 · E2".to_owned()),
            span: None,
        };
        let order = request(Some(&paused));
        let shown = &order["args"]["activity"];
        assert_eq!(shown["details"], "M ");
        assert_eq!(shown["state"], "S1 · E2 (paused)");
        assert!(shown.get("timestamps").is_none());
        assert!(request(None)["args"]["activity"].is_null());
    }

    /// A stand-in for Discord on the other end of the socket.
    #[test]
    fn the_whole_conversation() -> anyhow::Result<()> {
        let (ours, mut theirs) = UnixStream::pair()?;
        let discord = std::thread::spawn(move || -> anyhow::Result<Vec<Value>> {
            let mut heard = vec![read_frame(&mut theirs)?];
            write_frame(&mut theirs, 1, &json!({"evt": "READY"}))?;
            for _ in 0..2 {
                heard.push(read_frame(&mut theirs)?);
                write_frame(&mut theirs, 1, &json!({"cmd": "SET_ACTIVITY"}))?;
            }
            Ok(heard)
        });
        let (sender, activities) = channel();
        sender.send(Some(film()))?;
        sender.send(None)?;
        drop(sender);
        let line = std::sync::Mutex::new(Some(ours));
        keep_shown("42", &activities, &|id| {
            let mut open = line
                .lock()
                .ok()
                .and_then(|mut l| l.take())
                .context("only one line")?;
            greet(&mut open, id)?;
            Ok(Box::new(open))
        });
        let heard = discord
            .join()
            .map_err(|_| anyhow::anyhow!("the stand-in failed"))??;
        assert_eq!(heard[0]["client_id"], "42");
        assert_eq!(heard[1]["args"]["activity"]["details"], "Sintel");
        assert!(heard[2]["args"]["activity"].is_null());
        Ok(())
    }
}
