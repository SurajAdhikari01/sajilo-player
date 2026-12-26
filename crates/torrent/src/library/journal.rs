//! Where videos were left, kept beside the library while they play.
//!
//! Playing changes one position a second. Writing the whole library for that
//! cost hundreds of megabytes an hour, so the position goes to a small file of
//! its own, a line at a time, and the library is written when something else
//! changes. After a crash the lines are read back into the library.

use std::collections::BTreeSet;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

use anyhow::Context as _;
use serde::{Deserialize, Serialize};

use super::{Library, Progress};

/// A video as one profile watches it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Video {
    /// Profile id.
    pub profile: String,
    /// Title id.
    pub title: String,
    /// Video key (`movie`, `1:2`).
    pub key: String,
}

#[derive(Serialize, Deserialize)]
struct Line {
    #[serde(flatten)]
    video: Video,
    progress: Progress,
}

/// What the thread that owns the file is asked to do. A busy drive can take a
/// second over a few bytes, and nothing else may wait for that.
enum Job {
    /// Add these lines.
    Add(Vec<u8>),
    /// Keep only these lines; none removes the file.
    Keep(Vec<u8>),
    /// Say when everything before this is done.
    Settle(Sender<()>),
}

/// The file, and what it still has to say.
#[derive(Debug)]
pub struct Journal {
    jobs: Sender<Job>,
    /// Lines couldn't be written.
    failed: Arc<AtomicBool>,
    path: PathBuf,
    /// Moved since the last line was written.
    moved: BTreeSet<Video>,
    /// Moved since the library was last handed over to be saved.
    unsaved: BTreeSet<Video>,
}

impl Journal {
    /// The journal of the library at `library`.
    #[must_use]
    pub fn beside(library: &Path) -> Self {
        let path = library.with_file_name("positions.jsonl");
        let (jobs, inbox) = channel();
        let failed = Arc::new(AtomicBool::new(false));
        let (file, bad) = (path.clone(), failed.clone());
        // Without its thread every job fails, and the whole library is saved instead.
        if let Err(e) = std::thread::Builder::new()
            .name("places".to_owned())
            .spawn(move || work(&file, &inbox, &bad))
        {
            tracing::warn!(error = %e, "starting the places thread");
        }
        Self {
            jobs,
            failed,
            path,
            moved: BTreeSet::new(),
            unsaved: BTreeSet::new(),
        }
    }

    /// `video` moved on: its place is written with the next [`Self::write`].
    pub fn moved(&mut self, video: Video) {
        self.moved.insert(video);
    }

    /// Whether the saved library is behind.
    #[must_use]
    pub fn ahead(&self) -> bool {
        !(self.moved.is_empty() && self.unsaved.is_empty())
    }

    /// Adds a line for each video that moved, in the background: whether that
    /// failed is told by [`Self::take_failure`].
    ///
    /// # Errors
    /// Fails when a place can't be written down; the videos are tried again.
    pub fn write(&mut self, library: &Library) -> anyhow::Result<()> {
        if self.moved.is_empty() {
            return Ok(());
        }
        let lines = lines(library, &self.moved)?;
        self.ask(Job::Add(lines));
        self.unsaved.append(&mut self.moved);
        Ok(())
    }

    fn ask(&self, job: Job) {
        if self.jobs.send(job).is_err() {
            self.failed.store(true, Ordering::Relaxed);
        }
    }

    /// Whether lines were lost since this was last asked: the library then has
    /// to be saved whole.
    #[must_use]
    pub fn take_failure(&self) -> bool {
        self.failed.swap(false, Ordering::Relaxed)
    }

    /// Waits until everything asked for is on the drive.
    pub fn settle(&self) {
        let (done, wait) = channel();
        self.ask(Job::Settle(done));
        // No answer: the thread is gone, and so is what there was to wait for.
        let _no_thread_is_fine = wait.recv();
    }

    /// The library as it is now is being saved: only what moves from here on
    /// is still unsaved.
    pub fn saving(&mut self) {
        self.moved.clear();
        self.unsaved.clear();
    }

    /// The library was saved: drops the lines it holds, and keeps those written
    /// since [`Self::saving`]. Done in the background; old lines left behind do
    /// no harm, as they are passed over when read back.
    ///
    /// # Errors
    /// Fails when a place can't be written down.
    pub fn saved(&self, library: &Library) -> anyhow::Result<()> {
        self.ask(Job::Keep(lines(library, &self.unsaved)?));
        Ok(())
    }

    /// Puts the places written since the library was last saved into `library`.
    /// Returns how many videos moved.
    pub fn read_back(&mut self, library: &mut Library) -> usize {
        let Ok(bytes) = std::fs::read(&self.path) else {
            return 0;
        };
        let mut moved = BTreeSet::new();
        // The app may have been stopped in the middle of the last line.
        for line in bytes
            .split(|b| *b == b'\n')
            .filter_map(|line| serde_json::from_slice::<Line>(line).ok())
        {
            if library.put_progress(&line.video, line.progress) {
                moved.insert(line.video);
            }
        }
        let count = moved.len();
        self.unsaved.append(&mut moved);
        count
    }
}

/// Does the jobs in order until the journal is dropped.
fn work(path: &Path, inbox: &Receiver<Job>, failed: &AtomicBool) {
    while let Ok(job) = inbox.recv() {
        match job {
            Job::Add(lines) => {
                if let Err(e) = add(path, &lines) {
                    tracing::warn!(error = format!("{e:#}"), "writing places");
                    failed.store(true, Ordering::Relaxed);
                }
            }
            Job::Keep(lines) => {
                if let Err(e) = keep(path, &lines) {
                    tracing::warn!(error = format!("{e:#}"), "tidying saved places");
                }
            }
            Job::Settle(done) => {
                let _nobody_waits_is_fine = done.send(());
            }
        }
    }
}

fn add(path: &Path, lines: &[u8]) -> anyhow::Result<()> {
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .and_then(|mut file| file.write_all(lines))
        .with_context(|| format!("writing {}", path.display()))
}

fn keep(path: &Path, lines: &[u8]) -> anyhow::Result<()> {
    if !lines.is_empty() {
        return super::write_atomically(path, lines);
    }
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(e).with_context(|| format!("removing {}", path.display()))
        }
        _ => Ok(()),
    }
}

fn lines(library: &Library, videos: &BTreeSet<Video>) -> anyhow::Result<Vec<u8>> {
    let mut out = Vec::new();
    for video in videos {
        let Some(progress) = library.progress_as(&video.profile, &video.title, &video.key) else {
            continue;
        };
        let line = Line {
            video: video.clone(),
            progress: progress.clone(),
        };
        serde_json::to_writer(&mut out, &line)?;
        out.push(b'\n');
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::{MOVIE_KEY, Title};

    fn library() -> Library {
        let mut library = Library::default();
        library.ensure_default_profile();
        library.titles.push(Title {
            id: "tt1".to_owned(),
            ..Title::default()
        });
        library
    }

    fn video(library: &Library) -> Video {
        Video {
            profile: library.active_profile.clone(),
            title: "tt1".to_owned(),
            key: MOVIE_KEY.to_owned(),
        }
    }

    fn watch(library: &mut Library, journal: &mut Journal, secs: f64, at: u64) {
        let video = video(library);
        library.titles[0]
            .progress
            .entry(video.key.clone())
            .or_default()
            .record_position(secs, at);
        journal.moved(video);
    }

    fn place(library: &Library) -> f64 {
        library.titles[0]
            .progress
            .get(MOVIE_KEY)
            .map_or(0.0, |p| p.position_secs)
    }

    #[test]
    fn a_place_survives_a_crash() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("library.json");
        let mut library = library();
        let on_disk = library.clone();
        let mut journal = Journal::beside(&path);
        watch(&mut library, &mut journal, 60.0, 100);
        journal.write(&library)?;
        watch(&mut library, &mut journal, 65.0, 105);
        journal.write(&library)?;
        journal.settle();
        // Cut off in the middle of a line.
        std::fs::OpenOptions::new()
            .append(true)
            .open(dir.path().join("positions.jsonl"))?
            .write_all(b"{\"profile\":\"def")?;

        let mut restarted = on_disk;
        let mut journal = Journal::beside(&path);
        assert_eq!(journal.read_back(&mut restarted), 1);
        assert!((place(&restarted) - 65.0).abs() < 0.01);
        assert_eq!(restarted.titles[0].last_watched_at, 105);
        assert!(journal.ahead(), "the library is still to be saved");
        Ok(())
    }

    #[test]
    fn an_older_line_never_undoes_what_the_library_says() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("library.json");
        let mut library = library();
        let mut journal = Journal::beside(&path);
        watch(&mut library, &mut journal, 60.0, 100);
        journal.write(&library)?;
        journal.settle();
        // Marked watched and saved, but the old lines were left behind.
        let progress = library.titles[0]
            .progress
            .get_mut(MOVIE_KEY)
            .context("watched")?;
        progress.watched = true;
        progress.position_secs = 0.0;
        progress.last_watched_at = 100;
        assert_eq!(Journal::beside(&path).read_back(&mut library), 0);
        assert!(library.titles[0].progress[MOVIE_KEY].watched);
        Ok(())
    }

    #[test]
    fn saving_keeps_only_what_moved_since() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("library.json");
        let file = dir.path().join("positions.jsonl");
        let mut library = library();
        let mut journal = Journal::beside(&path);
        watch(&mut library, &mut journal, 60.0, 100);
        journal.write(&library)?;
        journal.saving();
        let on_disk = library.clone();
        // Moved on while the library was being written.
        watch(&mut library, &mut journal, 65.0, 105);
        journal.write(&library)?;
        journal.saved(&library)?;
        journal.settle();
        assert_eq!(std::fs::read_to_string(&file)?.lines().count(), 1);
        let mut restarted = on_disk;
        Journal::beside(&path).read_back(&mut restarted);
        assert!((place(&restarted) - 65.0).abs() < 0.01);
        // Nothing moved since the next save: no file left.
        journal.saving();
        journal.saved(&library)?;
        journal.settle();
        assert!(!file.exists() && !journal.ahead());
        journal.saved(&library)?;
        Ok(())
    }

    #[test]
    fn a_place_that_cannot_be_written_is_told_once() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let mut library = library();
        let mut journal = Journal::beside(&dir.path().join("gone").join("library.json"));
        watch(&mut library, &mut journal, 60.0, 100);
        journal.write(&library)?;
        journal.settle();
        assert!(journal.take_failure());
        assert!(!journal.take_failure());
        assert!(journal.ahead(), "the library is still to be saved");
        Ok(())
    }
}
