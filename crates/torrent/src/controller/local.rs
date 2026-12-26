//! The viewer's own folders: scanning them into the library, matching their
//! titles on TMDB, and playing the files.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::library::{LocalFile, Title, TitleKind, now_secs};
use crate::local::{self, Folder, Group};
use crate::metadata::{self, Kind, Metadata};

use super::{CatalogReply, Controller};

/// How often folders are looked at again for new and removed files.
pub(super) const RESCAN_EVERY: Duration = Duration::from_secs(30 * 60);

/// One folder's scan: its titles, or why it couldn't be read.
pub(super) struct Scanned {
    pub folder: Folder,
    pub groups: Result<Vec<Group>, String>,
}

/// A TMDB answer for a title made from files.
pub(super) struct LocalMatch {
    pub title_id: String,
    pub name: String,
    pub year: Option<u16>,
    pub hint: Option<u64>,
    pub found: anyhow::Result<Option<Metadata>>,
}

/// What to ask TMDB about a title made from files.
pub(super) struct Lookup {
    pub(super) kind: TitleKind,
    pub(super) name: String,
    pub(super) year: Option<u16>,
    /// The TMDB id it must turn out to be, when known.
    pub(super) hint: Option<u64>,
    pub(super) seasons: Vec<u32>,
}

/// A stable id for a title known only by its files' name.
pub(super) fn local_id(kind: TitleKind, name: &str, year: Option<u16>) -> String {
    let slug: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .split('-')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    let year = year.map(|y| format!("-{y}")).unwrap_or_default();
    format!("folder:{}:{slug}{year}", kind.tmdb())
}

impl Controller {
    /// Looks through every folder again, off the async runtime.
    pub(super) fn scan_folders(&mut self) {
        self.last_scan = Instant::now();
        if self.scanning {
            return;
        }
        let folders = self.library.settings.folders.clone();
        if folders.is_empty() {
            self.on_scanned(Vec::new());
            return;
        }
        self.scanning = true;
        let tx = self.catalog_tx.clone();
        tokio::task::spawn_blocking(move || {
            let scanned = folders
                .into_iter()
                .map(|folder| {
                    let groups = local::scan(&folder.path)
                        .map(|files| local::group(folder.kind, &files))
                        .map_err(|e| crate::plain::why(&anyhow::Error::from(e)));
                    Scanned { folder, groups }
                })
                .collect();
            let _closed_receiver_is_fine = tx.blocking_send(CatalogReply::Scanned(scanned));
        });
    }

    /// Rescans now and then, so new files show up on their own.
    pub(super) fn rescan_when_due(&mut self) {
        if !self.library.settings.folders.is_empty() && self.last_scan.elapsed() >= RESCAN_EVERY {
            self.scan_folders();
        }
    }

    /// Puts what the folders hold into the library. A folder that can't be
    /// read (drive unplugged, share not mounted) keeps its titles as they were.
    pub(super) fn on_scanned(&mut self, scanned: Vec<Scanned>) {
        self.scanning = false;
        let roots: Vec<PathBuf> = self
            .library
            .settings
            .folders
            .iter()
            .map(|f| f.path.clone())
            .collect();
        // A folder taken out of Settings takes its files out of the library.
        self.library.files.retain(|f| roots.contains(&f.root));
        self.offline_roots.clear();
        for Scanned { folder, groups } in scanned {
            let groups = match groups {
                Ok(groups) => groups,
                Err(e) => {
                    tracing::info!(folder = %folder.path.display(), error = %e, "folder not reachable");
                    self.offline_roots.insert(folder.path);
                    continue;
                }
            };
            let (old, kept): (Vec<LocalFile>, Vec<LocalFile>) =
                std::mem::take(&mut self.library.files)
                    .into_iter()
                    .partition(|f| f.root == folder.path);
            self.library.files = kept;
            for group in groups {
                let id = self.local_title(&group, &folder.path, &old);
                for (key, relative, size) in &group.videos {
                    self.library.files.push(LocalFile {
                        root: folder.path.clone(),
                        path: folder.path.join(relative),
                        location: None,
                        server_id: None,
                        item_id: None,
                        title_id: id.clone(),
                        key: key.clone(),
                        size: *size,
                    });
                    // Known keys join the title's watch order.
                    if let Some(title) = self.library.title_mut(&id) {
                        title.progress.entry(key.clone()).or_default();
                    }
                }
                let seasons = group
                    .videos
                    .iter()
                    .filter_map(|(k, _, _)| k.split_once(':')?.0.parse().ok())
                    .collect();
                self.request_local_metadata(
                    &id,
                    Lookup {
                        kind: group.kind,
                        name: group.name.clone(),
                        year: group.year,
                        hint: group.tmdb_id,
                        seasons,
                    },
                );
            }
        }
        self.dirty = true;
        self.publish();
    }

    /// The title a group of files belongs to, made if it is new. Files seen
    /// before keep the title they were matched to.
    fn local_title(&mut self, group: &Group, root: &std::path::Path, old: &[LocalFile]) -> String {
        let known = old.iter().find(|f| {
            group
                .videos
                .iter()
                .any(|(_, rel, _)| root.join(rel) == f.path)
                && self.library.title(&f.title_id).is_some()
        });
        if let Some(file) = known {
            return file.title_id.clone();
        }
        let id = group.tmdb_id.map_or_else(
            || local_id(group.kind, &group.name, group.year),
            |tmdb| format!("tmdb:{}:{tmdb}", group.kind.tmdb()),
        );
        if self.library.title(&id).is_none() {
            self.library.titles.push(Title {
                id: id.clone(),
                kind: group.kind,
                name: group.name.clone(),
                imdb_id: group.imdb_id.clone(),
                added_at: now_secs(),
                ..Title::default()
            });
        }
        id
    }

    /// Asks TMDB (or the free sources) what a folder's title is, once.
    pub(super) fn request_local_metadata(&mut self, id: &str, lookup: Lookup) {
        let has = self
            .library
            .title(id)
            .is_some_and(|t| t.metadata.is_some() || t.needs_match);
        if has || !self.meta_requested.insert(id.to_owned()) {
            return;
        }
        let key = metadata::tmdb_key(&self.library.settings.tmdb_api_key);
        let kind = match lookup.kind {
            TitleKind::Movie => Kind::Movie,
            TitleKind::Series => Kind::Tv,
        };
        let Lookup {
            name,
            year,
            hint,
            mut seasons,
            ..
        } = lookup;
        seasons.sort_unstable();
        seasons.dedup();
        let (tx, title_id) = (self.catalog_tx.clone(), id.to_owned());
        tokio::spawn(async move {
            let found = super::find_metadata(key.as_deref(), &name, year, kind, &seasons).await;
            let reply = LocalMatch {
                title_id,
                name,
                year,
                hint,
                found,
            };
            let _closed_receiver_is_fine =
                tx.send(CatalogReply::LocalMetadata(Box::new(reply))).await;
        });
    }

    /// Takes TMDB's answer only when it is clearly the same title; otherwise the
    /// title waits under Needs a match.
    pub(super) fn on_local_metadata(&mut self, reply: LocalMatch) {
        let LocalMatch {
            title_id,
            name,
            year,
            hint,
            found,
        } = reply;
        let found = match found {
            Ok(Some(found)) => found,
            Ok(None) => {
                if let Some(title) = self.library.title_mut(&title_id) {
                    title.needs_match = hint.is_none();
                }
                return;
            }
            Err(e) => {
                tracing::info!(title = %name, error = format!("{e:#}"), "matching a folder");
                return;
            }
        };
        let confident = hint.map_or_else(
            || local::confident_match(&name, year, &found.title, found.year),
            |tmdb| found.tmdb_id == Some(tmdb),
        );
        let Some(title) = self.library.title_mut(&title_id) else {
            return;
        };
        if !confident {
            title.needs_match = hint.is_none();
            self.dirty = true;
            self.publish();
            return;
        }
        title.needs_match = false;
        if !found.title.is_empty() {
            found.title.clone_into(&mut title.name);
        }
        if found.imdb_id.is_some() {
            title.imdb_id.clone_from(&found.imdb_id);
        }
        let kind = title.kind;
        let tmdb_id = found.tmdb_id;
        title.metadata = Some(found);
        if let Some(tmdb) = tmdb_id
            && title_id.starts_with("folder:")
        {
            self.rekey_local(&title_id, &format!("tmdb:{}:{tmdb}", kind.tmdb()));
        }
        self.dirty = true;
        self.publish();
    }

    /// Fix match: the viewer says which TMDB title `title_id` is. Its files,
    /// progress and lists move to that title, and its details are fetched again.
    pub(super) fn fix_match(&mut self, title_id: &str, to: &str, name: &str, year: Option<u16>) {
        let Some((kind, tmdb)) = parse_tmdb_id(to) else {
            return;
        };
        if let Some(title) = self.library.title_mut(title_id) {
            title.metadata = None;
            title.needs_match = false;
            title.kind = kind;
            name.clone_into(&mut title.name);
        }
        self.rekey_local(title_id, to);
        if let Some(title) = self.library.title_mut(to) {
            title.metadata = None;
            title.needs_match = false;
        }
        self.meta_requested.remove(to);
        let seasons = self
            .library
            .files
            .iter()
            .filter(|f| f.title_id == to)
            .filter_map(|f| f.key.split_once(':')?.0.parse().ok())
            .collect();
        self.request_local_metadata(
            to,
            Lookup {
                kind,
                name: name.to_owned(),
                year,
                hint: Some(tmdb),
                seasons,
            },
        );
        self.dirty = true;
        self.publish();
    }

    /// Gives a title made from files its TMDB id, joining the title of that id
    /// if the library already has one (from a torrent, say).
    pub(super) fn rekey_local(&mut self, old: &str, new: &str) {
        if old == new {
            return;
        }
        let Some(index) = self.library.titles.iter().position(|t| t.id == old) else {
            return;
        };
        if let Some(target) = self.library.titles.iter().position(|t| t.id == new) {
            let gone = self.library.titles.remove(index);
            let target = if target > index { target - 1 } else { target };
            let merged = &mut self.library.titles[target];
            for (key, progress) in gone.progress {
                merged.progress.entry(key).or_default().merge(progress);
            }
            merged.last_watched_at = merged.last_watched_at.max(gone.last_watched_at);
            merged.added_at = merged.added_at.min(gone.added_at);
            if merged.metadata.is_none() {
                merged.metadata = gone.metadata;
            }
        } else {
            new.clone_into(&mut self.library.titles[index].id);
        }
        for file in &mut self.library.files {
            if file.title_id == old {
                new.clone_into(&mut file.title_id);
            }
        }
        for download in &mut self.library.downloads {
            if download.title_id == old {
                new.clone_into(&mut download.title_id);
            }
        }
    }

    /// Plays one of the viewer's own files.
    pub(super) fn play_file(&mut self, title_id: &str, key: &str) -> anyhow::Result<()> {
        let Some(file) = self
            .library
            .files
            .iter()
            .find(|f| f.title_id == title_id && f.key == key)
            .cloned()
        else {
            anyhow::bail!("that video isn't in your folders any more");
        };
        match file.location() {
            crate::library::Location::Path(path) => {
                if !path.exists() {
                    anyhow::bail!(
                        "can't reach {}; is the drive or share connected?",
                        file.root.display()
                    );
                }
                let Some(title) = self.library.title(title_id).cloned() else {
                    anyhow::bail!("that title isn't in the library");
                };
                self.load_direct(&title, key, &path.to_string_lossy())
            }
            crate::library::Location::Url(url) => {
                let Some(title) = self.library.title(title_id).cloned() else {
                    anyhow::bail!("that title isn't in the library");
                };
                self.load_direct(&title, key, &url)
            }
        }
    }

    /// Whether a title has a file of `key` in the viewer's folders.
    fn has_file(&self, title_id: &str, key: &str) -> bool {
        self.library
            .files
            .iter()
            .any(|f| f.title_id == title_id && f.key == key)
    }

    /// The episode after `key` that the viewer's folders have, when `key` was
    /// one of their files too.
    pub(super) fn next_file(&self, title_id: &str, key: &str) -> Option<String> {
        if !self.has_file(title_id, key) {
            return None;
        }
        let title = self.library.title(title_id)?;
        let order = crate::library::watch::watch_order(title, self.library.downloads_of(title_id));
        let at = order.iter().position(|k| k == key)?;
        order[at + 1..]
            .iter()
            .find(|k| self.has_file(title_id, k))
            .cloned()
    }
}

/// The kind and TMDB number in an id like `tmdb:tv:1399`.
fn parse_tmdb_id(id: &str) -> Option<(TitleKind, u64)> {
    let mut parts = id.split(':');
    if parts.next()? != "tmdb" {
        return None;
    }
    let kind = match parts.next()? {
        "tv" => TitleKind::Series,
        "movie" => TitleKind::Movie,
        _ => return None,
    };
    Some((kind, parts.next()?.parse().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_tmdb_ids() {
        assert_eq!(
            parse_tmdb_id("tmdb:tv:1399"),
            Some((TitleKind::Series, 1399))
        );
        assert_eq!(
            parse_tmdb_id("tmdb:movie:603"),
            Some((TitleKind::Movie, 603))
        );
        assert_eq!(parse_tmdb_id("tt0944947"), None);
        assert_eq!(parse_tmdb_id("tmdb:person:1"), None);
    }

    #[test]
    fn local_ids_are_stable_slugs() {
        assert_eq!(
            local_id(TitleKind::Series, "Doctor Who", Some(2005)),
            "folder:tv:doctor-who-2005"
        );
        assert_eq!(
            local_id(TitleKind::Movie, "Mr. Robot: Who?", None),
            "folder:movie:mr-robot-who"
        );
    }
}
