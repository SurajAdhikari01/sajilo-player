//! The debrid runner in the stream race, the account check for Settings, and
//! taking old releases back out of the account.

use crate::debrid::{self, Service};
use crate::library::{DebridAdded, now_secs};
use crate::streams::{Candidate, Source};

use super::view::LoadingPhase;
use super::{CatalogReply, Controller};

/// A direct link asked for while the title's page is open, so Play has it at once.
pub(super) struct WarmLink {
    video_key: String,
    candidate: Candidate,
    ready: Option<debrid::Ready>,
    asked: std::time::Instant,
}

/// The race number of a link asked for before there is a race.
const WARMING: u64 = 0;

/// How long a warmed link is used: services let them run out after an hour or more.
const WARM_LINK_LASTS: std::time::Duration = std::time::Duration::from_secs(15 * 60);

impl Controller {
    /// Asks the debrid account for the best version of the video whose streams
    /// just came in, while its page is open. Each request is on the viewer's
    /// account, so never for a mere hover, and never while what plays struggles.
    pub(super) fn warm_debrid(&mut self) {
        let struggling =
            self.mid_stall_since.is_some() || self.failover.as_ref().is_some_and(|f| f.behind);
        if struggling
            || self.auto_play.is_some()
            || self.loading_race.is_some()
            || self.detail.id != self.streams.title_id
        {
            return;
        }
        let Some(best) = crate::streams::best(&self.streams.candidates).cloned() else {
            return;
        };
        let video_key = self.streams.video_key.clone();
        let have = self.debrid_warm.as_ref().is_some_and(|w| {
            w.video_key == video_key
                && w.candidate.key() == best.key()
                && w.asked.elapsed() < WARM_LINK_LASTS
        });
        if best.local || have || self.spawn_debrid(WARMING, &best, &video_key).is_none() {
            return;
        }
        let old = self.debrid_warm.replace(WarmLink {
            video_key,
            candidate: best,
            ready: None,
            asked: std::time::Instant::now(),
        });
        if let Some(ready) = old.and_then(|w| w.ready) {
            self.return_release(ready);
        }
    }

    /// The link warmed up for `candidate`, if it came.
    pub(super) fn take_warm_link(
        &mut self,
        candidate: &Candidate,
        video_key: &str,
    ) -> Option<(Candidate, debrid::Ready)> {
        let warm = self.debrid_warm.take_if(|w| {
            w.ready.is_some() && w.video_key == video_key && w.candidate.key() == candidate.key()
        })?;
        let ready = warm.ready?;
        (warm.asked.elapsed() < WARM_LINK_LASTS).then_some((warm.candidate, ready))
    }

    /// Takes a release that won't be played back out of the account.
    fn return_release(&self, ready: debrid::Ready) {
        if let Some(id) = ready.added {
            let accounts = self.debrid_accounts();
            tokio::spawn(async move {
                debrid::remove_from(&accounts, ready.service, &id)
                    .await
                    .ok()
            });
        }
    }

    /// Ordered `(Service, token)` pairs, with legacy single-account fallback.
    fn debrid_accounts(&self) -> Vec<(Service, String)> {
        self.library
            .settings
            .active_debrid_accounts()
            .into_iter()
            .map(|a| (a.service, a.token))
            .collect()
    }

    /// The `TorBox` token, when a `TorBox` account is set up (for Usenet).
    pub(super) fn torbox_token(&self) -> Option<String> {
        self.debrid_accounts()
            .into_iter()
            .find(|(service, _)| *service == Service::TorBox)
            .map(|(_, token)| token)
    }

    /// Asks `TorBox` for a Usenet release while the torrents race; the answer
    /// comes back as [`CatalogReply::Debrid`] like any debrid answer.
    pub(super) fn spawn_usenet(
        &self,
        race_id: u64,
        candidate: &Candidate,
        video_key: &str,
    ) -> Option<tokio::task::AbortHandle> {
        let token = self.torbox_token()?;
        let Source::Usenet { nzb, .. } = &candidate.source else {
            return None;
        };
        let nzb = nzb.clone();
        let video_key = video_key.to_owned();
        let candidate = Box::new(candidate.clone());
        let tx = self.catalog_tx.clone();
        Some(
            tokio::spawn(async move {
                let result =
                    crate::usenet::resolve(&token, &nzb, &candidate.title, None, &video_key).await;
                let _closed_receiver_is_fine = tx
                    .send(CatalogReply::Debrid {
                        race_id,
                        candidate,
                        result,
                    })
                    .await;
            })
            .abort_handle(),
        )
    }

    /// Asks the debrid accounts in order for `candidate` while P2P starts on it
    /// too (see [`debrid::resolve_any`]); the answer comes back as [`CatalogReply::Debrid`].
    pub(super) fn spawn_debrid(
        &self,
        race_id: u64,
        candidate: &Candidate,
        video_key: &str,
    ) -> Option<tokio::task::AbortHandle> {
        let accounts = self.debrid_accounts();
        if accounts.is_empty() {
            return None;
        }
        let Source::Torrent {
            infohash,
            link,
            file_idx,
            ..
        } = &candidate.source
        else {
            return None;
        };
        let (magnet, hash) = debrid::magnet_of(link, infohash.as_deref())?;
        let file_idx = *file_idx;
        let video_key = video_key.to_owned();
        let candidate = Box::new(candidate.clone());
        let tx = self.catalog_tx.clone();
        Some(
            tokio::spawn(async move {
                let result =
                    debrid::resolve_any(&accounts, &magnet, &hash, file_idx, &video_key).await;
                let _closed_receiver_is_fine = tx
                    .send(CatalogReply::Debrid {
                        race_id,
                        candidate,
                        result,
                    })
                    .await;
            })
            .abort_handle(),
        )
    }

    /// The service has the release ready: play its direct link in place of the
    /// torrents still starting. Otherwise P2P carries on.
    pub(super) async fn on_debrid(
        &mut self,
        race_id: u64,
        candidate: Candidate,
        result: anyhow::Result<Option<debrid::Ready>>,
    ) -> anyhow::Result<()> {
        if matches!(candidate.source, Source::Usenet { .. })
            && let Some(race) = self.loading_race.as_mut().filter(|r| r.id == race_id)
        {
            race.service_pending = false;
        }
        let ready = match result {
            Ok(Some(ready)) => ready,
            Ok(None) => return Ok(()),
            Err(e) => {
                tracing::warn!(error = format!("{e:#}"), "no debrid service answered");
                return Ok(());
            }
        };
        let service = ready.service;
        if let Some(id) = &ready.added
            && self.library.debrid_added.iter().all(|a| a.id != *id)
        {
            self.library.debrid_added.push(DebridAdded {
                service,
                id: id.clone(),
                added_at: now_secs(),
            });
            self.dirty = true;
            self.tidy_debrid();
        }
        if race_id == WARMING {
            match self
                .debrid_warm
                .as_mut()
                .filter(|w| w.candidate.key() == candidate.key())
            {
                Some(warm) => warm.ready = Some(ready),
                None => self.return_release(ready),
            }
            return Ok(());
        }
        let racing = self
            .loading_race
            .as_ref()
            .filter(|r| r.id == race_id && r.winner.is_none())
            .map(|r| r.request.clone());
        let Some(request) = racing else {
            // Too late: a torrent won, or the viewer moved on.
            self.return_release(ready);
            return Ok(());
        };
        tracing::info!(service = service.name(), file = %ready.file_name, "playing from debrid");
        self.debrid_playing.clone_from(&ready.added);
        // Drop the torrents still starting; the direct link plays instead.
        self.begin_loading_state(&request);
        let name = format!("{} · {}", candidate.title, service.name());
        if let Some(race) = self.loading_race.as_mut() {
            race.phase = LoadingPhase::StartingDecoder;
            race.source_name.clone_from(&name);
            race.max_progress = 0.85;
        }
        let direct = Candidate {
            title: name,
            source: Source::Http { url: ready.url },
            ..candidate
        };
        self.play_stream(request, direct).await
    }

    /// A torrent or debrid answer for the race, or about the debrid account.
    pub(super) async fn on_race_reply(&mut self, reply: CatalogReply) -> anyhow::Result<()> {
        match reply {
            CatalogReply::RaceHandle {
                race_id,
                index,
                result,
            } => {
                self.on_race_handle(race_id, index, result);
                Ok(())
            }
            CatalogReply::Debrid {
                race_id,
                candidate,
                result,
            } => self.on_debrid(race_id, *candidate, result).await,
            CatalogReply::DebridAccount { accounts, status } => {
                self.on_debrid_account(&accounts, status);
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// Checks the debrid tokens in the background, for Settings.
    pub(super) fn check_debrid_account(&mut self) {
        let accounts = self.debrid_accounts();
        let Some((first, _)) = accounts.first() else {
            self.debrid_status = None;
            return;
        };
        self.debrid_status = Some(format!("Checking {}…", first.name()));
        let tx = self.catalog_tx.clone();
        tokio::spawn(async move {
            let status = debrid::status(&accounts).await;
            let _closed_receiver_is_fine = tx
                .send(CatalogReply::DebridAccount { accounts, status })
                .await;
        });
    }

    /// The tokens were checked, unless they changed since.
    fn on_debrid_account(&mut self, accounts: &[(Service, String)], status: String) {
        if self.debrid_accounts() == accounts {
            self.debrid_status = Some(status);
            self.publish();
        }
    }

    /// Takes releases added more than half a day ago back out of the account.
    pub(super) fn tidy_debrid(&mut self) {
        let now = now_secs();
        let playing = self.debrid_playing.clone();
        let (old, kept): (Vec<DebridAdded>, Vec<DebridAdded>) =
            std::mem::take(&mut self.library.debrid_added)
                .into_iter()
                .partition(|a| {
                    crate::planner::debrid_expired(
                        a.added_at,
                        now,
                        playing.as_deref() == Some(a.id.as_str()),
                    )
                });
        self.library.debrid_added = kept;
        if old.is_empty() {
            return;
        }
        self.dirty = true;
        let accounts = self.debrid_accounts();
        tokio::spawn(async move {
            for added in old {
                if let Err(e) = debrid::remove_from(&accounts, added.service, &added.id).await {
                    tracing::debug!(error = format!("{e:#}"), "taking a release out of debrid");
                }
            }
        });
    }
}
