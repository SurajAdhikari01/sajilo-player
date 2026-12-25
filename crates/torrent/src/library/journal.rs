//! Where videos were left, kept beside the library while they play.
//!
//! Playing changes one position a second. Writing the whole library for that
//! cost hundreds of megabytes an hour, so the position goes to a small file of
//! its own, a line at a time, and the library is written when something else
//! changes. After a crash the lines are read back into the library.

use std::collections::BTreeSet;
use std::io::Write as _;
use std::path::{Path, PathBuf};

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

/// The file, and what it still has to say.
#[derive(Debug)]
pub struct Journal {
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
        Self {
            path: library.with_file_name("positions.jsonl"),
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

    /// Adds a line for each video that moved.
    ///
    /// # Errors
    /// Fails when the file can't be written; the videos are tried again.
    pub fn write(&mut self, library: &Library) -> anyhow::Result<()> {
        if self.moved.is_empty() {
            return Ok(());
        }
        let lines = lines(library, &self.moved)?;
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .and_then(|mut file| file.write_all(&lines))
            .with_context(|| format!("writing {}", self.path.display()))?;
        self.unsaved.append(&mut self.moved);
        Ok(())
    }

    /// The library as it is now is being saved: only what moves from here on
    /// is still unsaved.
    pub fn saving(&mut self) {
        self.moved.clear();
        self.unsaved.clear();
    }

    /// The library was saved: drops the lines it holds, and keeps those written
    /// since [`Self::saving`].
    ///
    /// # Errors
    /// Fails when the file can't be replaced. Old lines do no harm: they are
    /// passed over when read back.
    pub fn saved(&self, library: &Library) -> anyhow::Result<()> {
        if self.unsaved.is_empty() {
            return match std::fs::remove_file(&self.path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    Err(e).with_context(|| format!("removing {}", self.path.display()))
                }
                _ => Ok(()),
            };
        }
        super::write_atomically(&self.path, &lines(library, &self.unsaved)?)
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
        assert_eq!(std::fs::read_to_string(&file)?.lines().count(), 1);
        let mut restarted = on_disk;
        Journal::beside(&path).read_back(&mut restarted);
        assert!((place(&restarted) - 65.0).abs() < 0.01);
        // Nothing moved since the next save: no file left.
        journal.saving();
        journal.saved(&library)?;
        assert!(!file.exists() && !journal.ahead());
        journal.saved(&library)?;
        Ok(())
    }
}
