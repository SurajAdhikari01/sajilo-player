//! Live TV (IPTV) catalog loading, lazy liveness probing, playback, and
//! ~10-second stream fallback.

use std::time::{Duration, Instant};

use anyhow::Context as _;

use crate::iptv::{self, Channel};
use crate::library::now_secs;
use crate::player::PlayerEvent;

use super::view::{TvChannelView, TvView};
use super::{CatalogReply, Controller};

/// How long a live stream gets to start playing before falling back to the next feed.
const LIVE_START_TIMEOUT: Duration = Duration::from_secs(10);

/// The same for a channel's last feed: with nothing to fall back to, a slow
/// start is worth waiting for.
const LAST_FEED_TIMEOUT: Duration = Duration::from_secs(25);

/// Maximum number of recently watched channels kept in `library.json`.
const MAX_RECENT_CHANNELS: usize = 20;

/// Active Live TV playback session.
pub(super) struct LiveSession {
    pub(super) channel: Channel,
    pub(super) stream_index: usize,
    pub(super) started_at: Instant,
    pub(super) started_playback: bool,
}

impl Controller {
    pub(super) fn load_iptv(&mut self, refresh: bool) {
        let sources = self.library.settings.iptv_sources.clone();
        let include_nsfw = self.library.settings.iptv_show_nsfw && !self.library.is_kids_profile();
        if sources.is_empty() {
            self.iptv_catalog = iptv::Catalog::default();
            self.iptv_errors.clear();
            self.iptv_loading = false;
            return;
        }
        if !refresh
            && let Some(cached) = iptv::load_cache(&self.iptv_cache_path)
            && iptv::cache_fresh(&cached, now_secs(), include_nsfw)
        {
            self.iptv_catalog = cached;
            self.iptv_errors.clear();
            self.iptv_loading = false;
            self.load_guide();
            return;
        }
        self.iptv_loading = true;
        self.iptv_errors.clear();
        let cache_path = self.iptv_cache_path.clone();
        let tx = self.catalog_tx.clone();
        tokio::spawn(async move {
            let (catalog, errors) = iptv::fetch_catalog(&sources, include_nsfw).await;
            if !catalog.channels.is_empty()
                && let Err(e) = iptv::save_cache(&cache_path, &catalog)
            {
                tracing::warn!(error = %e, "saving IPTV cache");
            }
            let _closed = tx.send(CatalogReply::IptvLoaded(catalog, errors)).await;
        });
    }

    pub(super) fn on_iptv_loaded(&mut self, catalog: iptv::Catalog, errors: Vec<(String, String)>) {
        self.iptv_loading = false;
        self.iptv_errors = errors;
        if !catalog.channels.is_empty() || self.iptv_errors.is_empty() {
            self.iptv_catalog = catalog;
        }
        // Channels may have changed, so what the guide says is read again.
        self.iptv_guide_asked = None;
        self.load_guide();
    }

    /// Reads the TV guide when there is one and it is old, from another
    /// address, or missing. Tried again at most every half hour.
    pub(super) fn load_guide(&mut self) {
        const AGAIN: Duration = Duration::from_secs(1800);
        if self.iptv_catalog.channels.is_empty() {
            return;
        }
        let own = self.library.settings.iptv_guide.trim().to_owned();
        let mut from: Vec<String> = Some(own.clone())
            .filter(|own| !own.is_empty())
            .into_iter()
            .collect();
        for named in &self.iptv_catalog.guides {
            if !from.contains(named) {
                from.push(named.clone());
            }
        }
        if from.is_empty() {
            self.iptv_guide = iptv::epg::Guide::default().into();
            self.iptv_guide_errors.clear();
            return;
        }
        let first = self.iptv_guide_asked.is_none();
        if self
            .iptv_guide_asked
            .as_ref()
            .is_some_and(|(asked, at)| *asked == from && at.elapsed() < AGAIN)
            || (!first && self.iptv_guide.fresh(&from, now_secs()))
        {
            return;
        }
        self.iptv_guide_asked = Some((from.clone(), Instant::now()));
        let mut typed = vec![own];
        typed.extend(
            self.library
                .settings
                .iptv_sources
                .iter()
                .filter_map(|source| match source {
                    iptv::IptvSource::M3u { location, .. } => Some(location.trim().to_owned()),
                    iptv::IptvSource::IptvOrg => None,
                }),
        );
        let channels = self.iptv_catalog.channels.clone();
        let newer_than = self.iptv_catalog.fetched_at;
        let path = self.iptv_guide_path.clone();
        let tx = self.catalog_tx.clone();
        tokio::spawn(async move {
            let now = now_secs();
            let saved = {
                let path = path.clone();
                tokio::task::spawn_blocking(move || iptv::epg::Guide::load(&path))
                    .await
                    .unwrap_or_default()
            };
            let (guide, errors) = if saved.fresh(&from, now) && saved.fetched_at >= newer_than {
                (saved, Vec::new())
            } else {
                let (guide, errors) = iptv::epg::fetch(&from, &typed, &channels, now).await;
                if !guide.channels.is_empty()
                    && let Err(e) = guide.save(&path)
                {
                    tracing::warn!(error = format!("{e:#}"), "saving the TV guide");
                }
                (guide, errors)
            };
            let _closed = tx.send(CatalogReply::IptvGuide(guide, errors)).await;
        });
    }

    pub(super) fn on_iptv_guide(&mut self, guide: iptv::epg::Guide, errors: Vec<(String, String)>) {
        // A failed look keeps the guide there was.
        if !guide.channels.is_empty() || errors.is_empty() {
            self.iptv_guide = guide.into();
        }
        self.iptv_guide_errors = errors;
    }

    pub(super) fn probe_iptv(&mut self, channel_ids: &[String]) {
        let now = now_secs();
        let mut feeds = Vec::new();
        for id in channel_ids {
            let Some(ch) = self.iptv_catalog.channels.iter().find(|c| &c.id == id) else {
                continue;
            };
            if !ch.may_probe() {
                continue;
            }
            for stream in &ch.streams {
                if self.iptv_liveness.is_offline(&stream.url, now)
                    || self.iptv_liveness.is_live(&stream.url, now)
                {
                    continue;
                }
                feeds.push((
                    stream.url.clone(),
                    stream.referrer.clone(),
                    stream.user_agent.clone(),
                ));
                break;
            }
        }
        if feeds.is_empty() {
            return;
        }
        self.iptv_probing = true;
        let tx = self.catalog_tx.clone();
        tokio::spawn(async move {
            let results = iptv::liveness::probe_feeds(feeds).await;
            let _closed = tx.send(CatalogReply::IptvProbed(results)).await;
        });
    }

    pub(super) fn on_iptv_probed(&mut self, results: Vec<(String, bool)>) {
        self.iptv_probing = false;
        // Every one failing at once is this computer's connection, not theirs.
        if results.len() >= 3 && results.iter().all(|(_, ok)| !ok) {
            return;
        }
        let now = now_secs();
        for (url, ok) in results {
            if ok {
                self.iptv_liveness.mark_live(&url, now);
            } else {
                self.iptv_liveness.mark_offline(&url, now);
            }
        }
        self.iptv_liveness.prune(now);
        if let Err(e) = self.iptv_liveness.save(&self.iptv_liveness_path) {
            tracing::warn!(error = %e, "saving IPTV liveness cache");
        }
    }

    pub(super) fn clear_iptv_offline(&mut self) {
        self.iptv_liveness.clear_offline();
        if let Err(e) = self.iptv_liveness.save(&self.iptv_liveness_path) {
            tracing::warn!(error = %e, "saving IPTV liveness cache");
        }
    }

    pub(super) fn toggle_favorite_channel(&mut self, id: &str) {
        if let Some(pos) = self
            .library
            .iptv_favorites
            .iter()
            .position(|existing| existing == id)
        {
            self.library.iptv_favorites.remove(pos);
        } else {
            self.library.iptv_favorites.push(id.to_owned());
        }
        self.dirty = true;
    }

    pub(super) fn play_channel(&mut self, id: &str) -> anyhow::Result<()> {
        let channel = self
            .iptv_catalog
            .channels
            .iter()
            .find(|c| c.id == id)
            .cloned()
            .context("that channel isn't in your list any more. Refresh Live TV")?;
        if channel.streams.is_empty() {
            anyhow::bail!("{} has no stream URLs", channel.name);
        }
        let now = now_secs();
        let start_idx = channel
            .streams
            .iter()
            .position(|s| !self.iptv_liveness.is_offline(&s.url, now))
            .unwrap_or(0);
        self.start_live_stream(channel, start_idx, true)
    }

    fn start_live_stream(
        &mut self,
        channel: Channel,
        stream_index: usize,
        record_recent: bool,
    ) -> anyhow::Result<()> {
        let Some(player) = &self.player else {
            anyhow::bail!("the video player didn't start; check that mpv is installed");
        };
        let feed = channel
            .streams
            .get(stream_index)
            .context("no more stream feeds for this channel")?;
        player.load_live(
            &feed.url,
            &channel.name,
            feed.referrer.as_deref(),
            feed.user_agent.as_deref(),
        )?;
        self.finish_measurement();
        self.playing = None;
        self.playing_direct = None;
        self.position_trusted = false;
        self.forget_file();
        if record_recent {
            self.library.iptv_recent.retain(|x| x != &channel.id);
            self.library.iptv_recent.insert(0, channel.id.clone());
            self.library.iptv_recent.truncate(MAX_RECENT_CHANNELS);
            self.dirty = true;
        }
        self.playing_live = Some(LiveSession {
            channel,
            stream_index,
            started_at: Instant::now(),
            started_playback: false,
        });
        self.apply_look();
        Ok(())
    }

    /// Handles mpv events when a Live TV channel is active. Returns `true` if consumed.
    pub(super) fn handle_live_player(&mut self, event: &PlayerEvent) -> bool {
        let Some(live) = self.playing_live.as_mut() else {
            return false;
        };
        match event {
            PlayerEvent::Started => {
                live.started_playback = true;
                let now = now_secs();
                if let Some(feed) = live.channel.streams.get(live.stream_index) {
                    self.iptv_liveness.mark_live(&feed.url, now);
                    if let Err(e) = self.iptv_liveness.save(&self.iptv_liveness_path) {
                        tracing::warn!(error = %e, "saving IPTV liveness cache");
                    }
                }
            }
            // The channel before this one was closed just as this one opened.
            PlayerEvent::Closed
                if self
                    .player
                    .as_ref()
                    .is_some_and(|p| p.state().borrow().opened_at.is_some()) => {}
            PlayerEvent::Closed | PlayerEvent::Finished => {
                let failed_early =
                    !live.started_playback || live.started_at.elapsed() < LIVE_START_TIMEOUT;
                if failed_early {
                    self.fallback_live_stream();
                } else {
                    self.playing_live = None;
                    self.silence_player();
                }
            }
            // Live TV never saves resume positions.
            _ => {}
        }
        true
    }

    pub(super) fn check_live_timeout(&mut self) {
        let timed_out = self.playing_live.as_ref().is_some_and(|l| {
            let limit = if self.next_feed(l).is_some() {
                LIVE_START_TIMEOUT
            } else {
                LAST_FEED_TIMEOUT
            };
            !l.started_playback && l.started_at.elapsed() >= limit
        });
        if timed_out {
            self.fallback_live_stream();
        }
    }

    /// The feed to try after the one that plays, if any is left.
    fn next_feed(&self, live: &LiveSession) -> Option<usize> {
        let now = now_secs();
        let streams = &live.channel.streams;
        ((live.stream_index + 1)..streams.len())
            .find(|&idx| !self.iptv_liveness.is_offline(&streams[idx].url, now))
    }

    /// Stops the player when what it had open was given up on. A slow stream
    /// left open would start later as sound with nothing on screen to close.
    pub(super) fn silence_player(&self) {
        if let Some(player) = &self.player
            && let Err(e) = player.stop()
        {
            tracing::warn!(error = %e, "stopping what was given up on");
        }
    }

    fn fallback_live_stream(&mut self) {
        let Some(live) = self.playing_live.take() else {
            return;
        };
        let now = now_secs();
        if let Some(failed) = live.channel.streams.get(live.stream_index) {
            self.iptv_liveness.mark_offline(&failed.url, now);
            if let Err(e) = self.iptv_liveness.save(&self.iptv_liveness_path) {
                tracing::warn!(error = %e, "saving IPTV liveness cache");
            }
        }
        let next = self.next_feed(&live);
        if let Some(idx) = next {
            tracing::info!(
                channel = %live.channel.name,
                stream = idx,
                "live stream failed; falling back to next feed"
            );
            if let Err(e) = self.start_live_stream(live.channel, idx, false) {
                self.silence_player();
                self.last_error = Some(crate::plain::why(&e));
            }
        } else {
            self.silence_player();
            self.last_error = Some(format!(
                "{} doesn't seem to be working right now.",
                live.channel.name
            ));
        }
    }

    /// What the channel list shows depends on, to tell when it changed.
    pub(super) fn tv_from(&self) -> super::view::TvFrom {
        super::view::TvFrom {
            fetched_at: self.iptv_catalog.fetched_at,
            channels: self.iptv_catalog.channels.len(),
            loading: self.iptv_loading,
            probing: self.iptv_probing,
            errors: self.iptv_errors.len() + self.iptv_guide_errors.len(),
            offline: self.iptv_liveness.offline_until.len(),
            live: self.iptv_liveness.live_until.len(),
            minute: now_secs() / 60,
        }
    }

    pub(super) fn tv_view(&self) -> TvView {
        let now = now_secs();
        let channels = self
            .iptv_catalog
            .channels
            .iter()
            .map(|c| self.channel_view(c, now))
            .collect();
        TvView {
            loading: self.iptv_loading,
            probing: self.iptv_probing,
            channels,
            recent: self.library.iptv_recent.clone(),
            errors: self
                .iptv_errors
                .iter()
                .chain(&self.iptv_guide_errors)
                .cloned()
                .collect(),
            last_updated: (self.iptv_catalog.fetched_at > 0)
                .then_some(self.iptv_catalog.fetched_at),
        }
    }

    pub(super) fn now_playing_live_view(&self) -> Option<TvChannelView> {
        let live = self.playing_live.as_ref()?;
        Some(self.channel_view(&live.channel, now_secs()))
    }

    fn channel_view(&self, c: &Channel, now: u64) -> TvChannelView {
        let offline = !c.streams.is_empty()
            && c.streams
                .iter()
                .all(|s| self.iptv_liveness.is_offline(&s.url, now));
        let live_verified = c
            .streams
            .iter()
            .any(|s| self.iptv_liveness.is_live(&s.url, now));
        let quality = c.streams.iter().find_map(|s| s.quality.clone());
        TvChannelView {
            id: c.id.clone(),
            name: c.name.clone(),
            country_code: c.country_code.clone(),
            country_name: c.country_name.clone(),
            categories: c.categories.clone(),
            logo: c.logo.clone(),
            quality,
            source: c.source.clone(),
            favorite: self.library.iptv_favorites.contains(&c.id),
            offline,
            live_verified,
            stream_count: c.streams.len(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::leave::tests::controller;
    use super::*;
    use crate::iptv::StreamFeed;
    use crate::player::Player;

    /// A silent stream that goes on until it is stopped.
    const SILENCE: &str = "av://lavfi:anullsrc";

    fn channel(feeds: usize) -> Channel {
        Channel {
            id: "one".to_owned(),
            name: "One".to_owned(),
            streams: (0..feeds)
                .map(|n| StreamFeed {
                    url: format!("http://127.0.0.1:9/{n}"),
                    ..StreamFeed::default()
                })
                .collect(),
            ..Channel::default()
        }
    }

    fn session(channel: Channel, waited: Duration) -> LiveSession {
        LiveSession {
            channel,
            stream_index: 0,
            started_at: Instant::now()
                .checked_sub(waited)
                .unwrap_or_else(Instant::now),
            started_playback: false,
        }
    }

    /// Has the player open a stream that never ends by itself.
    fn open(c: &Controller) -> anyhow::Result<()> {
        let player = c.player.as_ref().context("no player")?;
        player.load_live(SILENCE, "One", None, None)
    }

    /// Waits until the player has something open, or nothing.
    async fn wait_open(c: &Controller, open: bool) -> anyhow::Result<()> {
        let mut state = c.player.as_ref().context("no player")?.state();
        tokio::time::timeout(
            Duration::from_secs(10),
            state.wait_for(|s| s.opened_at.is_some() == open),
        )
        .await
        .with_context(|| format!("waiting for open = {open}"))??;
        Ok(())
    }

    #[tokio::test]
    async fn a_channel_given_up_on_does_not_go_on_as_sound() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let mut c = controller(dir.path()).await?;
        let (events, _seen) = tokio::sync::mpsc::channel(256);
        c.player = Some(Player::new(events)?);

        // Too slow, with no other feed: the player lets go of it.
        open(&c)?;
        wait_open(&c, true).await?;
        c.playing_live = Some(session(channel(1), LAST_FEED_TIMEOUT));
        c.check_live_timeout();
        assert!(c.playing_live.is_none());
        wait_open(&c, false).await?;

        // One that starts after it was closed is stopped too.
        open(&c)?;
        wait_open(&c, true).await?;
        c.handle_player(PlayerEvent::Started).await?;
        wait_open(&c, false).await
    }

    #[tokio::test]
    async fn the_last_feed_gets_longer_to_start() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let mut c = controller(dir.path()).await?;
        c.playing_live = Some(session(channel(1), LIVE_START_TIMEOUT));
        c.check_live_timeout();
        assert!(c.playing_live.is_some());
        c.playing_live = Some(session(channel(2), LIVE_START_TIMEOUT));
        c.check_live_timeout();
        assert!(
            c.iptv_liveness
                .is_offline("http://127.0.0.1:9/0", now_secs())
        );
        Ok(())
    }
}
