//! Artwork kept on disk. Posters, backdrops and stills are downloaded once into
//! the data folder, on a bounded Tokio semaphore, and loaded from there on every
//! later start instead of being fetched again each time the app opens.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use eframe::egui;
use tokio::sync::Semaphore;

/// Downloads at once.
const WORKERS: usize = 4;

struct Cache {
    dir: PathBuf,
    ctx: egui::Context,
    runtime: tokio::runtime::Handle,
    client: reqwest::Client,
    permits: Arc<Semaphore>,
    /// Images on disk, by URL.
    ready: Mutex<HashSet<String>>,
    /// Images already looked for on disk or queued to download, by URL.
    seen: Mutex<HashSet<String>>,
    /// Images that failed to cache on disk; fall back to loading the remote URL directly.
    failed: Mutex<HashSet<String>>,
}

static CACHE: OnceLock<Cache> = OnceLock::new();

/// Formats a local filesystem path as a `file://` URI that `egui_extras`'s
/// file loader can read on both Unix (`file:///...`), Windows drive paths
/// (`file:///C:/...`), and Windows UNC paths (`file://server/share/...`).
#[must_use]
pub fn file_uri(path: &Path) -> String {
    file_uri_from_str(&path.to_string_lossy())
}

fn file_uri_from_str(path: &str) -> String {
    let normalized = path.replace('\\', "/");
    if normalized.starts_with("//") {
        // UNC path (`\\server\share\...` -> `//server/share/...` -> `file://server/share/...`).
        format!("file:{normalized}")
    } else if normalized.starts_with('/') {
        // Unix absolute path (`/Users/...` -> `file:///Users/...`).
        format!("file://{normalized}")
    } else {
        // Windows drive path (`C:/Users/...` -> `file:///C:/Users/...`).
        // `egui_extras::FileLoader` strips `file://` then requires a leading `/` before
        // drive letters; otherwise it treats the path as a `\\host\share` UNC path.
        format!("file:///{normalized}")
    }
}

/// Starts the cache in `dir`. Without it, images load straight from the web.
pub fn install(ctx: &egui::Context, dir: PathBuf, runtime: tokio::runtime::Handle) {
    if let Err(e) = std::fs::create_dir_all(&dir) {
        tracing::warn!(error = %e, dir = %dir.display(), "artwork cache off");
        return;
    }
    let client = match reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .user_agent(concat!("Sajilo/", env!("CARGO_PKG_VERSION")))
        .build()
    {
        Ok(client) => client,
        Err(e) => {
            tracing::warn!(error = %e, "artwork HTTP client unavailable; caching off");
            return;
        }
    };
    let _already_installed_is_fine = CACHE.set(Cache {
        dir,
        ctx: ctx.clone(),
        runtime,
        client,
        permits: Arc::new(Semaphore::new(WORKERS)),
        ready: Mutex::default(),
        seen: Mutex::default(),
        failed: Mutex::default(),
    });
}

/// Where to load the image at `url` from: its copy on disk once there is one.
/// Until then `None`, while it downloads in the background. If caching fails,
/// falls back to returning `url` so `egui_extras` can load it directly.
pub fn uri(url: &str) -> Option<String> {
    let Some(cache) = CACHE.get() else {
        return Some(url.to_owned());
    };
    if !url.starts_with("https://") && !url.starts_with("http://") {
        return Some(url.to_owned());
    }
    let path = path_for(&cache.dir, url);
    if cache.ready.lock().is_ok_and(|r| r.contains(url)) {
        return Some(file_uri(&path));
    }
    if cache.failed.lock().is_ok_and(|f| f.contains(url)) {
        return Some(url.to_owned());
    }
    let first_time = cache
        .seen
        .lock()
        .is_ok_and(|mut s| s.insert(url.to_owned()));
    if !first_time {
        return None;
    }
    if path.is_file() {
        if let Ok(mut ready) = cache.ready.lock() {
            ready.insert(url.to_owned());
        }
        return Some(file_uri(&path));
    }
    let url_owned = url.to_owned();
    cache.runtime.spawn(async move {
        download_and_store(url_owned, path).await;
    });
    None
}

async fn download_and_store(url: String, path: PathBuf) {
    let Some(cache) = CACHE.get() else {
        return;
    };
    let Ok(_permit) = cache.permits.acquire().await else {
        return;
    };
    match download(&cache.client, &url, &path).await {
        Ok(()) => {
            if let Ok(mut ready) = cache.ready.lock() {
                ready.insert(url);
            }
        }
        Err(e) => {
            tracing::warn!(%url, error = %e, "downloading artwork");
            if let Ok(mut seen) = cache.seen.lock() {
                seen.remove(&url);
            }
            if let Ok(mut failed) = cache.failed.lock() {
                failed.insert(url);
            }
        }
    }
    cache.ctx.request_repaint();
}

async fn download(client: &reqwest::Client, url: &str, path: &Path) -> anyhow::Result<()> {
    let response = client.get(url).send().await?;
    let status = response.status();
    anyhow::ensure!(status.is_success(), "HTTP {status}");
    let bytes = response.bytes().await?;
    anyhow::ensure!(!bytes.is_empty(), "empty image");
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || write_atomic(&path, &bytes)).await??;
    Ok(())
}

/// Writes `bytes` to a `.part` file beside `path` and renames it into place,
/// removing any pre-existing target so `rename` succeeds on Windows.
fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let partial = path.with_extension("part");
    std::fs::write(&partial, bytes)?;
    if path.exists() {
        let _ = std::fs::remove_file(path);
    }
    match std::fs::rename(&partial, path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
            std::fs::remove_file(path)?;
            std::fs::rename(&partial, path)
        }
        Err(err) => Err(err),
    }
}

/// The cache file for `url`: a hash of it, keeping the image's extension.
fn path_for(dir: &Path, url: &str) -> PathBuf {
    let ext = url
        .rsplit_once('.')
        .map(|(_, e)| e)
        .filter(|e| matches!(*e, "jpg" | "jpeg" | "png" | "webp"))
        .unwrap_or("img");
    dir.join(format!("{:016x}.{ext}", fnv1a(url)))
}

/// FNV-1a: a stable hash, so the same URL maps to the same file across versions.
fn fnv1a(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

#[cfg(test)]
#[expect(clippy::expect_used, reason = "test setup and file I/O assertions")]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn cache_files_are_stable_and_keep_the_extension() {
        let dir = Path::new("/cache");
        let poster = "https://image.tmdb.org/t/p/w342/abc.jpg";
        assert_eq!(path_for(dir, poster), path_for(dir, poster));
        assert_eq!(
            path_for(dir, poster).extension().and_then(|e| e.to_str()),
            Some("jpg")
        );
        assert_ne!(
            path_for(dir, poster),
            path_for(dir, "https://image.tmdb.org/t/p/w342/abd.jpg")
        );
        assert_eq!(
            path_for(dir, "https://example.com/poster?size=big")
                .extension()
                .and_then(|e| e.to_str()),
            Some("img")
        );
        assert_eq!(fnv1a(""), 0xcbf2_9ce4_8422_2325);
    }

    #[test]
    fn file_uri_handles_unix_and_windows_paths() {
        assert_eq!(
            file_uri_from_str("/Users/alice/Library/Application Support/Sajilo/artwork/abc.webp"),
            "file:///Users/alice/Library/Application Support/Sajilo/artwork/abc.webp"
        );
        // Must have three slashes before a Windows drive letter (`file:///C:/...`),
        // because egui_extras strips `file://` and treats paths without a leading `/`
        // as `\\host\share` UNC network paths.
        assert_eq!(
            file_uri_from_str(r"C:\Users\alice\AppData\Roaming\Sajilo\artwork\abc.webp"),
            "file:///C:/Users/alice/AppData/Roaming/Sajilo/artwork/abc.webp"
        );
        assert_eq!(
            file_uri_from_str(r"\\nas\media\poster.jpg"),
            "file://nas/media/poster.jpg"
        );
    }

    #[test]
    fn write_atomic_overwrites_existing_target() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!("sajilo-artwork-test-{nanos}"));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let target = dir.join("poster.webp");

        write_atomic(&target, b"first").expect("write first");
        write_atomic(&target, b"second").expect("overwrite second");
        assert_eq!(std::fs::read(&target).expect("read target"), b"second");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
