//! Running ffmpeg for devices.
//!
//! Each viewer has at most one conversion: starting another video, or jumping
//! somewhere not converted yet, replaces it, so two phones never fight over
//! one. A conversion nobody has fetched from for a while stops, and the
//! oldest stops when too many run. Conversions live under a random id, which
//! is the only thing their files' addresses carry.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::{Context as _, anyhow};
use serde::Serialize;

use super::media::{self, Caps, Encoder, MediaItem, Probe, Track, VideoPlan};

/// At most this many conversions run at once; the least recently used stops.
const MAX_JOBS: usize = 8;

/// A conversion nobody has fetched from for this long stops.
pub const IDLE_AFTER: Duration = Duration::from_secs(90);

/// A running conversion.
struct Job {
    /// Whose it is (a session id).
    viewer: String,
    /// Which video.
    item_key: String,
    /// Where in the video it was asked to start, in seconds.
    asked_secs: f64,
    /// Where it did: at the whole picture before that, when copying.
    start_secs: f64,
    /// Where ffmpeg was told to start, which is what subtitle times count from.
    subtitle_secs: f64,
    /// The choices it was started with.
    caps: Caps,
    audio: Option<usize>,
    dir: PathBuf,
    /// ffmpeg; killed when the job is dropped.
    child: tokio::process::Child,
    last_used: Instant,
}

impl Drop for Job {
    fn drop(&mut self) {
        let _best_effort = std::fs::remove_dir_all(&self.dir);
    }
}

/// What a device asks for when it starts a video.
#[derive(Debug, Clone, Copy, Default, PartialEq, serde::Deserialize)]
#[serde(default)]
pub struct Request {
    /// Seconds into the video.
    pub at: f64,
    /// What it can play.
    #[serde(flatten)]
    pub caps: Caps,
    /// The sound track, or the file's default.
    pub audio: Option<usize>,
}

/// Where a device's player should load from.
#[derive(Debug, Clone, Serialize)]
pub struct Started {
    /// The conversion's id: its files are under `/hls/{job}/`.
    pub job: String,
    /// Seconds into the video that the playlist's 0 stands for.
    pub offset_secs: f64,
    /// Seconds into the video that the subtitle files' 0 stands for.
    pub subtitle_offset_secs: f64,
    /// The video's length, when known.
    pub duration_secs: f64,
    /// Sound tracks to choose from.
    pub audio: Vec<Track>,
    /// The sound track playing.
    pub audio_index: Option<usize>,
    /// Subtitle tracks, each at `/hls/{job}/sub{index}.vtt`.
    pub subtitles: Vec<Track>,
    /// The picture is being converted, not copied: it may take a moment.
    pub converting: bool,
}

/// How far past a whole picture to start copying: ffmpeg goes back a little
/// from the time it is given, and would land on the one before.
const PAST_KEYFRAME: f64 = 0.2;

/// How a conversion is doing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobState {
    /// ffmpeg is running (or finished well).
    Running,
    /// ffmpeg stopped with an error; the last lines it wrote.
    Failed(String),
    /// No such conversion.
    Gone,
}

/// Every conversion.
pub struct HlsJobs {
    root: PathBuf,
    jobs: Mutex<HashMap<String, Job>>,
    probes: Mutex<HashMap<String, Probe>>,
    encoder: tokio::sync::OnceCell<Encoder>,
}

impl HlsJobs {
    /// Conversions are written under `root`, which is emptied first.
    #[must_use]
    pub fn new(root: PathBuf) -> Self {
        let _leftovers = std::fs::remove_dir_all(&root);
        Self {
            root,
            jobs: Mutex::new(HashMap::new()),
            probes: Mutex::new(HashMap::new()),
            encoder: tokio::sync::OnceCell::new(),
        }
    }

    /// Starts converting `item` for `viewer` as `request` asks, or keeps the
    /// conversion already doing exactly that.
    ///
    /// # Errors
    /// Fails when ffmpeg or ffprobe is missing, or can't read the video.
    pub async fn start(
        &self,
        viewer: &str,
        item: &MediaItem,
        request: Request,
    ) -> anyhow::Result<Started> {
        let probe = self.probe(item).await?;
        let at = request.at.max(0.0);
        let audio = request
            .audio
            .filter(|i| probe.audio.iter().any(|t| t.index == *i))
            .or_else(|| (!probe.audio.is_empty()).then(|| probe.default_audio()));
        let plan = media::video_plan(&probe, request.caps);
        let started = |job: String, (offset_secs, subtitle_offset_secs): (f64, f64)| Started {
            job,
            offset_secs,
            subtitle_offset_secs,
            duration_secs: probe.duration_secs,
            audio: probe.audio.clone(),
            audio_index: audio,
            // Only those written alongside: another could be picked, but never came.
            subtitles: probe
                .subtitles
                .iter()
                .take(media::MAX_SUBTITLES)
                .cloned()
                .collect(),
            converting: matches!(plan, VideoPlan::Encode { .. }),
        };
        if let Some((id, starts)) = self.reusable(viewer, &item.key, at, request.caps, audio) {
            return Ok(started(id, starts));
        }
        // A copy can only start with a whole picture. Without this the picture
        // came from up to ten seconds before the sound, and the place shown was
        // wrong by as much.
        let keyframe = match plan {
            VideoPlan::Copy { .. } if at > 0.5 => keyframe_before(item, at).await,
            _ => None,
        };
        let (start_secs, from) = keyframe.map_or((at, at), |k| (k, k + PAST_KEYFRAME));
        let ffmpeg = crate::tools::find("ffmpeg").context(
            "ffmpeg isn't installed, so videos can't be prepared for phones. \
             On a Mac: brew install ffmpeg",
        )?;
        let encoder = *self
            .encoder
            .get_or_init(|| pick_encoder(ffmpeg.clone()))
            .await;
        let id = crate::torznab_server::new_api_key();
        let dir = self.root.join(&id);
        std::fs::create_dir_all(&dir).context("making a folder for the phone video")?;
        let log = std::fs::File::create(dir.join("ffmpeg.log")).context("ffmpeg log")?;
        let subtitles: Vec<usize> = probe
            .subtitles
            .iter()
            .take(media::MAX_SUBTITLES)
            .map(|t| t.index)
            .collect();
        let job = media::Job {
            input: &item.source,
            plan,
            encoder,
            audio,
            subtitles: &subtitles,
        };
        let child = tokio::process::Command::from(crate::tools::quiet(&ffmpeg))
            .args(media::ffmpeg_args(&job, from, &dir))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::from(log))
            .kill_on_drop(true)
            .spawn()
            .context("starting ffmpeg")?;
        tracing::info!(
            item = item.key,
            at,
            start_secs,
            plan = ?plan,
            encoder = ?encoder,
            "preparing a video for a device"
        );
        self.insert(
            Job {
                viewer: viewer.to_owned(),
                item_key: item.key.clone(),
                asked_secs: at,
                start_secs,
                subtitle_secs: from,
                caps: request.caps,
                audio,
                dir,
                child,
                last_used: Instant::now(),
            },
            &id,
        )?;
        Ok(started(id, (start_secs, from)))
    }

    /// `viewer`'s conversion of `key` if it already does what's asked.
    #[expect(
        clippy::significant_drop_tightening,
        reason = "the job is found and updated under one lock"
    )]
    fn reusable(
        &self,
        viewer: &str,
        key: &str,
        at: f64,
        caps: Caps,
        audio: Option<usize>,
    ) -> Option<(String, (f64, f64))> {
        let mut jobs = self.jobs.lock().ok()?;
        let (id, job) = jobs.iter_mut().find(|(_, j)| {
            j.viewer == viewer
                && j.item_key == key
                && (j.asked_secs - at).abs() < 1.0
                && j.caps == caps
                && j.audio == audio
        })?;
        job.last_used = Instant::now();
        Some((id.clone(), (job.start_secs, job.subtitle_secs)))
    }

    /// Adds `job` as `id`, replacing the viewer's other conversion and the
    /// oldest ones past [`MAX_JOBS`].
    fn insert(&self, job: Job, id: &str) -> anyhow::Result<()> {
        let mut jobs = self.jobs.lock().map_err(|_| anyhow!("HLS jobs lock"))?;
        jobs.retain(|_, j| j.viewer != job.viewer);
        while jobs.len() >= MAX_JOBS {
            let Some(oldest) = jobs
                .iter()
                .min_by_key(|(_, j)| j.last_used)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            jobs.remove(&oldest);
        }
        jobs.insert(id.to_owned(), job);
        drop(jobs);
        Ok(())
    }

    /// The path of file `name` of conversion `job`, marking it in use.
    #[must_use]
    pub fn file(&self, job: &str, name: &str) -> Option<PathBuf> {
        if !media::is_hls_file(name) {
            return None;
        }
        let mut jobs = self.jobs.lock().ok()?;
        let found = jobs.get_mut(job)?;
        found.last_used = Instant::now();
        let path = found.dir.join(name);
        drop(jobs);
        Some(path)
    }

    /// How conversion `job` is doing.
    #[must_use]
    pub fn state(&self, job: &str) -> JobState {
        let Ok(mut jobs) = self.jobs.lock() else {
            return JobState::Gone;
        };
        let Some(found) = jobs.get_mut(job) else {
            return JobState::Gone;
        };
        let failed = matches!(found.child.try_wait(), Ok(Some(status)) if !status.success());
        let log = found.dir.join("ffmpeg.log");
        drop(jobs);
        if failed {
            let text = std::fs::read_to_string(log).unwrap_or_default();
            let mut tail: Vec<&str> = text.lines().rev().take(3).collect();
            tail.reverse();
            let message = tail.join("\n");
            JobState::Failed(if message.is_empty() {
                "ffmpeg stopped".to_owned()
            } else {
                message
            })
        } else {
            JobState::Running
        }
    }

    /// Stops conversions nobody has used for [`IDLE_AFTER`].
    pub fn reap(&self) {
        if let Ok(mut jobs) = self.jobs.lock() {
            jobs.retain(|_, job| job.last_used.elapsed() < IDLE_AFTER);
        }
    }

    /// Stops `viewer`'s conversion.
    pub fn stop_viewer(&self, viewer: &str) {
        if let Ok(mut jobs) = self.jobs.lock() {
            jobs.retain(|_, j| j.viewer != viewer);
        }
    }

    /// How many conversions are running.
    #[must_use]
    pub fn running(&self) -> usize {
        self.jobs.lock().map_or(0, |j| j.len())
    }

    /// The streams and length of `item`, asked of ffprobe once.
    async fn probe(&self, item: &MediaItem) -> anyhow::Result<Probe> {
        if let Some(probe) = self
            .probes
            .lock()
            .ok()
            .and_then(|p| p.get(&item.key).cloned())
        {
            return Ok(probe);
        }
        let ffprobe = crate::tools::find("ffprobe").context(
            "ffprobe isn't installed, so videos can't be prepared for phones. \
             On a Mac: brew install ffmpeg",
        )?;
        let output = tokio::time::timeout(
            Duration::from_secs(60),
            tokio::process::Command::from(crate::tools::quiet(ffprobe))
                .args(media::ffprobe_args(&item.source))
                .stdin(Stdio::null())
                .kill_on_drop(true)
                .output(),
        )
        .await
        .context("the video took too long to start: it may still be downloading")?
        .context("running ffprobe")?;
        let probe =
            media::parse_probe(&String::from_utf8_lossy(&output.stdout)).ok_or_else(|| {
                anyhow!(
                    "couldn't read this video: {}",
                    String::from_utf8_lossy(&output.stderr).trim()
                )
            })?;
        if let Ok(mut probes) = self.probes.lock() {
            probes.insert(item.key.clone(), probe.clone());
        }
        Ok(probe)
    }
}

/// The whole picture before `at` in `item`. `None` when it can't be found
/// soon; the copy then starts about there.
async fn keyframe_before(item: &MediaItem, at: f64) -> Option<f64> {
    let ffprobe = crate::tools::find("ffprobe")?;
    let output = tokio::time::timeout(
        Duration::from_secs(15),
        tokio::process::Command::from(crate::tools::quiet(ffprobe))
            .args(media::keyframe_args(&item.source, at))
            .stdin(Stdio::null())
            .kill_on_drop(true)
            .output(),
    )
    .await
    .ok()?
    .ok()?;
    media::parse_keyframe(&String::from_utf8_lossy(&output.stdout), at)
}

/// The best H.264 encoder this ffmpeg has (`Encoder::pick`).
async fn pick_encoder(ffmpeg: PathBuf) -> Encoder {
    let output = tokio::process::Command::from(crate::tools::quiet(ffmpeg))
        .args(["-hide_banner", "-encoders"])
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output()
        .await;
    let list = output
        .map(|out| String::from_utf8_lossy(&out.stdout).into_owned())
        .unwrap_or_default();
    Encoder::pick(&list, cfg!(target_os = "macos"))
}

/// Waits up to `limit` for `path` to exist (ffmpeg writes the playlist once
/// the first piece is ready), giving up early when `failed` says the
/// conversion stopped. True when the file is there.
pub async fn wait_for(path: &Path, limit: Duration, failed: impl Fn() -> bool) -> bool {
    let until = Instant::now() + limit;
    loop {
        if path.is_file() {
            return true;
        }
        if Instant::now() >= until || failed() {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}
