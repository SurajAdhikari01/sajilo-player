//! Finding streams for a title and playing the one the viewer picks.

use crate::engine::Engine;
use crate::indexer;
use crate::library::now_secs;

use super::{
    CatalogReply, ChoiceFile, Controller, FileChoice, StreamRequest, StreamTarget, StreamsView,
    episode_label,
};

impl Controller {
    pub(super) fn find_streams(&mut self, request: StreamRequest) {
        let title = self
            .library
            .title(&request.title.id)
            .cloned()
            .unwrap_or(request.title);
        let imdb_id = title
            .imdb_id
            .clone()
            .or_else(|| title.id.starts_with("tt").then(|| title.id.clone()));
        let target = crate::streams::Target {
            kind: title.kind,
            name: title.name.clone(),
            year: title.metadata.as_ref().and_then(|m| m.year),
            imdb_id,
            episode: crate::library::parse_episode_key(&request.video_key),
        };
        let video_id = target.video_id().unwrap_or_default();
        let addons: Vec<crate::streams::AddonTarget> = self
            .addons
            .serving("stream", title.kind.stremio(), &video_id)
            .map(|a| crate::streams::AddonTarget {
                name: a.manifest.name.clone(),
                base: a.base(),
                allow_local: a.allow_local,
            })
            .collect();
        let indexers = indexer::sources(&self.library.settings.indexers);
        self.streams = StreamsView {
            title_id: title.id.clone(),
            video_key: request.video_key.clone(),
            loading: true,
            candidates: self.local_candidates(&title.id, &request.video_key),
            ..StreamsView::default()
        };
        let (tx, title_id, key) = (self.catalog_tx.clone(), title.id, request.video_key);
        tokio::spawn(async move {
            let found = crate::streams::find(&target, addons, indexers).await;
            let _closed_receiver_is_fine =
                tx.send(CatalogReply::Streams(title_id, key, found)).await;
        });
    }

    /// Torrents already in the library that hold this video.
    pub(super) fn local_candidates(
        &self,
        title_id: &str,
        video_key: &str,
    ) -> Vec<crate::streams::Candidate> {
        self.library
            .downloads
            .iter()
            .filter(|d| d.title_id == title_id)
            .filter_map(|d| {
                let file = d.file_for(video_key)?;
                (!d.deleted.contains(&file)).then(|| crate::streams::Candidate {
                    title: d.name.clone(),
                    detail: String::new(),
                    sources: vec!["My Library".to_owned()],
                    source: crate::streams::Source::Torrent {
                        infohash: Some(d.id.clone()),
                        link: d.source.clone(),
                        file_idx: Some(file),
                        trackers: Vec::new(),
                        season_pack: false,
                    },
                    quality: crate::streams::quality_of(&d.name),
                    size: None,
                    seeders: None,
                    local: true,
                    from_addon: false,
                    from_indexer: false,
                    binge_group: None,
                })
            })
            .collect()
    }

    pub(super) async fn play_stream(
        &mut self,
        request: StreamRequest,
        candidate: crate::streams::Candidate,
    ) -> anyhow::Result<()> {
        if self.library.title(&request.title.id).is_none() {
            self.library.titles.push(crate::library::Title {
                added_at: now_secs(),
                ..request.title.clone()
            });
            self.dirty = true;
        }
        let title = self
            .library
            .title(&request.title.id)
            .cloned()
            .unwrap_or_else(|| request.title.clone());
        match candidate.source {
            crate::streams::Source::Http { url } => {
                let allow_local = self
                    .addons
                    .addons
                    .iter()
                    .any(|a| a.allow_local && candidate.sources.contains(&a.manifest.name));
                self.play_direct(&title, &request.video_key, &url, allow_local)
                    .await
            }
            crate::streams::Source::Torrent {
                infohash,
                link,
                file_idx,
                ..
            } => {
                let target = StreamTarget {
                    title,
                    video_key: request.video_key,
                    file_idx,
                };
                self.streams.message = Some("Loading the torrent…".to_owned());
                // Already in the library: play from it.
                if let Some(hash) = infohash
                    && let Some(download) = self.library.download(&hash)
                {
                    let source = download.source.clone();
                    if self.loaded.contains_key(&hash) {
                        return self.finish_stream(&hash, &source, target).await;
                    }
                    self.stream_targets.insert(source, target);
                    return Ok(());
                }
                if link.starts_with("magnet:") {
                    self.add_stream_source(link, target);
                } else {
                    let tx = self.catalog_tx.clone();
                    tokio::spawn(async move {
                        let resolved = indexer::resolve(&link).await;
                        let _closed_receiver_is_fine = tx
                            .send(CatalogReply::StreamLink(Box::new(target), resolved))
                            .await;
                    });
                }
                Ok(())
            }
        }
    }

    /// Adds a stream's torrent; once it loads, `register` hands it to
    /// `finish_stream`.
    /// Adds a stream's torrent once its link has been followed.
    pub(super) async fn stream_link(
        &mut self,
        target: StreamTarget,
        resolved: anyhow::Result<indexer::Resolved>,
    ) -> anyhow::Result<()> {
        let source = match resolved {
            Ok(indexer::Resolved::Magnet(magnet)) => magnet,
            Ok(indexer::Resolved::Torrent(bytes)) => self.save_torrent(&bytes).await?,
            Err(e) => {
                self.streams.message = Some(format!("Couldn't load that stream: {e:#}"));
                return Ok(());
            }
        };
        self.add_stream_source(source, target);
        Ok(())
    }

    /// Shows what a stream search found, with the library's own copies first.
    pub(super) fn streams_found(
        &mut self,
        title_id: &str,
        video_key: &str,
        found: crate::streams::Found,
    ) {
        if self.streams.title_id != title_id || self.streams.video_key != video_key {
            return;
        }
        let mut candidates = self.local_candidates(title_id, video_key);
        candidates.extend(found.candidates);
        let mut candidates = crate::streams::merge(candidates);
        crate::streams::rank(&mut candidates);
        self.streams.candidates = candidates;
        self.streams.failures = found.failures;
        self.streams.loading = false;
    }

    pub(super) fn add_stream_source(&mut self, source: String, target: StreamTarget) {
        let known = self.show_for_source(&source).is_some();
        self.stream_targets.insert(source.clone(), target);
        if !known {
            self.adding.push(source.clone());
            self.spawn_add(source);
        }
    }

    /// Saves a downloaded `.torrent` in the data folder and returns its path.
    pub(super) async fn save_torrent(&self, bytes: &[u8]) -> anyhow::Result<String> {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        std::hash::Hash::hash(bytes, &mut hasher);
        let id = std::hash::Hasher::finish(&hasher);
        tokio::fs::create_dir_all(&self.torrents_dir).await?;
        let path = self.torrents_dir.join(format!("search-{id:016x}.torrent"));
        tokio::fs::write(&path, bytes).await?;
        Ok(path.to_string_lossy().into_owned())
    }

    /// Plays the stream's video from a loaded torrent: the file the source named,
    /// else the one whose name matches the episode, else the viewer picks it. The
    /// choice is remembered as the file's episode.
    pub(super) async fn finish_stream(
        &mut self,
        download_id: &str,
        source: &str,
        target: StreamTarget,
    ) -> anyhow::Result<()> {
        let Some(handle) = self.loaded.get(download_id).map(|l| l.handle.clone()) else {
            return Ok(());
        };
        let all = Engine::videos(&handle)?;
        let file = target
            .file_idx
            .filter(|f| all.iter().any(|v| v.file_id == *f))
            .or_else(|| {
                self.library
                    .download(download_id)
                    .and_then(|d| d.file_for(&target.video_key))
            });
        let Some(file) = file else {
            // Messy names: ask which file it is.
            self.streams.message = Some(format!(
                "Couldn't tell which file is {}; pick it.",
                episode_label(&target.video_key)
            ));
            let choice = FileChoice {
                source: source.to_owned(),
                name: handle.name().unwrap_or_else(|| download_id.to_owned()),
                preselected: Vec::new(),
                files: all
                    .iter()
                    .map(|v| ChoiceFile {
                        file_id: v.file_id,
                        path: v.path.clone(),
                        episode: v.number.map(|_| v.label()),
                        len: v.len,
                    })
                    .collect(),
            };
            self.choosing.retain(|(c, _)| c.source != source);
            self.choosing.push((choice, handle));
            self.stream_targets.insert(source.to_owned(), target);
            return Ok(());
        };
        if let Some(download) = self.library.download_mut(download_id) {
            if download.video_key(file) != target.video_key {
                download.overrides.insert(file, target.video_key.clone());
            }
            if let Some(kept) = download.files.as_mut() {
                kept.insert(file);
            }
            self.dirty = true;
        }
        // The kept videos may have changed.
        let kept = self
            .library
            .download(download_id)
            .and_then(|d| d.files.clone());
        if let Some(loaded) = self.loaded.get_mut(download_id) {
            loaded.videos = all
                .into_iter()
                .filter(|v| kept.as_ref().is_none_or(|k| k.contains(&v.file_id)))
                .collect();
        }
        self.streams.message = None;
        self.play(download_id, file).await
    }
}
