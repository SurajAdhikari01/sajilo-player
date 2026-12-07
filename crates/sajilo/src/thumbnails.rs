//! Preview frames for the seek bar, grabbed with ffmpeg from the local stream.
//!
//! Frames are cached per 5-second bucket. One grab runs at a time on a background
//! thread; hovering elsewhere simply asks for the next bucket when it finishes.

use std::collections::{HashMap, HashSet};
use std::hash::{Hash as _, Hasher as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

/// Seconds of video that share one preview frame.
const BUCKET_SECS: f64 = 5.0;

type Key = (u64, u32);

#[derive(Default)]
struct State {
    ready: HashMap<Key, PathBuf>,
    failed: HashSet<Key>,
    busy: bool,
}

pub struct Thumbnailer {
    ffmpeg: Option<PathBuf>,
    dir: PathBuf,
    state: Arc<Mutex<State>>,
}

impl Thumbnailer {
    pub fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("sajilo-thumbs-{}", std::process::id()));
        let _exists_is_fine = std::fs::create_dir_all(&dir);
        Self {
            ffmpeg: find_ffmpeg(),
            dir,
            state: Arc::default(),
        }
    }

    /// The preview for `secs` into `url`. When that one isn't ready, starts
    /// grabbing it (when idle), asks egui to repaint once it exists, and
    /// meanwhile gives the nearest one already grabbed, so the preview never
    /// goes blank while the pointer moves.
    pub fn request(&self, url: &str, secs: f64, ctx: &eframe::egui::Context) -> Option<PathBuf> {
        let ffmpeg = self.ffmpeg.clone()?;
        let key = key(url, secs);
        let mut state = self.state.lock().ok()?;
        if let Some(path) = state.ready.get(&key) {
            return Some(path.clone());
        }
        let nearest =
            nearest(state.ready.keys().copied(), key).and_then(|k| state.ready.get(&k).cloned());
        if state.busy || state.failed.contains(&key) {
            return nearest;
        }
        state.busy = true;
        drop(state);

        let (url, out) = (
            url.to_owned(),
            self.dir.join(format!("{:x}-{}.jpg", key.0, key.1)),
        );
        let (shared, ctx) = (self.state.clone(), ctx.clone());
        let at = f64::mul_add(f64::from(key.1), BUCKET_SECS, BUCKET_SECS / 2.0);
        std::thread::spawn(move || {
            let ok = grab(&ffmpeg, &url, at, &out);
            if let Ok(mut state) = shared.lock() {
                state.busy = false;
                if ok {
                    state.ready.insert(key, out);
                } else {
                    state.failed.insert(key);
                }
            }
            ctx.request_repaint();
        });
        nearest
    }
}

/// Buckets within this many of the wanted one stand in for it while it loads.
const NEAREST_BUCKETS: u32 = 6;

/// The ready bucket of the same video closest to `want`, if one is near.
fn nearest(ready: impl Iterator<Item = Key>, want: Key) -> Option<Key> {
    ready
        .filter(|k| k.0 == want.0 && k.1.abs_diff(want.1) <= NEAREST_BUCKETS)
        .min_by_key(|k| k.1.abs_diff(want.1))
}

impl Drop for Thumbnailer {
    fn drop(&mut self) {
        let _cleanup_is_best_effort = std::fs::remove_dir_all(&self.dir);
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "bucket index of a non-negative time"
)]
fn key(url: &str, secs: f64) -> Key {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    url.hash(&mut hasher);
    (
        hasher.finish(),
        (secs.max(0.0) / BUCKET_SECS).floor() as u32,
    )
}

/// Seeks to the keyframe before `at` and writes it as one small JPEG. Only
/// keyframes are decoded, never the frames between one and `at`, and only a
/// little of the file is probed, which keeps a grab to a fraction of a second.
fn grab(ffmpeg: &Path, url: &str, at: f64, out: &Path) -> bool {
    Command::new(ffmpeg)
        .args([
            "-nostdin",
            "-loglevel",
            "error",
            "-probesize",
            "2M",
            "-analyzeduration",
            "0",
            "-skip_frame",
            "nokey",
            "-noaccurate_seek",
            "-ss",
            &format!("{at:.1}"),
            "-an",
            "-sn",
            "-dn",
            "-i",
            url,
        ])
        .args(["-frames:v", "1", "-vf", "scale=320:-2", "-q:v", "5", "-y"])
        .arg(out)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
        && out.exists()
}

fn find_ffmpeg() -> Option<PathBuf> {
    [
        "/opt/homebrew/bin/ffmpeg",
        "/usr/local/bin/ffmpeg",
        "/usr/bin/ffmpeg",
    ]
    .iter()
    .map(PathBuf::from)
    .find(|p| p.is_file())
    .or_else(|| {
        std::env::var_os("PATH").and_then(|paths| {
            std::env::split_paths(&paths)
                .map(|d| d.join(format!("ffmpeg{}", std::env::consts::EXE_SUFFIX)))
                .find(|p| p.is_file())
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stands_in_with_the_nearest_ready_frame_of_the_same_video() {
        let ready = [(1, 10), (1, 14), (2, 12), (1, 40)];
        assert_eq!(nearest(ready.into_iter(), (1, 12)), Some((1, 10)));
        assert_eq!(nearest(ready.into_iter(), (1, 13)), Some((1, 14)));
        assert_eq!(nearest(ready.into_iter(), (1, 25)), None);
        assert_eq!(nearest(ready.into_iter(), (3, 12)), None);
    }

    #[test]
    fn buckets_group_nearby_times() {
        assert_eq!(key("a", 0.0), key("a", 4.9));
        assert_ne!(key("a", 4.9), key("a", 5.1));
        assert_ne!(key("a", 1.0), key("b", 1.0));
        assert_eq!(key("a", -3.0).1, 0);
    }
}
