//! The version 1 library (one entry per torrent, progress by file index) and its
//! migration to version 2.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::Deserialize;

use super::{Download, Progress, Settings, Title, TitleKind, detect_keys, kind_of};
use crate::episode::order_episodes;
use crate::metadata::Metadata;
use crate::title::parse_release_name;

/// Watch progress for one file, as version 1 kept it.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct EpisodeProgress {
    /// Finished, or marked as watched.
    pub watched: bool,
    /// Its file has been removed from disk.
    pub deleted: bool,
    /// Last playback position.
    pub position_secs: f64,
    /// Length reported by the player.
    pub duration_secs: f64,
}

/// One torrent, as version 1 kept it.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Show {
    /// Info hash.
    pub id: String,
    /// Torrent name.
    pub name: String,
    /// Magnet, URL or saved `.torrent` path.
    pub source: String,
    /// Progress by file index.
    pub episodes: BTreeMap<usize, EpisodeProgress>,
    /// Artwork and details.
    pub metadata: Option<Metadata>,
    /// When it was added.
    pub added_at: u64,
    /// When it was last played.
    pub last_watched_at: u64,
    /// Videos kept from a multi-video torrent.
    pub files: Option<BTreeSet<usize>>,
    /// Download-ahead override.
    pub lookahead: Option<usize>,
}

/// A version 1 library.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Library {
    /// Settings, unchanged in version 2.
    pub settings: Settings,
    /// Torrents.
    pub shows: Vec<Show>,
}

/// What happened to one torrent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShowReport {
    /// Torrent name.
    pub name: String,
    /// The title it now belongs to.
    pub title_id: String,
    /// Film or series.
    pub kind: TitleKind,
    /// Files whose episode was worked out from the saved torrent.
    pub mapped_files: usize,
    /// Progress entries moved onto episodes.
    pub progress_moved: usize,
    /// Progress entries kept by file index until the torrent loads (no saved
    /// `.torrent` to read the file names from).
    pub progress_pending: usize,
    /// Files marked as removed from disk.
    pub deleted_files: usize,
    /// Joined a title another torrent already had.
    pub merged: bool,
}

/// What a migration did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    /// One line per torrent.
    pub shows: Vec<ShowReport>,
    /// Titles after migrating.
    pub titles: usize,
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(
            f,
            "{} torrent(s) → {} title(s)",
            self.shows.len(),
            self.titles
        )?;
        for show in &self.shows {
            writeln!(
                f,
                "- {} → {} ({}){}: {} file(s) mapped to episodes, {} progress entr{} moved, {} waiting for the torrent to load, {} file(s) marked removed",
                show.name,
                show.title_id,
                show.kind.stremio(),
                if show.merged {
                    ", joined an existing title"
                } else {
                    ""
                },
                show.mapped_files,
                show.progress_moved,
                if show.progress_moved == 1 { "y" } else { "ies" },
                show.progress_pending,
                show.deleted_files,
            )?;
        }
        Ok(())
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "one pass per torrent, read top to bottom"
)]
/// Converts a version 1 library. `files_of` reads the file list of a saved torrent
/// (by its source); when it can't, progress waits in [`Download::pending`] until
/// the torrent loads.
pub fn migrate(
    old: Library,
    files_of: impl Fn(&str) -> Option<Vec<(usize, String, u64)>>,
) -> (super::Library, Report) {
    let mut library = super::Library {
        settings: old.settings,
        ..super::Library::default()
    };
    let mut report = Report::default();
    for show in old.shows {
        let videos = files_of(&show.source).map(order_episodes);
        let info = parse_release_name(&show.name);
        let kept: Option<Vec<_>> = videos.as_ref().map(|all| {
            all.iter()
                .filter(|v| show.files.as_ref().is_none_or(|f| f.contains(&v.file_id)))
                .cloned()
                .collect()
        });
        let kind = match &kept {
            Some(videos) if !videos.is_empty() => kind_of(videos),
            _ if show
                .metadata
                .as_ref()
                .is_some_and(|m| !m.episodes.is_empty())
                || info.season.is_some()
                || show.episodes.len() > 1 =>
            {
                TitleKind::Series
            }
            _ => TitleKind::Movie,
        };
        let title_id = show.metadata.as_ref().and_then(|m| m.tmdb_id).map_or_else(
            || format!("local:{}", show.id),
            |id| format!("tmdb:{}:{id}", kind.tmdb()),
        );
        let episodes = videos
            .as_ref()
            .map(|all| detect_keys(all, kind))
            .unwrap_or_default();

        let mut download = Download {
            id: show.id.clone(),
            name: show.name.clone(),
            source: show.source.clone(),
            title_id: title_id.clone(),
            added_at: show.added_at,
            last_used_at: show.last_watched_at,
            files: show.files.clone(),
            episodes,
            ..Download::default()
        };
        let mut moved = Vec::new();
        for (file_id, old_progress) in &show.episodes {
            if old_progress.deleted {
                download.deleted.insert(*file_id);
            }
            let progress = Progress {
                watched: old_progress.watched,
                position_secs: old_progress.position_secs,
                duration_secs: old_progress.duration_secs,
                last_watched_at: if old_progress.watched || old_progress.position_secs > 0.0 {
                    show.last_watched_at
                } else {
                    0
                },
                sync: None,
                on_trackers: 0,
            };
            if progress == Progress::default() {
                continue;
            }
            if videos.is_some() {
                moved.push((download.video_key(*file_id), progress));
            } else {
                download.pending.insert(*file_id, progress);
            }
        }

        let merged = library.title(&title_id).is_some();
        if !merged {
            library.titles.push(Title {
                id: title_id.clone(),
                kind,
                name: show
                    .metadata
                    .as_ref()
                    .map(|m| m.title.clone())
                    .filter(|t| !t.is_empty())
                    .unwrap_or_else(|| info.title.clone()),
                metadata: show.metadata.clone(),
                added_at: show.added_at,
                lookahead: show.lookahead,
                ..Title::default()
            });
        }
        if let Some(title) = library.title_mut(&title_id) {
            title.last_watched_at = title.last_watched_at.max(show.last_watched_at);
            for (key, progress) in &moved {
                title
                    .progress
                    .entry(key.clone())
                    .or_default()
                    .merge(progress.clone());
            }
        }
        report.shows.push(ShowReport {
            name: show.name,
            title_id,
            kind,
            mapped_files: download.episodes.len(),
            progress_moved: moved.len(),
            progress_pending: download.pending.len(),
            deleted_files: download.deleted.len(),
            merged,
        });
        library.downloads.push(download);
    }
    report.titles = library.titles.len();
    (library, report)
}

#[cfg(test)]
mod tests {
    use super::*;

    const V1: &str = r#"{
        "settings": {"lookahead": 3, "tmdb_api_key": "k"},
        "shows": [
            {"id": "aaaa", "name": "Some.Show.S04.1080p.BluRay", "source": "/data/torrents/aaaa.torrent",
             "episodes": {"33": {"watched": true}, "34": {"position_secs": 600.5, "duration_secs": 2600},
                          "35": {"deleted": true, "watched": true}},
             "metadata": {"title": "Some Show", "tmdb_id": 99, "episodes": [{"season": 4, "episode": 1, "name": "One"}]},
             "added_at": 10, "last_watched_at": 50, "files": [33, 34, 35], "lookahead": 5},
            {"id": "bbbb", "name": "Some.Show.S05.720p", "source": "magnet:?xt=urn:btih:bbbb",
             "episodes": {"2": {"position_secs": 30}},
             "metadata": {"title": "Some Show", "tmdb_id": 99},
             "added_at": 20, "last_watched_at": 60},
            {"id": "cccc", "name": "A.Film.2019.1080p", "source": "magnet:?xt=urn:btih:cccc", "added_at": 30}
        ]
    }"#;

    fn files(source: &str) -> Option<Vec<(usize, String, u64)>> {
        (source == "/data/torrents/aaaa.torrent").then(|| {
            vec![
                (32, "Some.Show.S04/sample.mkv".to_owned(), 10),
                (
                    33,
                    "Some.Show.S04/Some.Show.S04E01.mkv".to_owned(),
                    1_000_000_000,
                ),
                (
                    34,
                    "Some.Show.S04/Some.Show.S04E02.mkv".to_owned(),
                    1_000_000_000,
                ),
                (
                    35,
                    "Some.Show.S04/Some.Show.S04E03.mkv".to_owned(),
                    1_000_000_000,
                ),
            ]
        })
    }

    #[test]
    fn migrates_torrents_into_titles() -> anyhow::Result<()> {
        let (library, report) = super::super::Library::parse(V1.as_bytes(), files)?;
        let report = report.ok_or_else(|| anyhow::anyhow!("expected a migration"))?;
        assert_eq!(library.version, super::super::VERSION);
        assert_eq!(library.settings.lookahead, 3);
        assert_eq!(library.downloads.len(), 3);
        assert_eq!(library.titles.len(), 2, "both seasons share one title");

        let show = library.title("tmdb:tv:99").cloned().unwrap_or_default();
        assert_eq!(
            (show.kind, show.name.as_str()),
            (TitleKind::Series, "Some Show")
        );
        assert_eq!(show.lookahead, Some(5));
        assert_eq!(show.last_watched_at, 60);
        assert!(
            show.progress
                .get("4:1")
                .is_some_and(|p| p.watched && p.last_watched_at == 50)
        );
        assert!(
            show.progress
                .get("4:2")
                .is_some_and(|p| (p.position_secs - 600.5).abs() < 0.01)
        );

        let season4 = library.download("aaaa").cloned().unwrap_or_default();
        assert_eq!(season4.video_key(34), "4:2");
        assert!(season4.deleted.contains(&35));
        assert!(season4.pending.is_empty());

        // No saved torrent: progress waits by file index until the torrent loads.
        let season5 = library.download("bbbb").cloned().unwrap_or_default();
        assert_eq!(season5.title_id, "tmdb:tv:99");
        assert!(season5.pending.contains_key(&2));

        let film = library.title("local:cccc").cloned().unwrap_or_default();
        assert_eq!(film.kind, TitleKind::Movie);
        assert_eq!(film.name, "A Film");

        assert_eq!(report.titles, 2);
        assert!(report.shows[1].merged);
        assert_eq!(
            (report.shows[0].mapped_files, report.shows[0].progress_moved),
            (3, 3),
            "the sample file isn't an episode"
        );
        assert_eq!(report.shows[1].progress_pending, 1);
        assert!(report.to_string().contains("3 torrent(s) → 2 title(s)"));
        Ok(())
    }

    #[test]
    fn pending_progress_lands_once_the_files_are_known() -> anyhow::Result<()> {
        let (mut library, _) = super::super::Library::parse(V1.as_bytes(), files)?;
        let videos = order_episodes([
            (1, "Some.Show.S05E01.mkv".to_owned(), 5),
            (2, "Some.Show.S05E02.mkv".to_owned(), 5),
        ]);
        assert!(library.map_files("bbbb", &videos));
        let show = library.title("tmdb:tv:99").cloned().unwrap_or_default();
        assert!(
            show.progress
                .get("5:2")
                .is_some_and(|p| (p.position_secs - 30.0).abs() < 0.01)
        );
        assert!(
            library
                .download("bbbb")
                .is_some_and(|d| d.pending.is_empty())
        );
        Ok(())
    }

    #[test]
    fn backs_up_once_and_never_overwrites_the_backup() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("library.json");
        let backup = dir.path().join("library.v1.json");
        std::fs::write(&path, V1)?;
        let loaded = super::super::Library::load(&path)?;
        assert!(loaded.migrated.is_some());
        assert_eq!(std::fs::read_to_string(&backup)?, V1);
        let saved = std::fs::read_to_string(&path)?;
        assert!(saved.contains("\"version\": 2"));
        assert!(
            super::super::Library::load(&path)?.migrated.is_none(),
            "migrates once"
        );

        // A second old file (e.g. restored by hand) doesn't replace the first backup.
        std::fs::write(&path, r#"{"shows": []}"#)?;
        super::super::Library::load(&path)?;
        assert_eq!(std::fs::read_to_string(&backup)?, V1);
        Ok(())
    }
}
