//! Controller integration for Trakt (`B2`) and Simkl (`B3`) OAuth & sync.

use crate::library::{MOVIE_KEY, Title, episode_key, now_secs};
use crate::trackers::{SimklAuth, TrackerProgress, TraktAuth, merge_progress, simkl, trakt};

use super::view::TrackersView;
use super::{CatalogReply, Controller};

pub(super) enum TrackerReply {
    TraktCode(anyhow::Result<trakt::TraktDeviceCode>),
    TraktToken(anyhow::Result<Option<trakt::TraktToken>>),
    SimklPin(anyhow::Result<simkl::SimklPin>),
    SimklToken(anyhow::Result<Option<String>>),
    SyncDone {
        provider: &'static str,
        last_activity: Option<String>,
        items: anyhow::Result<Vec<TrackerProgress>>,
    },
}

impl Controller {
    pub(super) fn trackers_view(&self) -> TrackersView {
        TrackersView {
            trakt_connected: self
                .library
                .settings
                .trakt
                .as_ref()
                .is_some_and(|t| !t.access_token.is_empty()),
            simkl_connected: self
                .library
                .settings
                .simkl
                .as_ref()
                .is_some_and(|s| !s.access_token.is_empty()),
            trakt_code: self
                .trakt_pending
                .as_ref()
                .map(|c| (c.user_code.clone(), c.verification_url.clone())),
            simkl_code: self
                .simkl_pending
                .as_ref()
                .map(|p| (p.user_code.clone(), p.verification_url.clone())),
            status: self.tracker_status.clone(),
            busy: self.tracker_busy,
        }
    }

    pub(super) fn start_trakt_auth(&mut self, override_id: &str, override_secret: &str) {
        let Some(cid) = trakt::client_id(override_id) else {
            self.tracker_status =
                Some("Add a Trakt Client ID first (or set SAJILO_TRAKT_CLIENT_ID).".to_owned());
            return;
        };
        let auth = self
            .library
            .settings
            .trakt
            .get_or_insert_with(TraktAuth::default);
        if !override_id.trim().is_empty() {
            override_id.trim().clone_into(&mut auth.client_id);
        }
        if !override_secret.trim().is_empty() {
            override_secret.trim().clone_into(&mut auth.client_secret);
        }
        self.dirty = true;
        self.tracker_busy = true;
        self.tracker_status = Some("Requesting Trakt code…".to_owned());
        let tx = self.catalog_tx.clone();
        tokio::spawn(async move {
            let res = trakt::start_device_code(&cid).await;
            let _ = tx
                .send(CatalogReply::Tracker(TrackerReply::TraktCode(res)))
                .await;
        });
    }

    pub(super) fn poll_trakt_auth(&mut self) {
        let Some(pending) = self.trakt_pending.clone() else {
            return;
        };
        let (ov_id, ov_sec) = self.library.settings.trakt.as_ref().map_or(("", ""), |t| {
            (t.client_id.as_str(), t.client_secret.as_str())
        });
        let Some(cid) = trakt::client_id(ov_id) else {
            return;
        };
        let sec = trakt::client_secret(ov_sec);
        self.tracker_busy = true;
        let tx = self.catalog_tx.clone();
        tokio::spawn(async move {
            let res = trakt::poll_device_token(&cid, &sec, &pending.device_code).await;
            let _ = tx
                .send(CatalogReply::Tracker(TrackerReply::TraktToken(res)))
                .await;
        });
    }

    pub(super) fn start_simkl_auth(&mut self, override_id: &str) {
        let Some(cid) = simkl::client_id(override_id) else {
            self.tracker_status =
                Some("Add a Simkl Client ID first (or set SAJILO_SIMKL_CLIENT_ID).".to_owned());
            return;
        };
        let auth = self
            .library
            .settings
            .simkl
            .get_or_insert_with(SimklAuth::default);
        if !override_id.trim().is_empty() {
            override_id.trim().clone_into(&mut auth.client_id);
        }
        self.dirty = true;
        self.tracker_busy = true;
        self.tracker_status = Some("Requesting Simkl PIN…".to_owned());
        let tx = self.catalog_tx.clone();
        tokio::spawn(async move {
            let res = simkl::start_pin(&cid).await;
            let _ = tx
                .send(CatalogReply::Tracker(TrackerReply::SimklPin(res)))
                .await;
        });
    }

    pub(super) fn poll_simkl_auth(&mut self) {
        let Some(pending) = self.simkl_pending.clone() else {
            return;
        };
        let ov_id = self
            .library
            .settings
            .simkl
            .as_ref()
            .map_or("", |s| s.client_id.as_str());
        let Some(cid) = simkl::client_id(ov_id) else {
            return;
        };
        self.tracker_busy = true;
        let tx = self.catalog_tx.clone();
        tokio::spawn(async move {
            let res = simkl::poll_pin(&cid, &pending.user_code).await;
            let _ = tx
                .send(CatalogReply::Tracker(TrackerReply::SimklToken(res)))
                .await;
        });
    }

    pub(super) fn sync_trackers(&mut self) {
        if self.tracker_busy || self.private.is_some() || self.library.is_kids_profile() {
            return;
        }
        if let Some(t) = self.library.settings.trakt.clone()
            && !t.access_token.is_empty()
            && let Some(cid) = trakt::client_id(&t.client_id)
        {
            self.tracker_busy = true;
            self.tracker_status = Some("Syncing Trakt…".to_owned());
            let tx = self.catalog_tx.clone();
            tokio::spawn(async move {
                let res = trakt::sync_if_changed(&cid, &t.access_token, &t.last_activity).await;
                let reply = match res {
                    Ok(Some((act, limits, items))) => {
                        tracing::info!(
                            watchlist_limit = limits.watchlist_limit,
                            collection_limit = limits.collection_limit,
                            count = items.len(),
                            "Trakt sync complete"
                        );
                        TrackerReply::SyncDone {
                            provider: "Trakt",
                            last_activity: Some(act),
                            items: Ok(items),
                        }
                    }
                    Ok(None) => TrackerReply::SyncDone {
                        provider: "Trakt",
                        last_activity: None,
                        items: Ok(Vec::new()),
                    },
                    Err(e) => TrackerReply::SyncDone {
                        provider: "Trakt",
                        last_activity: None,
                        items: Err(e),
                    },
                };
                let _ = tx.send(CatalogReply::Tracker(reply)).await;
            });
        }
        if let Some(s) = self.library.settings.simkl.clone()
            && !s.access_token.is_empty()
            && let Some(cid) = simkl::client_id(&s.client_id)
        {
            self.tracker_busy = true;
            self.tracker_status = Some("Syncing Simkl…".to_owned());
            let tx = self.catalog_tx.clone();
            tokio::spawn(async move {
                let res = simkl::sync_if_changed(&cid, &s.access_token, &s.last_activity).await;
                let reply = match res {
                    Ok(Some((act, items))) => TrackerReply::SyncDone {
                        provider: "Simkl",
                        last_activity: Some(act),
                        items: Ok(items),
                    },
                    Ok(None) => TrackerReply::SyncDone {
                        provider: "Simkl",
                        last_activity: None,
                        items: Ok(Vec::new()),
                    },
                    Err(e) => TrackerReply::SyncDone {
                        provider: "Simkl",
                        last_activity: None,
                        items: Err(e),
                    },
                };
                let _ = tx.send(CatalogReply::Tracker(reply)).await;
            });
        }
    }

    pub(super) fn handle_tracker_reply(&mut self, reply: TrackerReply) {
        self.tracker_busy = false;
        match reply {
            TrackerReply::TraktCode(Ok(code)) => {
                self.tracker_status = Some(format!(
                    "Open {} and enter {}",
                    code.verification_url, code.user_code
                ));
                self.trakt_pending = Some(code);
            }
            TrackerReply::TraktCode(Err(e)) | TrackerReply::SimklPin(Err(e)) => {
                self.tracker_status = Some(format!("{e:#}"));
            }
            TrackerReply::TraktToken(Ok(Some(tok))) => {
                let auth = self
                    .library
                    .settings
                    .trakt
                    .get_or_insert_with(TraktAuth::default);
                auth.access_token = tok.access_token;
                auth.refresh_token = tok.refresh_token;
                auth.expires_at = now_secs().saturating_add(tok.expires_in);
                self.trakt_pending = None;
                self.tracker_status = Some("Connected to Trakt".to_owned());
                self.dirty = true;
            }
            TrackerReply::TraktToken(Ok(None)) => {
                self.tracker_status = Some("Waiting for Trakt approval…".to_owned());
            }
            TrackerReply::TraktToken(Err(e)) => {
                self.trakt_pending = None;
                self.tracker_status = Some(format!("{e:#}"));
            }
            TrackerReply::SimklPin(Ok(pin)) => {
                self.tracker_status = Some(format!(
                    "Open {} and enter {}",
                    pin.verification_url, pin.user_code
                ));
                self.simkl_pending = Some(pin);
            }
            TrackerReply::SimklToken(Ok(Some(tok))) => {
                let auth = self
                    .library
                    .settings
                    .simkl
                    .get_or_insert_with(SimklAuth::default);
                auth.access_token = tok;
                self.simkl_pending = None;
                self.tracker_status = Some("Connected to Simkl".to_owned());
                self.dirty = true;
            }
            TrackerReply::SimklToken(Ok(None)) => {
                self.tracker_status = Some("Waiting for Simkl approval…".to_owned());
            }
            TrackerReply::SimklToken(Err(e)) => {
                self.simkl_pending = None;
                self.tracker_status = Some(format!("{e:#}"));
            }
            TrackerReply::SyncDone {
                provider,
                last_activity,
                items,
            } => match items {
                Ok(list) => {
                    if let Some(act) = last_activity {
                        if provider == "Trakt"
                            && let Some(t) = self.library.settings.trakt.as_mut()
                        {
                            t.last_activity = act;
                        } else if provider == "Simkl"
                            && let Some(s) = self.library.settings.simkl.as_mut()
                        {
                            s.last_activity = act;
                        }
                    }
                    let count = self.apply_tracker_items(&list);
                    self.tracker_status = Some(format!("{provider}: synced {count} updates"));
                }
                Err(e) => {
                    self.tracker_status = Some(format!("{provider}: {e:#}"));
                }
            },
        }
    }

    fn apply_tracker_items(&mut self, items: &[TrackerProgress]) -> usize {
        let mut updated = 0usize;
        for item in items {
            let title_id = format!("tmdb:{}:{}", item.kind.tmdb(), item.tmdb_id);
            if self.library.title(&title_id).is_none() {
                self.library.titles.push(Title {
                    id: title_id.clone(),
                    kind: item.kind,
                    name: format!("TMDB {}", item.tmdb_id),
                    added_at: now_secs(),
                    ..Title::default()
                });
            }
            let key = match (item.season, item.episode) {
                (Some(s), Some(e)) => episode_key(s, e),
                _ => MOVIE_KEY.to_owned(),
            };
            if let Some(title) = self.library.title_mut(&title_id) {
                let existing = title.progress.get(&key).cloned().unwrap_or_default();
                let merged = merge_progress(existing.clone(), item);
                if merged != existing {
                    title.progress.insert(key, merged);
                    updated += 1;
                }
            }
        }
        if updated > 0 {
            self.dirty = true;
        }
        updated
    }
}
