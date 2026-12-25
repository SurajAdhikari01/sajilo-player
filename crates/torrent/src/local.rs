//! Your own video files: folders on this computer or on a mounted share.
//!
//! [`scan`] walks a folder for videos and [`group`] turns them into titles:
//! a show with its episodes, or a film. Ids in names (`{tmdb-1399}`,
//! `[imdbid-tt0944947]`), as Plex and Jellyfin use them, say which title a
//! folder is without a search. Nothing here ever changes or deletes a file.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::library::{MOVIE_KEY, TitleKind, episode_key};

/// Smaller videos are samples or trailers, not episodes.
const MIN_VIDEO_BYTES: u64 = 30 * 1024 * 1024;

/// Folders whose videos are extras, not episodes or films.
const EXTRA_FOLDERS: [&str; 9] = [
    "sample",
    "samples",
    "extras",
    "featurettes",
    "behind the scenes",
    "deleted scenes",
    "interviews",
    "trailers",
    "other",
];

/// What a folder holds, as the viewer said.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum FolderKind {
    /// One folder per show, episodes inside.
    Series,
    /// Films, alone or each in its own folder.
    Films,
    /// Either: numbered episodes are shows, the rest films.
    #[default]
    Mixed,
}

impl FolderKind {
    /// Its name in Settings.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Series => "Series",
            Self::Films => "Films",
            Self::Mixed => "Mixed",
        }
    }
}

/// A folder of the viewer's own videos.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Folder {
    /// Where it is.
    pub path: PathBuf,
    /// What it holds.
    pub kind: FolderKind,
}

/// A video file found by [`scan`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// Its path relative to the folder, with `/` separators.
    pub relative: String,
    /// Size in bytes.
    pub size: u64,
}

/// A title made from a folder's files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    /// Film or series.
    pub kind: TitleKind,
    /// Its name as the files give it.
    pub name: String,
    /// Year, when a name says.
    pub year: Option<u16>,
    /// TMDB id from a name, e.g. `{tmdb-1399}`.
    pub tmdb_id: Option<u64>,
    /// `IMDb` id from a name, e.g. `{imdb-tt0944947}`.
    pub imdb_id: Option<String>,
    /// Its videos: video key, path relative to the folder, and size, in order.
    pub videos: Vec<(String, String, u64)>,
}

static ID_HINT: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"(?i)[\[{]\s*(tmdb|tmdbid|imdb|imdbid)\s*[-=:]\s*([a-z0-9]+)\s*[\]}]").ok()
});

/// The TMDB and `IMDb` ids written in a name, and the name without them.
#[must_use]
pub fn id_hints(name: &str) -> (Option<u64>, Option<String>, String) {
    let Some(re) = ID_HINT.as_ref() else {
        return (None, None, name.to_owned());
    };
    let (mut tmdb, mut imdb) = (None, None);
    for caps in re.captures_iter(name) {
        let value = caps.get(2).map_or("", |m| m.as_str());
        match caps.get(1).map(|m| m.as_str().to_lowercase()).as_deref() {
            Some("tmdb" | "tmdbid") => tmdb = tmdb.or_else(|| value.parse().ok()),
            _ if value.to_lowercase().starts_with("tt") => {
                imdb = imdb.or_else(|| Some(value.to_lowercase()));
            }
            _ => {}
        }
    }
    let rest = re.replace_all(name, " ").trim().to_owned();
    (tmdb, imdb, rest)
}

/// A title and year from a folder or file name.
fn name_and_year(name: &str, is_file: bool) -> (String, Option<u16>) {
    // Brackets around a year would stay in the title otherwise; a folder name
    // gets a stand-in extension so "Dr.Who" doesn't lose "Who" as one.
    let cleaned = name.replace(['(', ')', '[', ']'], " ");
    let info = if is_file {
        crate::title::parse_release_name(&cleaned)
    } else {
        crate::title::parse_release_name(&format!("{cleaned}.dir"))
    };
    (info.title, info.year)
}

/// Whether a file is an extra, a sample or too small to be the real thing.
fn is_extra(found: &Found) -> bool {
    let lower = found.relative.to_lowercase();
    let mut parts: Vec<&str> = lower.split('/').collect();
    let file = parts.pop().unwrap_or_default();
    found.size < MIN_VIDEO_BYTES
        || parts.iter().any(|p| EXTRA_FOLDERS.contains(&p.trim()))
        || file
            .split(|c: char| !c.is_alphanumeric())
            .any(|w| w == "sample")
}

/// Shortens a path on a share to the title's own folder and what is in it.
///
/// That is what [`group`] expects: `Media/TV/Dark/Season 1/e1.mkv` becomes
/// `Dark/Season 1/e1.mkv`, and `Films/Action/Heat (1995).mkv` becomes
/// `Heat (1995).mkv`.
#[must_use]
pub fn title_path(path: &str) -> &str {
    let parts: Vec<&str> = path.split('/').collect();
    let Some((file, folders)) = parts.split_last() else {
        return path;
    };
    let extra = |p: &&str| EXTRA_FOLDERS.contains(&p.to_lowercase().trim());
    let inner = folders
        .iter()
        .rposition(|p| !is_season_folder(p) && !extra(p));
    let Some(own) = inner else {
        return path;
    };
    let is_episode = crate::episode::parse_episode_number(path).is_some();
    let (name, year) = name_and_year(folders[own], false);
    let (own_name, _) = name_and_year(file, true);
    let holds_it = is_episode
        || year.is_some()
        || (!name.is_empty() && own_name.to_lowercase().starts_with(&name.to_lowercase()))
        || folders[own..].iter().any(extra);
    // "TV/Dark.S01E01.mkv": the folder is a shelf, the file names itself.
    let shelf = SHELVES.contains(&folders[own].to_lowercase().trim());
    let from = if holds_it && !shelf {
        own
    } else {
        folders.len()
    };
    let skip: usize = parts[..from].iter().map(|p| p.len() + 1).sum();
    &path[skip..]
}

/// Folders that hold many titles rather than one.
const SHELVES: [&str; 14] = [
    "movies",
    "films",
    "film",
    "movie",
    "tv",
    "tv shows",
    "shows",
    "series",
    "tv series",
    "anime",
    "media",
    "video",
    "videos",
    "downloads",
];

/// "Season 2", "S02", "Specials".
fn is_season_folder(name: &str) -> bool {
    let name = name.trim().to_lowercase();
    let number = ["season", "series", "staffel", "saison", "s"]
        .iter()
        .find_map(|word| name.strip_prefix(word));
    name == "specials"
        || number.is_some_and(|n| {
            let n = n.trim();
            !n.is_empty() && n.chars().all(|c| c.is_ascii_digit())
        })
}

/// Turns a folder's videos into titles.
#[must_use]
pub fn group(kind: FolderKind, files: &[Found]) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    for found in files {
        if !crate::episode::is_playable_video(&found.relative) || is_extra(found) {
            continue;
        }
        let parts: Vec<&str> = found.relative.split('/').collect();
        let file = parts.last().copied().unwrap_or_default();
        let number = crate::episode::parse_episode_number(&found.relative);
        let series = match kind {
            FolderKind::Series => true,
            FolderKind::Films => false,
            FolderKind::Mixed => number.is_some(),
        };
        // A title's own folder names it best; a loose file names itself.
        let (source, is_file) = if parts.len() > 1 {
            (parts[0], false)
        } else {
            (file, true)
        };
        let (tmdb_id, imdb_id, rest) = id_hints(source);
        let (name, year) = name_and_year(&rest, is_file);
        if name.is_empty() {
            continue;
        }
        let key = if series {
            let Some(n) = number else {
                continue;
            };
            episode_key(n.season, n.episode)
        } else {
            MOVIE_KEY.to_owned()
        };
        let title_kind = if series {
            TitleKind::Series
        } else {
            TitleKind::Movie
        };
        let same = |g: &Group| {
            g.kind == title_kind
                && g.name.eq_ignore_ascii_case(&name)
                && (g.year == year || g.year.is_none() || year.is_none())
        };
        let index = groups.iter().position(same).unwrap_or_else(|| {
            groups.push(Group {
                kind: title_kind,
                name,
                year,
                tmdb_id,
                imdb_id: imdb_id.clone(),
                videos: Vec::new(),
            });
            groups.len() - 1
        });
        let group = &mut groups[index];
        group.year = group.year.or(year);
        group.tmdb_id = group.tmdb_id.or(tmdb_id);
        if group.imdb_id.is_none() {
            group.imdb_id = imdb_id;
        }
        // One copy per video: the first found (files arrive sorted).
        if !group.videos.iter().any(|(k, _, _)| *k == key) {
            group.videos.push((key, found.relative.clone(), found.size));
        }
    }
    for group in &mut groups {
        group.videos.sort_by_key(|v| video_order(&v.0));
    }
    groups
}

/// Sorts `2:10` after `2:9`.
fn video_order(key: &str) -> (u32, u32) {
    key.split_once(':')
        .and_then(|(s, e)| Some((s.parse().ok()?, e.parse().ok()?)))
        .unwrap_or((0, 0))
}

/// Whether TMDB's best answer for a folder is the same title: the same name
/// once punctuation and case are ignored, and the same year when both say.
#[must_use]
pub fn confident_match(
    wanted: &str,
    wanted_year: Option<u16>,
    found: &str,
    found_year: Option<u16>,
) -> bool {
    let plain = |s: &str| {
        s.to_lowercase()
            .replace('&', "and")
            .chars()
            .filter(|c| c.is_alphanumeric())
            .collect::<String>()
    };
    let names = plain(wanted) == plain(found)
        || plain(&format!("the {wanted}")) == plain(found)
        || plain(wanted) == plain(&format!("the {found}"));
    let years = match (wanted_year, found_year) {
        (Some(a), Some(b)) => a.abs_diff(b) <= 1,
        _ => true,
    };
    names && years
}

/// Every video file under `root`, sorted by path. Hidden files and folders
/// are skipped. Blocking: run it off the async runtime.
///
/// # Errors
/// Fails when `root` itself can't be read (unplugged drive, share not
/// mounted); unreadable folders inside it are skipped.
pub fn scan(root: &Path) -> std::io::Result<Vec<Found>> {
    let mut found = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    std::fs::read_dir(root)?;
    while let Some(dir) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with('.') {
                continue;
            }
            let path = entry.path();
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.is_dir() {
                pending.push(path);
            } else if crate::episode::is_playable_video(&name)
                && let Ok(relative) = path.strip_prefix(root)
            {
                found.push(Found {
                    relative: relative
                        .components()
                        .map(|c| c.as_os_str().to_string_lossy())
                        .collect::<Vec<_>>()
                        .join("/"),
                    size: meta.len(),
                });
            }
        }
    }
    found.sort_by(|a, b| a.relative.cmp(&b.relative));
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_share_path_starts_at_the_titles_own_folder() {
        for (path, short) in [
            (
                "Media/TV/Dark/Season 1/Dark S01E01.mkv",
                "Dark/Season 1/Dark S01E01.mkv",
            ),
            ("TV Shows/Dark.S01E01.mkv", "Dark.S01E01.mkv"),
            ("Films/Action/Heat (1995).mkv", "Heat (1995).mkv"),
            (
                "Films/Action/Heat (1995)/movie.mkv",
                "Heat (1995)/movie.mkv",
            ),
            ("Films/Heat/Heat 1080p.mkv", "Heat/Heat 1080p.mkv"),
            ("Films/Heat (1995)/Extras/x.mkv", "Heat (1995)/Extras/x.mkv"),
            ("Heat (1995).mkv", "Heat (1995).mkv"),
        ] {
            assert_eq!(title_path(path), short, "{path}");
        }
    }

    const GB: u64 = 1024 * 1024 * 1024;

    fn found(relative: &str) -> Found {
        Found {
            relative: relative.to_owned(),
            size: GB,
        }
    }

    #[test]
    fn reads_ids_in_names() {
        assert_eq!(
            id_hints("Game of Thrones (2011) {tmdb-1399}"),
            (Some(1399), None, "Game of Thrones (2011)".to_owned())
        );
        assert_eq!(
            id_hints("Alien [imdbid-tt0078748]").1,
            Some("tt0078748".to_owned())
        );
        assert_eq!(id_hints("Plain Name").0, None);
    }

    #[test]
    fn groups_a_series_folder() {
        let files = [
            found("Doctor Who (2005)/Season 1/Doctor.Who.2005.S01E02.mkv"),
            found("Doctor Who (2005)/Season 1/Doctor.Who.2005.S01E01.mkv"),
            found("Doctor Who (2005)/Season 1/Doctor.Who.2005.S01E10.mkv"),
            found("Doctor Who (2005)/Extras/Making Of.mkv"),
            found("Doctor Who (2005)/Season 1/sample-s01e03.mkv"),
            found("Doctor Who (2005)/Season 1/notes.nfo"),
            found("Mr. Robot {tmdb-62560}/Mr.Robot.S02E01.mkv"),
        ];
        let groups = group(FolderKind::Series, &files);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].name, "Doctor Who");
        assert_eq!(groups[0].year, Some(2005));
        assert_eq!(
            groups[0]
                .videos
                .iter()
                .map(|(k, _, _)| k.as_str())
                .collect::<Vec<_>>(),
            vec!["1:1", "1:2", "1:10"]
        );
        // Dots read as spaces; the TMDB match brings the real name.
        assert_eq!(groups[1].name, "Mr Robot");
        assert_eq!(groups[1].tmdb_id, Some(62560));
    }

    #[test]
    fn groups_films_and_mixed_folders() {
        let films = [
            found("Alien (1979)/Alien.1979.1080p.BluRay.mkv"),
            found("Heat.1995.2160p.mkv"),
            found("Heat.1995.2160p.sample.mkv"),
        ];
        let groups = group(FolderKind::Films, &films);
        assert_eq!(
            groups
                .iter()
                .map(|g| (g.name.as_str(), g.year, g.kind))
                .collect::<Vec<_>>(),
            vec![
                ("Alien", Some(1979), TitleKind::Movie),
                ("Heat", Some(1995), TitleKind::Movie)
            ]
        );
        let mixed = [
            found("The Office (US)/The.Office.US.S02E05.mkv"),
            found("Heat (1995)/Heat.mkv"),
        ];
        let kinds: Vec<_> = group(FolderKind::Mixed, &mixed)
            .iter()
            .map(|g| g.kind)
            .collect();
        assert_eq!(kinds, vec![TitleKind::Series, TitleKind::Movie]);
    }

    #[test]
    fn skips_small_files() {
        let tiny = Found {
            relative: "Show/Show.S01E01.mkv".to_owned(),
            size: 1024,
        };
        assert_eq!(group(FolderKind::Series, &[tiny]), Vec::new());
    }

    #[test]
    fn matches_only_the_same_title() {
        assert!(confident_match(
            "Doctor Who",
            Some(2005),
            "Doctor Who",
            Some(2005)
        ));
        assert!(confident_match("Office", None, "The Office", Some(2005)));
        assert!(confident_match("Law & Order", None, "Law and Order", None));
        assert!(!confident_match(
            "Doctor Who",
            Some(2005),
            "Doctor Who",
            Some(1963)
        ));
        assert!(!confident_match("Alien", Some(1979), "Aliens", Some(1986)));
    }

    #[test]
    fn scans_a_folder_tree() -> std::io::Result<()> {
        let root = std::env::temp_dir().join(format!("sajilo-scan-{}", std::process::id()));
        std::fs::create_dir_all(root.join("Show/.hidden"))?;
        std::fs::write(root.join("Show/Show.S01E01.mkv"), b"x")?;
        std::fs::write(root.join("Show/.hidden/Show.S01E02.mkv"), b"x")?;
        std::fs::write(root.join("Show/readme.txt"), b"x")?;
        let found = scan(&root)?;
        std::fs::remove_dir_all(&root)?;
        assert_eq!(
            found,
            vec![Found {
                relative: "Show/Show.S01E01.mkv".to_owned(),
                size: 1
            }]
        );
        assert!(scan(&root).is_err());
        Ok(())
    }
}
