//! The debrid runner in the stream race, the account check for Settings, and
//! taking old releases back out of the account.

use crate::debrid::{self, Service};
use crate::library::{DebridAdded, now_secs};
use crate::streams::{Candidate, Source};

use super::view::LoadingPhase;
use super::{CatalogReply, Controller};

impl Controller {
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

    /// The primary service and token, when at least one account is configured.
    fn debrid(&self) -> Option<(Service, String)> {
        self.debrid_accounts().into_iter().next()
    }

    /// Asks configured debrid accounts in order for `candidate` while P2P starts
    /// on it too, failing over automatically if an account errors; the answer
    /// comes back as [`CatalogReply::Debrid`].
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
                let mut last_err = None;
                let mut resolved = None;
                for (service, token) in &accounts {
                    match debrid::resolve(*service, token, &magnet, &hash, file_idx, &video_key)
                        .await
                    {
                        Ok(res) => {
                            resolved = Some(Ok(res));
                            break;
                        }
                        Err(err) => {
                            tracing::warn!(
                                service = service.name(),
                                error = %err,
                                "debrid resolve failed; trying next account"
                            );
                            last_err = Some(err);
                        }
                    }
                }
                let result = resolved.unwrap_or_else(|| {
                    Err(last_err
                        .unwrap_or_else(|| anyhow::anyhow!("no debrid accounts configured")))
                });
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
    async fn on_debrid(
        &mut self,
        race_id: u64,
        candidate: Candidate,
        result: anyhow::Result<Option<debrid::Ready>>,
    ) -> anyhow::Result<()> {
        let usenet = matches!(candidate.source, Source::Usenet { .. });
        let account = if usenet {
            if let Some(race) = self.loading_race.as_mut().filter(|r| r.id == race_id) {
                race.service_pending = false;
            }
            self.torbox_token().map(|token| (Service::TorBox, token))
        } else {
            self.debrid()
        };
        let Some((service, token)) = account else {
            return Ok(());
        };
        let ready = match result {
            Ok(Some(ready)) => ready,
            Ok(None) => {
                tracing::debug!(service = service.name(), release = %candidate.title, "not cached");
                return Ok(());
            }
            Err(e) => {
                tracing::warn!(service = service.name(), error = format!("{e:#}"), "debrid");
                return Ok(());
            }
        };
        if let Some(id) = &ready.added {
            self.library.debrid_added.push(DebridAdded {
                service,
                id: id.clone(),
                added_at: now_secs(),
            });
            self.dirty = true;
            self.tidy_debrid();
        }
        let racing = self
            .loading_race
            .as_ref()
            .filter(|r| r.id == race_id && r.winner.is_none())
            .map(|r| r.request.clone());
        let Some(request) = racing else {
            // Too late: a torrent won, or the viewer moved on.
            if let Some(id) = ready.added {
                let token = token.clone();
                tokio::spawn(async move { debrid::remove(service, &token, &id).await.ok() });
            }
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
            CatalogReply::DebridAccount(result) => {
                self.on_debrid_account(result);
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// Checks the debrid token in the background, for Settings.
    pub(super) fn check_debrid_account(&mut self) {
        let Some((service, token)) = self.debrid() else {
            self.debrid_status = None;
            return;
        };
        self.debrid_status = Some(format!("Checking {}…", service.name()));
        let tx = self.catalog_tx.clone();
        tokio::spawn(async move {
            let result = debrid::account(service, &token).await;
            let _closed_receiver_is_fine = tx.send(CatalogReply::DebridAccount(result)).await;
        });
    }

    fn on_debrid_account(&mut self, result: anyhow::Result<debrid::Account>) {
        let Some((service, _)) = self.debrid() else {
            return;
        };
        self.debrid_status = Some(match result {
            Ok(account) if account.premium => {
                let who = if account.name.is_empty() {
                    String::new()
                } else {
                    format!(" as {}", account.name)
                };
                format!("Signed in{who}")
            }
            Ok(_) => format!(
                "Signed in, but this {} account has no active plan",
                service.name()
            ),
            Err(e) => format!("{} turned the token down: {e:#}", service.name()),
        });
        self.publish();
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
                if let Some((_, token)) = accounts.iter().find(|(s, _)| *s == added.service)
                    && let Err(e) = debrid::remove(added.service, token, &added.id).await
                {
                    tracing::debug!(error = format!("{e:#}"), "taking a release out of debrid");
                }
            }
        });
    }
}
