//! The viewer's library: added torrents, watch progress and settings, saved as JSON.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::Context as _;
use serde::{Deserialize, Serialize};

use crate::metadata::Metadata;

/// User-adjustable behaviour.
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent on/off preferences saved as plain JSON fields"
)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Where torrent data is written. Takes effect on the next start.
    pub download_dir: PathBuf,
    /// Number of upcoming episodes to download while watching.
    pub lookahead: usize,
    /// Download every remaining episode instead of only the next few.
    pub prefetch_whole_show: bool,
    /// Delete an episode from disk once it has been watched.
    pub delete_watched: bool,
    /// Fraction of an episode (0.5–1.0) after which it counts as watched.
    pub watched_threshold: f64,
    /// Start the next episode automatically when one ends.
    pub autoplay_next: bool,
    /// Optional TMDB API key for posters and descriptions. Empty means off.
    pub tmdb_api_key: String,
    /// Preferred subtitle languages in order, comma separated (e.g. `en,eng`).
    pub subtitle_languages: String,
    /// Preferred audio languages, comma separated; empty keeps the original audio.
    pub audio_languages: String,
    /// Optional OpenSubtitles API key for subtitle search. Empty means off.
    pub opensubtitles_api_key: String,
    /// Look for a new version on start and offer to install it.
    pub check_updates: bool,
    /// The viewer's own indexers for the Search page. None by default.
    pub indexers: Vec<crate::indexer::Indexer>,
    /// Sajilo's own Torznab API for other apps; off by default.
    pub torznab_server: crate::torznab_server::ServerSettings,
}

/// The user's home folder: `HOME`, or `USERPROFILE` on Windows, else the current folder.
#[must_use]
pub fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map_or_else(|| PathBuf::from("."), PathBuf::from)
}

impl Default for Settings {
    fn default() -> Self {
        let movies = home_dir().join(if cfg!(windows) { "Videos" } else { "Movies" });
        Self {
            download_dir: movies.join("Sajilo"),
            lookahead: 2,
            prefetch_whole_show: false,
            delete_watched: true,
            watched_threshold: 0.9,
            autoplay_next: true,
            tmdb_api_key: String::new(),
            subtitle_languages: "en,eng,english".to_owned(),
            audio_languages: String::new(),
            opensubtitles_api_key: String::new(),
            check_updates: true,
            indexers: Vec::new(),
            torznab_server: crate::torznab_server::ServerSettings::default(),
        }
    }
}

/// Watch progress for one episode.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EpisodeProgress {
    /// Finished, or marked as watched.
    pub watched: bool,
    /// Its file has been removed from disk.
    pub deleted: bool,
    /// Last playback position, used to resume.
    pub position_secs: f64,
    /// Length reported by the player, once known.
    pub duration_secs: f64,
}

/// One added torrent: a show, a season pack or a single movie.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Show {
    /// Info hash as 40 hex characters; the stable key for this show.
    pub id: String,
    /// Display name from the torrent metadata.
    pub name: String,
    /// What to re-add on start: a magnet or http(s) link, or a saved `.torrent` path.
    pub source: String,
    /// Progress keyed by the file's index in the torrent.
    #[serde(default)]
    pub episodes: BTreeMap<usize, EpisodeProgress>,
    /// Artwork and description, once looked up.
    #[serde(default)]
    pub metadata: Option<Metadata>,
    /// When it was added, in seconds since the Unix epoch.
    #[serde(default)]
    pub added_at: u64,
    /// When it was last played, in seconds since the Unix epoch; 0 if never.
    #[serde(default)]
    pub last_watched_at: u64,
    /// Files the viewer chose to keep from a multi-video torrent; `None` means all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<std::collections::BTreeSet<usize>>,
    /// Episodes to download ahead for this show, overriding Settings; `usize::MAX`
    /// means the whole show.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lookahead: Option<usize>,
}

/// Seconds since the Unix epoch, for ordering shows by recency.
#[must_use]
pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Everything persisted between runs.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Library {
    /// User settings.
    pub settings: Settings,
    /// Added shows in the order they were added.
    pub shows: Vec<Show>,
}

impl Library {
    /// Reads the library from `path`, or returns an empty one if the file does not exist.
    ///
    /// # Errors
    /// Fails when the file exists but cannot be read or is not valid library JSON.
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .with_context(|| format!("parsing {}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
        }
    }

    /// Writes the library to `path`, replacing the old file only once the new one is complete.
    ///
    /// # Errors
    /// Fails when the folder cannot be created or the file cannot be written.
    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self)?)
            .with_context(|| format!("writing {}", tmp.display()))?;
        std::fs::rename(&tmp, path).with_context(|| format!("replacing {}", path.display()))?;
        Ok(())
    }

    /// Looks up a show by id.
    #[must_use]
    pub fn show(&self, id: &str) -> Option<&Show> {
        self.shows.iter().find(|s| s.id == id)
    }

    /// Looks up a show by id for changing it.
    pub fn show_mut(&mut self, id: &str) -> Option<&mut Show> {
        self.shows.iter_mut().find(|s| s.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_file_gives_empty_library() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let lib = Library::load(&dir.path().join("none.json"))?;
        assert_eq!(lib.shows.len(), 0);
        assert_eq!(lib.settings.lookahead, 2);
        Ok(())
    }

    #[test]
    fn save_and_load_round_trip() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("nested/library.json");
        let mut lib = Library::default();
        lib.shows.push(Show {
            id: "ab".repeat(20),
            name: "Show".into(),
            source: "magnet:?xt=urn:btih:abc".into(),
            episodes: BTreeMap::from([(
                3,
                EpisodeProgress {
                    watched: true,
                    ..Default::default()
                },
            )]),
            metadata: None,
            added_at: 1,
            last_watched_at: 0,
            files: None,
            lookahead: None,
        });
        lib.save(&path)?;
        assert_eq!(Library::load(&path)?, lib);
        Ok(())
    }

    #[test]
    fn older_files_missing_fields_still_load() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("library.json");
        std::fs::write(&path, r#"{"settings":{"lookahead":5},"shows":[]}"#)?;
        let lib = Library::load(&path)?;
        assert_eq!(lib.settings.lookahead, 5);
        assert!(lib.settings.delete_watched);
        Ok(())
    }
}
