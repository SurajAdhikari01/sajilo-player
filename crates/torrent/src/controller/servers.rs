//! Media server (Jellyfin / Emby) connection and library sync.

use std::path::PathBuf;

use crate::library::{
    LocalFile, Location, MOVIE_KEY, Progress, Title, TitleKind, episode_key, now_secs,
};
use crate::mediaserver::{MediaServer, ServerKind, jellyfin, plex};

use super::{CatalogReply, Controller};

pub(super) struct ServerSyncOutcome {
    pub server: Option<MediaServer>,
    pub files: Vec<LocalFile>,
    pub titles: Vec<ServerSyncTitle>,
}

pub(super) struct ServerSyncTitle {
    pub id: String,
    pub kind: TitleKind,
    pub name: String,
    pub imdb_id: Option<String>,
    pub progress: Vec<(String, Progress)>,
}

impl Controller {
    pub(super) fn add_media_server(
        &mut self,
        kind: ServerKind,
        url: String,
        username: String,
        password: String,
    ) {
        if self.servers_busy {
            return;
        }
        self.servers_busy = true;
        self.servers_message = Some(format!("Connecting to {}…", kind.name()));
        let tx = self.catalog_tx.clone();
        tokio::spawn(async move {
            let res = async {
                let server = match kind {
                    ServerKind::Jellyfin | ServerKind::Emby => {
                        jellyfin::authenticate(kind, &url, &username, &password).await?
                    }
                    ServerKind::Plex => {
                        let clean = url.trim().trim_end_matches('/').to_owned();
                        anyhow::ensure!(!clean.is_empty(), "Plex server URL is required");
                        anyhow::ensure!(!password.trim().is_empty(), "X-Plex-Token is required");
                        MediaServer {
                            id: format!("plex:{clean}"),
                            kind: ServerKind::Plex,
                            name: if username.trim().is_empty() {
                                "Plex".to_owned()
                            } else {
                                username.trim().to_owned()
                            },
                            url: clean,
                            user_id: String::new(),
                            token: password.trim().to_owned(),
                        }
                    }
                };
                sync_one(&server, true).await
            }
            .await;
            let _ = tx.send(CatalogReply::MediaServerSync(res)).await;
        });
    }

    pub(super) fn start_plex_auth(&mut self) {
        if self.servers_busy {
            return;
        }
        self.servers_busy = true;
        self.servers_message = Some("Requesting Plex PIN…".to_owned());
        let tx = self.catalog_tx.clone();
        tokio::spawn(async move {
            let res = plex::start_pin_auth("sajilo-desktop")
                .await
                .map_err(|e| format!("{e:#}"));
            let _ = tx.send(CatalogReply::PlexPin(res)).await;
        });
    }

    pub(super) fn poll_plex_auth(&mut self) {
        let Some(pin) = self.plex_pending.clone() else {
            return;
        };
        if self.servers_busy {
            return;
        }
        self.servers_busy = true;
        self.servers_message = Some("Checking Plex authorization…".to_owned());
        let tx = self.catalog_tx.clone();
        tokio::spawn(async move {
            let res = async {
                let Some(token) = plex::poll_pin_auth("sajilo-desktop", pin.id).await? else {
                    return Ok(Vec::new());
                };
                plex::discover_servers("sajilo-desktop", &token).await
            }
            .await
            .map_err(|e| format!("{e:#}"));
            let _ = tx.send(CatalogReply::PlexAuthed(res)).await;
        });
    }

    pub(super) fn finish_plex_pin(&mut self, result: Result<plex::PlexPin, String>) {
        self.servers_busy = false;
        match result {
            Ok(pin) => {
                self.servers_message = Some(format!(
                    "Enter Plex PIN {} in your browser, then click Check.",
                    pin.code
                ));
                self.plex_pending = Some(pin);
            }
            Err(e) => self.servers_message = Some(format!("Plex auth failed: {e}")),
        }
    }

    pub(super) fn finish_plex_authed(&mut self, result: Result<Vec<MediaServer>, String>) {
        self.servers_busy = false;
        match result {
            Ok(servers) if servers.is_empty() => {
                self.servers_message = Some(
                    "Plex sign-in is still pending; complete it in your browser first.".to_owned(),
                );
            }
            Ok(servers) => {
                self.plex_pending = None;
                let count = servers.len();
                for srv in servers {
                    self.library.settings.servers.retain(|s| s.id != srv.id);
                    self.library.settings.servers.push(srv);
                }
                self.dirty = true;
                self.servers_message = Some(format!("Connected {count} Plex server(s); syncing…"));
                self.sync_media_servers();
            }
            Err(e) => self.servers_message = Some(format!("Plex auth failed: {e}")),
        }
    }

    pub(super) fn remove_media_server(&mut self, id: &str) {
        self.library.settings.servers.retain(|s| s.id != id);
        self.library
            .files
            .retain(|f| f.server_id.as_deref() != Some(id));
        self.servers_message = None;
        self.dirty = true;
    }

    pub(super) fn add_webdav_share(
        &mut self,
        name: &str,
        url: &str,
        username: &str,
        password: String,
    ) {
        if self.servers_busy {
            return;
        }
        let clean_url = url.trim().trim_end_matches('/').to_owned();
        let share = crate::webdav::WebDavShare {
            id: format!("webdav:{clean_url}"),
            name: if name.trim().is_empty() {
                clean_url.clone()
            } else {
                name.trim().to_owned()
            },
            url: clean_url,
            username: username.trim().to_owned(),
            password,
        };
        self.library
            .settings
            .webdav_shares
            .retain(|s| s.id != share.id);
        self.library.settings.webdav_shares.push(share.clone());
        self.dirty = true;
        self.servers_busy = true;
        self.servers_message = Some(format!("Scanning {}…", share.name));
        let tx = self.catalog_tx.clone();
        tokio::spawn(async move {
            let res = sync_webdav(&share).await;
            let _ = tx.send(CatalogReply::MediaServerSync(res)).await;
        });
    }

    pub(super) fn remove_webdav_share(&mut self, id: &str) {
        self.library.settings.webdav_shares.retain(|s| s.id != id);
        self.library
            .files
            .retain(|f| f.server_id.as_deref() != Some(id));
        self.servers_message = None;
        self.dirty = true;
    }

    pub(super) fn sync_media_servers(&mut self) {
        if self.servers_busy || self.library.settings.servers.is_empty() {
            return;
        }
        self.servers_busy = true;
        self.servers_message = Some("Syncing media servers…".to_owned());
        let servers = self.library.settings.servers.clone();
        let tx = self.catalog_tx.clone();
        tokio::spawn(async move {
            for server in servers {
                let res = sync_one(&server, false).await;
                let _ = tx.send(CatalogReply::MediaServerSync(res)).await;
            }
        });
    }

    pub(super) fn finish_media_server_sync(&mut self, result: anyhow::Result<ServerSyncOutcome>) {
        self.servers_busy = false;
        match result {
            Ok(outcome) => {
                if let Some(server) = outcome.server {
                    self.library.settings.servers.retain(|s| s.id != server.id);
                    self.library.settings.servers.push(server);
                }
                let server_ids: std::collections::HashSet<String> = outcome
                    .files
                    .iter()
                    .filter_map(|f| f.server_id.clone())
                    .collect();
                if !server_ids.is_empty() {
                    self.library.files.retain(|f| {
                        f.server_id
                            .as_deref()
                            .is_none_or(|id| !server_ids.contains(id))
                    });
                }
                let file_count = outcome.files.len();
                self.library.files.extend(outcome.files);

                for st in outcome.titles {
                    if self.library.title(&st.id).is_none() {
                        self.library.titles.push(Title {
                            id: st.id.clone(),
                            kind: st.kind,
                            name: st.name,
                            imdb_id: st.imdb_id,
                            added_at: now_secs(),
                            ..Title::default()
                        });
                    }
                    if let Some(title) = self.library.title_mut(&st.id) {
                        for (key, prog) in st.progress {
                            title
                                .progress
                                .entry(key)
                                .and_modify(|p| p.merge(prog.clone()))
                                .or_insert(prog);
                        }
                    }
                }
                self.dirty = true;
                self.servers_message = Some(format!("Synced {file_count} videos"));
            }
            Err(err) => {
                self.servers_message = Some(format!("Media server error: {err:#}"));
            }
        }
    }
}

async fn sync_one(server: &MediaServer, include_server: bool) -> anyhow::Result<ServerSyncOutcome> {
    if server.kind == ServerKind::Plex {
        return sync_plex(server, include_server).await;
    }
    let items = jellyfin::list_items(server).await?;
    let mut files = Vec::new();
    let mut titles = Vec::new();
    let now = now_secs();

    for item in items {
        let mut progress = Vec::new();
        match item.kind {
            TitleKind::Movie => {
                let url = jellyfin::direct_play_url(server, &item.item_id);
                files.push(LocalFile {
                    root: PathBuf::from(&server.id),
                    path: PathBuf::from(&item.item_id),
                    location: Some(Location::Url(url)),
                    server_id: Some(server.id.clone()),
                    item_id: Some(item.item_id.clone()),
                    title_id: item.title_id.clone(),
                    key: MOVIE_KEY.to_owned(),
                    size: 0,
                });
                if item.played || item.position_secs > 0.0 {
                    progress.push((
                        MOVIE_KEY.to_owned(),
                        Progress {
                            watched: item.played,
                            position_secs: item.position_secs,
                            last_watched_at: now,
                            ..Progress::default()
                        },
                    ));
                }
            }
            TitleKind::Series => {
                if let Ok(episodes) = jellyfin::list_episodes(server, &item.item_id).await {
                    for ep in episodes {
                        let key = episode_key(ep.season, ep.episode);
                        let url = jellyfin::direct_play_url(server, &ep.item_id);
                        files.push(LocalFile {
                            root: PathBuf::from(&server.id),
                            path: PathBuf::from(&ep.item_id),
                            location: Some(Location::Url(url)),
                            server_id: Some(server.id.clone()),
                            item_id: Some(ep.item_id),
                            title_id: item.title_id.clone(),
                            key: key.clone(),
                            size: 0,
                        });
                        if ep.played || ep.position_secs > 0.0 {
                            progress.push((
                                key,
                                Progress {
                                    watched: ep.played,
                                    position_secs: ep.position_secs,
                                    last_watched_at: now,
                                    ..Progress::default()
                                },
                            ));
                        }
                    }
                }
            }
        }
        titles.push(ServerSyncTitle {
            id: item.title_id,
            kind: item.kind,
            name: item.name,
            imdb_id: item.imdb_id,
            progress,
        });
    }

    Ok(ServerSyncOutcome {
        server: include_server.then(|| server.clone()),
        files,
        titles,
    })
}

async fn sync_plex(
    server: &MediaServer,
    include_server: bool,
) -> anyhow::Result<ServerSyncOutcome> {
    let items = plex::list_items(server).await?;
    let mut files = Vec::new();
    let mut titles = Vec::new();
    let now = now_secs();

    for item in items {
        let mut progress = Vec::new();
        match item.kind {
            TitleKind::Movie => {
                if let Some(part_key) = &item.part_key {
                    let url = plex::direct_play_url(server, part_key);
                    files.push(LocalFile {
                        root: PathBuf::from(&server.id),
                        path: PathBuf::from(&item.rating_key),
                        location: Some(Location::Url(url)),
                        server_id: Some(server.id.clone()),
                        item_id: Some(item.rating_key.clone()),
                        title_id: item.title_id.clone(),
                        key: MOVIE_KEY.to_owned(),
                        size: 0,
                    });
                }
                if item.played || item.position_secs > 0.0 {
                    progress.push((
                        MOVIE_KEY.to_owned(),
                        Progress {
                            watched: item.played,
                            position_secs: item.position_secs,
                            last_watched_at: now,
                            ..Progress::default()
                        },
                    ));
                }
            }
            TitleKind::Series => {
                if let Ok(episodes) = plex::list_episodes(server, &item.rating_key).await {
                    for ep in episodes {
                        let key = episode_key(ep.season, ep.episode);
                        let url = plex::direct_play_url(server, &ep.part_key);
                        files.push(LocalFile {
                            root: PathBuf::from(&server.id),
                            path: PathBuf::from(&ep.rating_key),
                            location: Some(Location::Url(url)),
                            server_id: Some(server.id.clone()),
                            item_id: Some(ep.rating_key),
                            title_id: item.title_id.clone(),
                            key: key.clone(),
                            size: 0,
                        });
                        if ep.played || ep.position_secs > 0.0 {
                            progress.push((
                                key,
                                Progress {
                                    watched: ep.played,
                                    position_secs: ep.position_secs,
                                    last_watched_at: now,
                                    ..Progress::default()
                                },
                            ));
                        }
                    }
                }
            }
        }
        titles.push(ServerSyncTitle {
            id: item.title_id,
            kind: item.kind,
            name: item.name,
            imdb_id: item.imdb_id,
            progress,
        });
    }

    Ok(ServerSyncOutcome {
        server: include_server.then(|| server.clone()),
        files,
        titles,
    })
}

async fn sync_webdav(share: &crate::webdav::WebDavShare) -> anyhow::Result<ServerSyncOutcome> {
    let videos = crate::webdav::list_videos(share).await?;
    let found: Vec<crate::local::Found> = videos
        .iter()
        .map(|(path, size, _)| crate::local::Found {
            relative: path.to_string_lossy().into_owned(),
            size: *size,
        })
        .collect();
    let url_by_rel: std::collections::HashMap<String, String> = videos
        .into_iter()
        .map(|(path, _, url)| (path.to_string_lossy().into_owned(), url))
        .collect();
    let groups = crate::local::group(crate::local::FolderKind::Mixed, &found);
    let mut files = Vec::new();
    let mut titles = Vec::new();
    for group in groups {
        let title_id = format!("folder:{}:{}", group.kind.tmdb(), slug_of(&group.name));
        for (key, rel, size) in group.videos {
            if let Some(url) = url_by_rel.get(&rel) {
                files.push(LocalFile {
                    root: PathBuf::from(&share.id),
                    path: PathBuf::from(&rel),
                    location: Some(Location::Url(url.clone())),
                    server_id: Some(share.id.clone()),
                    item_id: None,
                    title_id: title_id.clone(),
                    key,
                    size,
                });
            }
        }
        titles.push(ServerSyncTitle {
            id: title_id,
            kind: group.kind,
            name: group.name,
            imdb_id: group.imdb_id,
            progress: Vec::new(),
        });
    }
    Ok(ServerSyncOutcome {
        server: None,
        files,
        titles,
    })
}

fn slug_of(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect::<String>()
        .trim_matches('-')
        .to_owned()
}
