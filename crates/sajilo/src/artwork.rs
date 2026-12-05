//! Artwork kept on disk. Posters, backdrops and stills are downloaded once into
//! the data folder, by a few background threads, and loaded from there on every
//! later start instead of being fetched again each time the app opens.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, mpsc};

use eframe::egui;

/// Downloads at once.
const WORKERS: usize = 4;

struct Cache {
    dir: PathBuf,
    /// Images on disk, by URL.
    ready: Mutex<HashSet<String>>,
    /// Images already looked for on disk or queued to download, by URL.
    seen: Mutex<HashSet<String>>,
    jobs: Mutex<mpsc::Sender<String>>,
}

static CACHE: OnceLock<Cache> = OnceLock::new();

/// Starts the cache in `dir`. Without it, images load straight from the web.
pub fn install(ctx: &egui::Context, dir: PathBuf) {
    if let Err(e) = std::fs::create_dir_all(&dir) {
        tracing::warn!(error = %e, dir = %dir.display(), "artwork cache off");
        return;
    }
    let (tx, rx) = mpsc::channel::<String>();
    let rx = Arc::new(Mutex::new(rx));
    for _ in 0..WORKERS {
        let (rx, ctx) = (Arc::clone(&rx), ctx.clone());
        let spawned = std::thread::Builder::new()
            .name("artwork".to_owned())
            .spawn(move || work(&rx, &ctx));
        if let Err(e) = spawned {
            tracing::warn!(error = %e, "starting an artwork download thread");
        }
    }
    let _already_installed_is_fine = CACHE.set(Cache {
        dir,
        ready: Mutex::default(),
        seen: Mutex::default(),
        jobs: Mutex::new(tx),
    });
}

/// Where to load the image at `url` from: its copy on disk once there is one.
/// Until then `None`, while it downloads in the background.
pub fn uri(url: &str) -> Option<String> {
    let Some(cache) = CACHE.get() else {
        return Some(url.to_owned());
    };
    if !url.starts_with("https://") && !url.starts_with("http://") {
        return Some(url.to_owned());
    }
    let path = path_for(&cache.dir, url);
    let file = || format!("file://{}", path.display());
    if cache.ready.lock().is_ok_and(|r| r.contains(url)) {
        return Some(file());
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
        return Some(file());
    }
    if let Ok(jobs) = cache.jobs.lock() {
        let _stopped_workers_are_fine = jobs.send(url.to_owned());
    }
    None
}

fn work(jobs: &Mutex<mpsc::Receiver<String>>, ctx: &egui::Context) {
    loop {
        let next = match jobs.lock() {
            Ok(rx) => rx.recv(),
            Err(_) => return,
        };
        let Ok(url) = next else {
            return;
        };
        let Some(cache) = CACHE.get() else {
            return;
        };
        match download(&url, &path_for(&cache.dir, &url)) {
            Ok(()) => {
                if let Ok(mut ready) = cache.ready.lock() {
                    ready.insert(url);
                }
                ctx.request_repaint();
            }
            Err(e) => tracing::debug!(%url, error = %e, "downloading artwork"),
        }
    }
}

fn download(url: &str, path: &Path) -> anyhow::Result<()> {
    let response =
        ehttp::fetch_blocking(&ehttp::Request::get(url)).map_err(|e| anyhow::anyhow!("{e}"))?;
    anyhow::ensure!(response.ok, "HTTP {}", response.status);
    anyhow::ensure!(!response.bytes.is_empty(), "empty image");
    // Write beside it, then rename, so a half-written file is never loaded.
    let partial = path.with_extension("part");
    std::fs::write(&partial, &response.bytes)?;
    std::fs::rename(&partial, path)?;
    Ok(())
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
mod tests {
    use super::*;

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
}
