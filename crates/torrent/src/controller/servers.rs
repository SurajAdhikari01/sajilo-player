//! Media server (Jellyfin / Emby) connection and library sync.

use std::path::PathBuf;

use crate::library::{
    LocalFile, Location, MOVIE_KEY, Progress, Title, TitleKind, episode_key, now_secs,
};
use crate::mediaserver::{MediaServer, ServerKind, jellyfin};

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
                let server = jellyfin::authenticate(kind, &url, &username, &password).await?;
                sync_one(&server, true).await
            }
            .await;
            let _ = tx.send(CatalogReply::MediaServerSync(res)).await;
        });
    }

    pub(super) fn remove_media_server(&mut self, id: &str) {
        self.library.settings.servers.retain(|s| s.id != id);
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
