//! Crash logging and rolling file logs for release and debug builds.
//!
//! Release builds on Windows use `windows_subsystem = "windows"`, so stderr is
//! detached. This module captures panics to `<data_dir>/crash.log` (with
//! secrets redacted) and routes `tracing` output to a rolling
//! `<data_dir>/sajilo.log` capped at ~5 MB.

use std::backtrace::Backtrace;
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use jiff::Timestamp;
use tracing_subscriber::EnvFilter;
#[cfg(debug_assertions)]
use tracing_subscriber::fmt::writer::MakeWriterExt as _;

/// Maximum size of `sajilo.log` before rotating to `sajilo.log.1`.
const MAX_LOG_BYTES: u64 = 5 * 1024 * 1024;
/// Maximum size of `crash.log` before rotating to `crash.log.1`.
const MAX_CRASH_BYTES: u64 = 5 * 1024 * 1024;
/// Maximum number of characters from `crash.log` included in the GitHub issue URL.
const MAX_ISSUE_LOG_CHARS: usize = 900;

static LOG_DIR: OnceLock<PathBuf> = OnceLock::new();

/// Returns the active data/log directory, falling back to the platform default.
#[must_use]
pub fn log_dir() -> PathBuf {
    LOG_DIR
        .get()
        .cloned()
        .unwrap_or_else(crate::default_data_dir)
}

/// Initializes the panic hook and `tracing_subscriber` for `data_dir`.
pub fn init(data_dir: &Path) {
    let _ = LOG_DIR.set(data_dir.to_path_buf());
    if let Err(err) = std::fs::create_dir_all(data_dir) {
        eprintln!(
            "sajilo: couldn't create log directory {}: {err}",
            data_dir.display()
        );
    }
    install_panic_hook(data_dir.to_path_buf());

    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info,librqbit=warn"));
    let log_path = data_dir.join("sajilo.log");
    let rolling = RollingFileMakeWriter::new(log_path, MAX_LOG_BYTES);

    #[cfg(debug_assertions)]
    {
        let writer = rolling.and(io::stderr);
        let _ = tracing_subscriber::fmt()
            .with_env_filter(filter)
            .with_ansi(false)
            .with_writer(writer)
            .try_init();
    }
    #[cfg(not(debug_assertions))]
    {
        let _ = tracing_subscriber::fmt()
            .with_env_filter(filter)
            .with_ansi(false)
            .with_writer(rolling)
            .try_init();
    }
}

/// Opens the log folder in the OS file manager.
pub fn open_log_folder() {
    open_folder(&log_dir());
}

/// Opens `dir` in Finder, Explorer or the desktop's file manager, creating it
/// first so a folder nothing was saved to yet still opens.
pub fn open_folder(dir: &std::path::Path) {
    let _ = std::fs::create_dir_all(dir);
    #[cfg(target_os = "windows")]
    let res = std::process::Command::new("explorer").arg(dir).spawn();
    #[cfg(target_os = "macos")]
    let res = std::process::Command::new("open").arg(dir).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let res = std::process::Command::new("xdg-open").arg(dir).spawn();

    if let Err(err) = res {
        tracing::warn!(error = %err, path = %dir.display(), "couldn't open a folder");
    }
}

/// "Show in Finder", "Show in Explorer" or "Show in Files".
#[must_use]
pub const fn show_in_file_manager() -> &'static str {
    if cfg!(target_os = "macos") {
        "Show in Finder"
    } else if cfg!(windows) {
        "Show in Explorer"
    } else {
        "Show in Files"
    }
}

/// `path` with the home folder shortened to `~`.
#[must_use]
pub fn short_path(path: &std::path::Path) -> String {
    let home = torrent::library::home_dir();
    path.strip_prefix(&home).map_or_else(
        |_| path.display().to_string(),
        |rest| format!("~{}{}", std::path::MAIN_SEPARATOR, rest.display()),
    )
}

/// Builds a pre-filled GitHub new-issue URL for reporting a crash.
#[must_use]
pub fn crash_report_url() -> String {
    let version = env!("CARGO_PKG_VERSION");
    let os = std::env::consts::OS;
    let arch = std::env::consts::ARCH;
    let title = format!("Crash report: Sajilo v{version} ({os}/{arch})");

    let tail = read_crash_tail(&log_dir().join("crash.log"), MAX_ISSUE_LOG_CHARS);
    let body = tail.map_or_else(
        || {
            format!(
                "Sajilo version: v{version} ({os}/{arch})\n\n\
                 What were you doing when Sajilo crashed?\n\n\n\
                 (Please attach `crash.log` or `sajilo.log` from Settings -> Advanced -> Open log folder.)"
            )
        },
        |excerpt| {
            format!(
                "Sajilo version: v{version} ({os}/{arch})\n\n\
                 What were you doing when Sajilo crashed?\n\n\n\
                 Recent crash.log excerpt:\n```\n{excerpt}\n```\n\
                 (Please also attach `sajilo.log` or the full `crash.log` from Settings -> Advanced -> Open log folder if helpful.)"
            )
        },
    );

    format!(
        "https://github.com/SurajAdhikari01/sajilo-player/issues/new?title={}&body={}",
        percent_encode(&title),
        percent_encode(&body),
    )
}

fn install_panic_hook(data_dir: PathBuf) {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let report = format_panic_report(info);
        let crash_path = data_dir.join("crash.log");
        if let Err(err) = append_capped(&crash_path, MAX_CRASH_BYTES, report.as_bytes()) {
            eprintln!("sajilo: couldn't write {}: {err}", crash_path.display());
        }
        previous(info);
    }));
}

fn format_panic_report(info: &std::panic::PanicHookInfo<'_>) -> String {
    let ts = Timestamp::now().to_string();
    let payload = info
        .payload()
        .downcast_ref::<&str>()
        .map(|s| (*s).to_owned())
        .or_else(|| info.payload().downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "Box<dyn Any>".to_owned());
    let location = info.location().map_or_else(
        || "unknown location".to_owned(),
        |loc| format!("{}:{}:{}", loc.file(), loc.line(), loc.column()),
    );
    let backtrace = Backtrace::force_capture();
    let raw = format!(
        "=== Sajilo crash at {ts} (v{}, {}/{}) ===\n\
         Location: {location}\n\
         Message: {payload}\n\
         Backtrace:\n{backtrace}\n\n",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH,
    );
    sanitize_secrets(&raw)
}

/// Redacts common API keys, tokens, bearer/header credentials, and URL
/// `user:pass@` credentials from crash and runtime logs.
#[must_use]
pub fn sanitize_secrets(input: &str) -> String {
    let mut out = redact_url_credentials(input);
    for prefix in [
        "api_key=",
        "\"api_key\":\"",
        "apikey=",
        "authKey=",
        "auth_key=",
        "token=",
        "access_token=",
        "password=",
        "X-Emby-Token=",
        "X-Emby-Token: ",
        "X-Plex-Token=",
        "X-Plex-Token: ",
        "Token=\"",
        "Authorization: Bearer ",
        "Authorization: Basic ",
        "Authorization: MediaBrowser ",
        "Bearer ",
        // Add-on addresses hold debrid keys in their path.
        "realdebrid=",
        "alldebrid=",
        "premiumize=",
        "debridlink=",
        "torbox=",
        "offcloud=",
        "putio=",
    ] {
        out = redact_after_prefix(&out, prefix);
    }
    out
}

fn redact_url_credentials(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut cursor = 0;
    while cursor < input.len() {
        let rest = &input[cursor..];
        let next_scheme = rest
            .find("https://")
            .map(|i| (i, 8))
            .into_iter()
            .chain(rest.find("http://").map(|i| (i, 7)))
            .min_by_key(|(i, _)| *i);
        let Some((rel, scheme_len)) = next_scheme else {
            out.push_str(rest);
            break;
        };
        let auth_start = cursor + rel + scheme_len;
        out.push_str(&input[cursor..auth_start]);

        let after_scheme = &input[auth_start..];
        let authority_end = after_scheme
            .find(|c: char| c.is_whitespace() || matches!(c, '/' | '?' | '#' | '"' | '\'' | ')'))
            .unwrap_or(after_scheme.len());
        let authority = &after_scheme[..authority_end];
        if let Some(at_pos) = authority.find('@')
            && authority[..at_pos].contains(':')
        {
            out.push_str("[REDACTED]@");
            out.push_str(&authority[at_pos + 1..]);
            cursor = auth_start + authority_end;
            continue;
        }
        cursor = auth_start;
    }
    out
}

fn redact_after_prefix(input: &str, prefix: &str) -> String {
    let lower_input = input.to_ascii_lowercase();
    let lower_prefix = prefix.to_ascii_lowercase();
    let mut result = String::with_capacity(input.len());
    let mut cursor = 0;

    while let Some(rel) = lower_input[cursor..].find(&lower_prefix) {
        let start = cursor + rel;
        let val_start = start + prefix.len();
        result.push_str(&input[cursor..val_start]);

        let rest = &input[val_start..];
        let val_len = rest
            .find(|c: char| {
                c.is_whitespace() || matches!(c, '&' | '"' | '\'' | ',' | ';' | ')' | ']')
            })
            .unwrap_or(rest.len());
        if val_len > 0 {
            result.push_str("[REDACTED]");
        }
        cursor = val_start + val_len;
    }
    result.push_str(&input[cursor..]);
    result
}

fn read_crash_tail(path: &Path, max_chars: usize) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let sanitized = sanitize_secrets(trimmed);
    let total = sanitized.chars().count();
    if total <= max_chars {
        Some(sanitized)
    } else {
        let skip = total - max_chars;
        let tail: String = sanitized.chars().skip(skip).collect();
        Some(format!("...\n{tail}"))
    }
}

fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(char::from(byte));
            }
            b' ' => out.push_str("%20"),
            _ => {
                use std::fmt::Write as _;
                let _ = write!(out, "%{byte:02X}");
            }
        }
    }
    out
}

fn append_capped(path: &Path, max_bytes: u64, data: &[u8]) -> io::Result<()> {
    rotate_if_needed(path, max_bytes, data.len() as u64)?;
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    file.write_all(data)?;
    file.flush()
}

fn rotate_if_needed(path: &Path, max_bytes: u64, incoming: u64) -> io::Result<()> {
    let current = std::fs::metadata(path).map_or(0, |m| m.len());
    if current > 0 && current.saturating_add(incoming) > max_bytes {
        let backup = backup_path(path);
        if backup.exists() {
            let _ = std::fs::remove_file(&backup);
        }
        std::fs::rename(path, &backup)?;
    }
    Ok(())
}

fn backup_path(path: &Path) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(".1");
    PathBuf::from(os)
}

/// Thread-safe rolling file writer for `tracing_subscriber`.
struct RollingFileMakeWriter {
    state: Mutex<RollingState>,
}

struct RollingState {
    path: PathBuf,
    max_bytes: u64,
    written: u64,
    file: Option<File>,
}

impl RollingFileMakeWriter {
    fn new(path: PathBuf, max_bytes: u64) -> Self {
        let existing_len = std::fs::metadata(&path).map_or(0, |m| m.len());
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .ok();
        Self {
            state: Mutex::new(RollingState {
                path,
                max_bytes,
                written: existing_len,
                file,
            }),
        }
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for RollingFileMakeWriter {
    type Writer = RollingGuard<'a>;

    fn make_writer(&'a self) -> Self::Writer {
        RollingGuard {
            writer: self,
            buf: Vec::new(),
        }
    }
}

struct RollingGuard<'a> {
    writer: &'a RollingFileMakeWriter,
    buf: Vec<u8>,
}

impl Write for RollingGuard<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.buf.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for RollingGuard<'_> {
    fn drop(&mut self) {
        if self.buf.is_empty() {
            return;
        }
        let Ok(mut state) = self.writer.state.lock() else {
            return;
        };
        let sanitized = sanitize_secrets(&String::from_utf8_lossy(&self.buf));
        let bytes = sanitized.as_bytes();
        if state.written > 0 && state.written.saturating_add(bytes.len() as u64) > state.max_bytes {
            state.file = None;
            let backup = backup_path(&state.path);
            if backup.exists() {
                let _ = std::fs::remove_file(&backup);
            }
            if std::fs::rename(&state.path, &backup).is_ok() {
                state.written = 0;
            }
        }
        if state.file.is_none() {
            state.file = OpenOptions::new()
                .create(true)
                .append(true)
                .open(&state.path)
                .ok();
        }
        if let Some(file) = state.file.as_mut()
            && file.write_all(bytes).is_ok()
        {
            state.written = state.written.saturating_add(bytes.len() as u64);
        }
    }
}

#[cfg(test)]
#[expect(clippy::expect_used, reason = "test setup and file I/O assertions")]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!("sajilo-log-test-{name}-{nanos}"));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn sanitize_secrets_redacts_tokens_and_keys() {
        let raw = "GET https://api.themoviedb.org/3/movie/1?api_key=abc123def&language=en\n\
                   Authorization: Bearer super_secret_jwt.token.here\n\
                   Authorization: Basic dXNlcjpwYXNz\n\
                   X-Emby-Token: emby_tok_42 X-Plex-Token=plex_tok_99\n\
                   https://alice:s3cr3tPass@nas.local:5006/media/Movie.mkv\n\
                   authKey=stremio_key_999 token=rd_tok";
        let cleaned = sanitize_secrets(raw);
        assert!(!cleaned.contains("abc123def"));
        assert!(!cleaned.contains("super_secret_jwt"));
        assert!(!cleaned.contains("dXNlcjpwYXNz"));
        assert!(!cleaned.contains("emby_tok_42"));
        assert!(!cleaned.contains("plex_tok_99"));
        assert!(!cleaned.contains("s3cr3tPass"));
        assert!(!cleaned.contains("alice:"));
        assert!(!cleaned.contains("stremio_key_999"));
        assert!(!cleaned.contains("rd_tok"));
        assert!(cleaned.contains("api_key=[REDACTED]&language=en"));
        assert!(cleaned.contains("Bearer [REDACTED]"));
        assert!(cleaned.contains("X-Emby-Token: [REDACTED]"));
        assert!(cleaned.contains("X-Plex-Token=[REDACTED]"));
        assert!(cleaned.contains("https://[REDACTED]@nas.local:5006/media/Movie.mkv"));
        assert!(cleaned.contains("authKey=[REDACTED]"));
        assert!(cleaned.contains("token=[REDACTED]"));
    }

    #[test]
    fn sanitize_secrets_hides_debrid_keys_in_addon_addresses() {
        let raw = "https://addon.example/sort=size|realdebrid=ABC123KEY/manifest.json failed";
        let cleaned = sanitize_secrets(raw);
        assert!(!cleaned.contains("ABC123KEY"), "{cleaned}");
        assert!(cleaned.contains("addon.example"));
    }

    #[test]
    fn sanitize_secrets_redacts_json_api_keys() {
        let cleaned = sanitize_secrets(r#"{"q":["Hi"],"api_key":"lt_secret_1","target":"es"}"#);
        assert!(!cleaned.contains("lt_secret_1"));
        assert!(cleaned.contains("\"target\":\"es\""));
    }

    #[test]
    fn rolling_writer_rotates_at_cap() {
        use tracing_subscriber::fmt::MakeWriter as _;

        let dir = temp_dir("roll");
        let log_path = dir.join("sajilo.log");
        let writer = RollingFileMakeWriter::new(log_path.clone(), 32);

        {
            let mut w = writer.make_writer();
            w.write_all(b"01234567890123456789\n").expect("write 1");
        }
        {
            let mut w = writer.make_writer();
            w.write_all(b"abcdefghijklmnopqrst\n").expect("write 2");
        }

        let backup = dir.join("sajilo.log.1");
        assert!(backup.exists(), "expected rotated backup file");
        assert_eq!(
            std::fs::read_to_string(&backup).expect("read backup"),
            "01234567890123456789\n"
        );
        assert_eq!(
            std::fs::read_to_string(&log_path).expect("read active"),
            "abcdefghijklmnopqrst\n"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn crash_report_url_is_well_formed() {
        let url = crash_report_url();
        assert!(
            url.starts_with("https://github.com/SurajAdhikari01/sajilo-player/issues/new?title=")
        );
        assert!(url.contains("&body="));
        assert!(!url.contains(' '));
    }
}
