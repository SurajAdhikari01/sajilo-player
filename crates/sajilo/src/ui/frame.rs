//! Drawing one frame: the window, the page, the player and the overlays
//! on top, and the player helpers it uses.

use super::queue::next_episode;
use super::{
    ACCENT, Action, Align2, CentralPanel, Color32, Command, Duration, Frame, Icon, Instant, Key,
    PAGE_FADE_SECS, PAGE_RISE, PlayerAction, Rect, RichText, SajiloApp, Screen, ScrollArea,
    Snapshot, SubtitleQuery, VideoFrame, VideoMode, VideoSurface, ViewportCommand, access,
    calendar, detail, downloads, ease, egui, following, genre, home, icons, launch, library,
    phone_link, player_page_show, player_view, posters, search, settings, stats, theme, title_page,
    together, tv, vec2, watch_view, welcome,
};
use crate::ui::i18n::t;
use torrent::library::TitleKind;

impl SajiloApp {
    /// Something in the window is waiting for time to pass.
    fn waiting(&self) -> bool {
        let within = |at: Option<Instant>, secs: u64| {
            at.is_some_and(|at| at.elapsed() < Duration::from_secs(secs))
        };
        within(self.awaiting_play, 121)
            || self.launching.is_some()
            || self.resume_pending.is_some()
            || self.quick_play.is_some()
            || within(self.toast.as_ref().map(|t| t.1), 9)
            || within(self.notice_seen.map(|n| n.1), 21)
            || self.popped.is_some()
            || self.pop_out_pending.is_some()
            || self.link_watch.is_some()
            || self.handoff_offer.is_some()
            || self.closing.is_some()
            || self.splash.is_some()
            || self.title_search.waiting()
            || self.volume.pending.is_some()
            || self.sleep != super::sleep::SleepTimer::default()
    }

    /// Keeps the stream of the title being looked at warmed up, for as long as
    /// someone might be reading about it.
    fn keep_warm(&mut self) {
        const EVERY: Duration = Duration::from_secs(8);
        const AT_MOST: Duration = Duration::from_secs(300);
        let open = match (&self.peek, &self.screen) {
            (Some(card), _) => &card.id,
            (None, Screen::Detail(id)) => id,
            _ => {
                self.warming = None;
                return;
            }
        };
        let now = Instant::now();
        match &mut self.warming {
            Some((id, since, last)) if id == open => {
                if last.elapsed() >= EVERY && since.elapsed() < AT_MOST {
                    *last = now;
                    let id = id.clone();
                    self.send(Command::KeepWarm(id));
                }
            }
            other => *other = Some((open.clone(), now, now)),
        }
    }

    pub(super) fn draw(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        // On macOS, closing an NSWindow while in native full screen can glitch the
        // titlebar or fail to close the Space. Exit full screen first, then close.
        if cfg!(target_os = "macos") {
            let in_fullscreen = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
            if let Some(started) = self.closing {
                if !in_fullscreen || started.elapsed() >= Duration::from_millis(900) {
                    self.closing = None;
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                } else {
                    ctx.request_repaint_after(Duration::from_millis(50));
                }
            } else if ctx.input(|i| i.viewport().close_requested()) && in_fullscreen {
                self.closing = Some(Instant::now());
                self.fullscreen = false;
                self.window_made_fullscreen = false;
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                crate::full_screen::set(&ctx, false);
                ctx.request_repaint();
            }
        }
        // Shared, not copied: the controller already left out what this profile
        // may not see.
        let snap = std::sync::Arc::clone(&self.snapshot.borrow());
        // Whatever changes asks for a frame itself; the slow one is for clocks.
        ctx.request_repaint_after(if snap.quiet() && !self.waiting() {
            Duration::from_secs(5)
        } else {
            Duration::from_millis(500)
        });
        self.quit_while_casting(&ctx, &snap);
        // The window comes back as it was left, but never in full screen: that is
        // tied to a video, and the app starts on Home.
        if ctx.cumulative_frame_nr() < 2
            && !self.fullscreen
            && ctx.input(|i| i.viewport().fullscreen.unwrap_or(false))
        {
            crate::full_screen::set(&ctx, false);
        }
        // A poster the pointer rested on last frame: warm its stream up now.
        if let Some(card) = posters::take_warm(&ctx) {
            self.send(Command::PrewarmTitle(Box::new(card)));
        }
        self.keep_warm();
        if let Some(card) = posters::take_look(&ctx) {
            self.send(Command::LookAhead(Box::new(card)));
        }
        if self
            .quick_play
            .as_ref()
            .is_some_and(|id| *id == snap.detail.id)
            && !snap.detail.loading
        {
            self.quick_play = None;
            if let Some(title) = &snap.detail.title {
                let key = snap
                    .titles
                    .iter()
                    .find(|t| t.id == title.id)
                    .and_then(|t| t.up_next.as_ref())
                    .map(|v| v.key.clone())
                    .or_else(|| {
                        if title.kind == torrent::library::TitleKind::Movie {
                            Some(torrent::library::MOVIE_KEY.to_owned())
                        } else {
                            title.metadata.as_ref().and_then(|m| {
                                m.episodes
                                    .iter()
                                    .filter(|e| e.season > 0)
                                    .min_by_key(|e| (e.season, e.episode))
                                    .map(|e| torrent::library::episode_key(e.season, e.episode))
                            })
                        }
                    });
                if let Some(video_key) = key {
                    // Already looking for this one (Quick Play's first guess was right).
                    let started = self
                        .launching
                        .as_ref()
                        .is_some_and(|l| l.title_id == title.id && l.video_key == video_key);
                    if !started {
                        self.awaiting_play = Some(Instant::now());
                    }
                    if let Some(existing) =
                        self.launching.as_mut().filter(|l| l.title_id == title.id)
                    {
                        existing.enrich(title, &video_key, &snap);
                    } else {
                        // A new title: never let the last one's final frame show.
                        if let Some(video) = &mut self.video {
                            video.clear();
                        }
                        self.launching = Some(launch::Launch::new(title, &video_key, &snap));
                    }
                    if !started {
                        self.send(Command::FindStreams(Box::new(
                            torrent::controller::StreamRequest {
                                title: title.clone(),
                                video_key,
                                auto_play: true,
                            },
                        )));
                    }
                }
            }
        }

        // Appearance from Settings: density, and UI scale through egui's zoom.
        let width = ctx.content_rect().width() * ctx.zoom_factor();
        let look = (
            super::big_screen::zoom(snap.settings.ui_scale, snap.settings.big_screen, width),
            snap.settings.compact,
            snap.settings.light_theme,
            snap.settings.reduce_motion,
        );
        // The saved library arrives before the engine has started, and with
        // it the real settings: Home is usable from then on.
        let loaded = snap.ready || !snap.titles.is_empty();
        if loaded {
            super::stats::note_ready();
        }
        if loaded && self.look != Some(look) {
            self.look = Some(look);
            theme::apply(&ctx, look.1, look.2);
            theme::set_reduce_motion(&ctx, look.3);
            ctx.set_zoom_factor(look.0);
        }
        if loaded {
            super::i18n::choose(&snap.settings.language);
            self.apply_big_screen(&ctx, snap.settings.big_screen);
        }
        self.add_dropped_files(&ctx);
        if let Screen::Title(id) = &self.screen
            && !snap.shows.iter().any(|s| &s.id == id)
            && self.launching.is_none()
            && !super::plays_on(&snap, id)
            && snap.loading_state.is_none()
        {
            // Its video closed: on to the title's own page, or Home.
            let id = id.clone();
            self.screen = Screen::Home;
            self.open_library_title(&snap, &id, None);
        }

        // The player's page of one torrent, with nothing playing on it any more:
        // the title's own page has every episode, not just that torrent's.
        if let Screen::Title(id) = &self.screen
            && snap.quiet()
            && self.launching.is_none()
            && self.awaiting_play.is_none()
            && snap
                .shows
                .iter()
                .any(|s| &s.id == id && s.title_id.is_some())
        {
            let id = id.clone();
            self.open_show(&snap, &id);
        }

        // Leave full screen when the video stops (unless failing over to another source).
        if snap.now_playing != self.last_playing {
            // One being started stops the one before: that isn't leaving.
            if snap.now_playing.is_none()
                && snap.loading_state.is_none()
                && self.launching.is_none()
            {
                self.set_fullscreen(&ctx, false);
                // The video closed: its page without the player is the title's.
                if let Screen::Title(id) = &self.screen {
                    let id = id.clone();
                    self.open_show(&snap, &id);
                }
            }
            // Something asked for since a start was called off is meant to play.
            let wanted = self.launching.is_some() || self.awaiting_play.is_some();
            // A result played from Search or failover: show it on its title page.
            if let Some((show, _)) = &snap.now_playing
                && (self
                    .awaiting_play
                    .take()
                    .is_some_and(|sent| sent.elapsed() < Duration::from_secs(600))
                    || matches!(self.screen, Screen::Title(_))
                    || self.fullscreen)
            {
                self.visit(Screen::Title(show.clone()));
                self.season = None;
            }
            if snap.now_playing.is_some() {
                // Cancelled, but the torrent was already on its way: stop it.
                if self
                    .cancelled_launch
                    .take()
                    .is_some_and(|at| at.elapsed() < Duration::from_secs(120))
                    && !wanted
                {
                    self.send(Command::StopPlayback);
                }
            }
            self.last_playing.clone_from(&snap.now_playing);
        }
        let nothing_playing = snap.now_playing.is_none()
            && snap.now_playing_direct.is_none()
            && snap.now_playing_live.is_none();
        let player_state = self
            .player_state
            .as_ref()
            .map(|rx| rx.borrow().clone())
            .unwrap_or_default();
        // The video before this one can go on until the controller has stopped
        // it. Nothing of it shows once another is being started.
        if self
            .launching
            .as_mut()
            .is_some_and(|l| l.follow(&player_state))
            && let Some(video) = &mut self.video
        {
            video.draw_again();
        }
        let opening = self.launching.as_ref().is_some_and(|l| !l.shown());
        // On to the download's page. `last_playing` can't tell when the version
        // picked is the one that played or was starting already.
        if self.launching.as_ref().is_some_and(launch::Launch::shown)
            && let Some((show, _)) = &snap.now_playing
            && matches!(&self.screen, Screen::Title(id) if id != show)
        {
            self.screen = Screen::Title(show.clone());
            self.season = None;
        }

        let playing = snap.now_playing.clone();
        let playing_pieces: Vec<u8> = playing
            .as_ref()
            .and_then(|(show, file)| {
                snap.shows
                    .iter()
                    .find(|s| &s.id == show)?
                    .episodes
                    .iter()
                    .find(|e| e.file_id == *file)
            })
            .map(|e| e.pieces.clone())
            .unwrap_or_default();
        let playing_transfer = playing.as_ref().and_then(|(show, _)| {
            let s = snap.shows.iter().find(|s| &s.id == show)?;
            Some(stats::Transfer {
                down_mibps: s.down_mibps,
                up_mibps: s.up_mibps,
                peers: s.peers,
                seeders: s.seeders,
            })
        });
        // First, so its keys don't reach the player or the page.
        let panel_open = self.palette.is_open() || self.peek.is_some();
        self.show_peek(&ctx, &snap);
        self.quick_open(&ctx, &snap);
        let has_next = snap.shuffling.is_some() || next_episode(&snap).is_some();
        let drawer = drawer_episodes(&snap);
        let heading = player_heading(&snap, &drawer);
        let fit = snap.look.fit;
        let marks = snap.marks;
        if let Some(mpv) = self.mpv
            && self.applied_fit != Some(fit)
        {
            self.applied_fit = Some(fit);
            player_view::apply_fit(mpv, fit);
        }
        // Video is on for a torrent episode, a direct stream, or Live TV.
        let active = (playing.is_some()
            || snap.now_playing_direct.is_some()
            || snap.now_playing_live.is_some())
        .then_some(())
        .filter(|()| !opening);
        // mpv can request its first frame before the controller publishes playback.
        let render_active = active.is_some() || self.launching.is_some();
        let video_fresh_frame = self
            .video
            .as_ref()
            .is_some_and(VideoSurface::has_fresh_frame);
        let texture = match (&mut self.video, render_active) {
            // Drawn even while hidden: mpv waits for its pictures to be taken.
            (Some(video), true) => video.texture(frame, self.render_px).filter(|_| !opening),
            _ => None,
        };
        let ambient = self
            .video
            .as_mut()
            .filter(|_| texture.is_some() && snap.settings.ambient_light)
            .and_then(|video| video.ambient(frame, player_state.aspect));
        self.app_menu_keys(&ctx);
        self.search_keys(&ctx);
        player_view::page_shortcuts(&ctx, active.is_some());
        self.full_screen_key(&ctx, active.is_some());
        if let (Some(mpv), Some(())) = (self.mpv, &active) {
            player_view::set_jump_secs(&ctx, snap.settings.jump_secs);
            let keys = if snap.cast.covers_player {
                let (keys, action) = player_view::cast_keys(&ctx, &snap.cast);
                if let Some(action) = action {
                    self.send(Command::CastControl(action));
                }
                keys
            } else {
                player_view::handle_keys(&ctx, mpv, &player_state)
            };
            if keys.toggle_fullscreen {
                self.set_fullscreen(&ctx, !self.fullscreen);
            }
            if keys.toggle_pip {
                self.end_pop_out(&ctx);
                self.toggle_mini_player(&ctx, &snap);
            }
            if keys.toggle_pop_out {
                self.toggle_pop_out(&ctx);
            }
            if keys.toggle_stats {
                self.stats_for_nerds = !self.stats_for_nerds;
            }
            if keys.next_episode
                && let Some((show, file_id)) = next_episode(&snap)
            {
                self.send(Command::Play { show, file_id });
            }
            let volume = player_state.volume;
            let muted = player_state.muted;
            if let Some((volume, muted)) = self.volume.observe(
                Instant::now(),
                (volume, muted),
                (snap.settings.volume, snap.settings.muted),
            ) {
                self.send(Command::SetVolume { volume, muted });
            }
        } else if self.launching.is_some()
            && !ctx.egui_wants_keyboard_input()
            && ctx.input(|i| i.key_pressed(Key::I))
        {
            self.stats_for_nerds = !self.stats_for_nerds;
        }
        // Nothing left to float: the window goes back as it was.
        if active.is_none() && self.launching.is_none() {
            self.end_pop_out(&ctx);
        }
        self.return_from_main_screen(&ctx);
        self.finish_pending_pop_out(&ctx);
        if ctx.input(|i| i.key_pressed(Key::Escape)) && !self.add_open && !panel_open {
            if self.popped.is_some() {
                self.end_pop_out(&ctx);
            } else if self.fullscreen {
                self.set_fullscreen(&ctx, false);
            } else if self.launching.is_some() {
                self.leave_launch();
            } else {
                self.visit(Screen::Home);
            }
        }

        // Where the video lives now; a change animates it from its last spot.
        let on_playing_page = match &self.screen {
            Screen::Title(id) => super::plays_on(&snap, id),
            Screen::Tv => snap.now_playing_live.is_some(),
            _ => false,
        };
        let (full, zoomed) = self.follow_zoom(&ctx);
        let mode = match (&active, self.mpv) {
            (Some(()), Some(_)) if full || self.popped.is_some() => Some(VideoMode::Full),
            (Some(()), Some(_)) if on_playing_page => Some(VideoMode::Page),
            (Some(()), Some(_)) => Some(VideoMode::Mini),
            _ => None,
        };
        let now = ctx.input(|i| i.time);
        self.motion.update(mode, now);
        // A start in full screen fills it already.
        let whole_window = full || self.popped.is_some();
        if zoomed || (whole_window && self.launching.is_some()) {
            self.motion.land();
        }
        let suppress_open_float = self.launching.is_some()
            && mode == Some(VideoMode::Page)
            && self.motion.previous.is_none();
        let floating = self.motion.floating(now) && !suppress_open_float;
        let moving = self.motion.moving(now) && !suppress_open_float;
        if moving || self.motion.closing(now).is_some() {
            ctx.request_repaint();
        }
        let slot = std::cell::Cell::new(None);

        let mut mini_dock: Option<Rect> = None;
        let mut sidebar_hidden = false;
        let mut actions = self.desktop_hooks(&ctx, &snap, active.is_some(), &player_state);
        // Started, but its page was left meanwhile: the mini player has it.
        if video_fresh_frame
            && !whole_window
            && !matches!(self.screen, Screen::Title(_))
            && self.launching.as_ref().is_some_and(launch::Launch::shown)
        {
            actions.push(Action::ClearLaunch);
        }
        access::paint_focus_ring(&ctx);
        if !matches!(mode, Some(VideoMode::Full | VideoMode::Page)) {
            access::start_somewhere(&ctx);
        }
        actions.extend(self.sleep_and_still_there(&ctx, &snap, active.is_some(), &player_state));
        if (mode == Some(VideoMode::Full) && !moving) || (whole_window && self.launching.is_some())
        {
            CentralPanel::no_frame()
                .frame(Frame::new().fill(Color32::BLACK))
                .show(ui, |ui| {
                    let Some(launch) = &mut self.launching else {
                        return;
                    };
                    match launch::show_in_video_rect(
                        ui,
                        ui.max_rect(),
                        launch,
                        &snap,
                        video_fresh_frame,
                        self.stats_for_nerds,
                    ) {
                        launch::Outcome::Wait => {}
                        launch::Outcome::ChooseStream => {
                            // The list of streams is on the page.
                            actions.push(Action::Video(PlayerAction::ToggleFullscreen));
                            actions.push(Action::Video(PlayerAction::SwitchSource));
                        }
                        launch::Outcome::Retry => actions.push(Action::RetryLaunch),
                        launch::Outcome::Finished => actions.push(Action::ClearLaunch),
                    }
                });
        } else {
            let player_page = matches!(self.screen, Screen::Title(_))
                && (mode == Some(VideoMode::Page)
                    || self.motion.leaves_page()
                    || self.launching.is_some());
            sidebar_hidden = player_page;
            let player_show = if player_page {
                if let Screen::Title(id) = &self.screen {
                    snap.shows.iter().find(|s| &s.id == id)
                } else {
                    None
                }
            } else {
                None
            };

            if !player_page {
                egui::Panel::left("sidebar")
                    .resizable(false)
                    .exact_size(super::app_menu::WIDTH)
                    .frame(
                        Frame::new()
                            .fill(theme::sidebar_bg())
                            .stroke(egui::Stroke::new(1.0, theme::border()))
                            .inner_margin(vec2(14.0, 14.0)),
                    )
                    .show(ui, |ui| {
                        self.sidebar(
                            ui,
                            &snap,
                            mode == Some(VideoMode::Mini),
                            &mut mini_dock,
                            false,
                        );
                    });
            }

            egui::Panel::top("toolbar")
                .exact_size(56.0)
                .frame(
                    Frame::new()
                        .fill(if player_page {
                            theme::sidebar_bg()
                        } else {
                            theme::bg()
                        })
                        .stroke(egui::Stroke::new(1.0, theme::border()))
                        .inner_margin(vec2(0.0, 12.0)),
                )
                .show(ui, |ui| self.toolbar(ui, &snap, player_page));

            egui::Panel::bottom("status_bar")
                .exact_size(40.0)
                .frame(
                    Frame::new()
                        .fill(theme::sidebar_bg())
                        .stroke(egui::Stroke::new(1.0, theme::border()))
                        .inner_margin(vec2(0.0, 11.0)),
                )
                .show(ui, |ui| {
                    let shown = mode == Some(VideoMode::Page) || self.motion.leaves_page();
                    Self::status_bar(ui, &snap, player_show, shown, &mut actions);
                });

            // A page switched to rises the last few points into place.
            let rising = std::cell::Cell::new(None);
            CentralPanel::no_frame()
                .frame(Frame::new().fill(theme::bg()))
                .show(ui, |ui| {
                    ui.set_clip_rect(ui.max_rect());
                    access::content_area(&ctx, ui.max_rect());
                    let startup_fade = ctx.animate_bool_with_time(
                        egui::Id::NULL.with("app-startup-fade"),
                        true,
                        theme::motion_secs(0.24),
                    );
                    if startup_fade < 1.0 {
                        ui.multiply_opacity(ease(startup_fade));
                    }
                    if self.shown_screen.0 != self.screen {
                        self.shown_screen = (self.screen.clone(), Some(Instant::now()));
                    }
                    // Pages fade in when switched to; the player has its own launch fades.
                    let page_in = self
                        .shown_screen
                        .1
                        .filter(|_| !theme::reduce_motion())
                        .map_or(1.0, |since| {
                            (since.elapsed().as_secs_f32() / PAGE_FADE_SECS).min(1.0)
                        });
                    if page_in < 1.0 && !player_page {
                        ui.multiply_opacity(ease(page_in));
                        // Live TV holds the video, which doesn't move with it.
                        if self.screen != Screen::Tv {
                            rising
                                .set(Some((theme::mark(ui), (1.0 - page_in).powi(3) * PAGE_RISE)));
                        }
                        ctx.request_repaint();
                    }
                    // First-run onboarding when no sources or library titles exist yet.
                    let no_sources = snap.settings.indexers.is_empty()
                        && snap.settings.iptv_sources.is_empty()
                        && snap.addons.installed.is_empty();
                    // Once shown, it stays until finished, even as sources are added.
                    if !self.welcome.completed
                        && !snap.settings.onboarding_done
                        && self.screen == Screen::Home
                        && (self.welcome.showing
                            || (no_sources
                                && snap.settings.folders.is_empty()
                                && snap.titles.is_empty()
                                && snap.shows.is_empty()))
                    {
                        ScrollArea::vertical()
                            .id_salt("welcome_scroll")
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                welcome::show(ui, &mut self.welcome, &snap, &mut actions);
                            });
                        return;
                    }
                    // The welcome page, until there is something to watch or browse.
                    let browse =
                        !snap.discover.shelves.is_empty() || !snap.addon_shelves.is_empty();
                    if snap.shows.is_empty()
                        && snap.titles.is_empty()
                        && !browse
                        && self.screen == Screen::Home
                    {
                        self.empty_state(ui, &snap);
                        return;
                    }
                    let mpv = self.mpv;
                    let render_px = &mut self.render_px;
                    let season = &mut self.season;
                    let title_search = &self.title_search;
                    let thumbnails = &self.thumbnails;
                    if self.settings_rev != snap.settings_rev {
                        // An imported backup brought settings: don't undo them.
                        self.settings_rev = snap.settings_rev;
                        if let Some(draft) = &mut self.settings_draft {
                            draft.clone_from(&snap.settings);
                        }
                    }
                    let settings_draft = &mut self.settings_draft;
                    let updater = &mut self.updater;
                    let detail_focus = &mut self.detail_focus;
                    let launching = &mut self.launching;
                    let stats_for_nerds = self.stats_for_nerds;
                    // Dedicated theater player fills CentralPanel edge-to-edge.
                    if player_page && let Screen::Title(id) = &self.screen {
                        let show_view = player_page_show(launching.as_ref(), &snap, id);
                        if let Some(show) = show_view.as_ref() {
                            let mut video = mpv.filter(|_| on_playing_page).map(|mpv| VideoFrame {
                                mpv,
                                state: &player_state,
                                texture,
                                ambient,
                                render_px: &mut *render_px,
                                thumbnails,
                                pieces: &playing_pieces,
                                has_next,
                                episodes: &drawer,
                                slot: &slot,
                                floating,
                                moving,
                                marks,
                                subtitles: (snap.subtitle_style, snap.subtitle_style_own),
                                live: snap
                                    .now_playing_live
                                    .as_ref()
                                    .map(|ch| (ch, snap.tv.channels.as_slice())),
                                cast: &snap.cast,
                                phone_link: phone_link(&snap),
                                loading_state: snap.loading_state.as_ref(),
                                stats_for_nerds,
                                wheel_volume: snap.settings.wheel_volume,
                                picture: (snap.look, snap.look_own),
                                episode_panel: false,
                                sleep: self.sleep,
                                intro_marker: snap.intro_marker,
                                intro_source: snap.intro_source,
                                skip: torrent::library::choices::IntroSkip::of(&snap.settings),
                                next_countdown: if snap.settings.autoplay_next {
                                    snap.settings.next_countdown
                                } else {
                                    0
                                },
                                transfer: playing_transfer,
                                subsync_busy: snap.subsync_busy,
                                pace: snap.pace.as_ref(),
                                subsync_status: snap.subsync_status.as_deref(),
                                whisper: &snap.whisper,
                                heading: &heading,
                                learn: player_view::Learn::of(&snap),
                                catch_up: snap.settings.catch_up_subtitles,
                                sound_output: snap.sound_output.as_ref(),
                            });
                            watch_view::show(
                                ui,
                                &snap,
                                show,
                                season,
                                video.as_mut(),
                                video_fresh_frame,
                                launching.as_mut(),
                                stats_for_nerds,
                                &mut actions,
                            );
                            return;
                        }
                    }
                    // Live TV manages its own virtualized channel grid scroll so its
                    // header and filter bar stay pinned; other pages scroll as a whole.
                    if matches!(self.screen, Screen::Tv) {
                        let mut video = mpv.filter(|_| on_playing_page).map(|mpv| VideoFrame {
                            mpv,
                            state: &player_state,
                            texture,
                            ambient,
                            render_px: &mut *render_px,
                            thumbnails,
                            pieces: &playing_pieces,
                            has_next,
                            episodes: &drawer,
                            slot: &slot,
                            floating,
                            moving,
                            marks,
                            subtitles: (snap.subtitle_style, snap.subtitle_style_own),
                            cast: &snap.cast,
                            phone_link: phone_link(&snap),
                            live: snap
                                .now_playing_live
                                .as_ref()
                                .map(|ch| (ch, snap.tv.channels.as_slice())),
                            loading_state: snap.loading_state.as_ref(),
                            stats_for_nerds: self.stats_for_nerds,
                            wheel_volume: snap.settings.wheel_volume,
                            picture: (snap.look, snap.look_own),
                            episode_panel: false,
                            sleep: self.sleep,
                            intro_marker: snap.intro_marker,
                            intro_source: snap.intro_source,
                            skip: torrent::library::choices::IntroSkip::of(&snap.settings),
                            next_countdown: if snap.settings.autoplay_next {
                                snap.settings.next_countdown
                            } else {
                                0
                            },
                            transfer: playing_transfer,
                            subsync_busy: snap.subsync_busy,
                            pace: snap.pace.as_ref(),
                            subsync_status: snap.subsync_status.as_deref(),
                            whisper: &snap.whisper,
                            heading: &heading,
                            learn: player_view::Learn::of(&snap),
                            catch_up: snap.settings.catch_up_subtitles,
                            sound_output: snap.sound_output.as_ref(),
                        });
                        tv::show(ui, &snap, video.as_mut(), &mut actions);
                        return;
                    }
                    // Each page keeps its own scroll position, so going back lands
                    // where you were.
                    ScrollArea::vertical()
                        .id_salt(self.screen.scroll_key())
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            match &self.screen {
                                Screen::Home => home::show(ui, &snap, &mut actions),
                                Screen::Series => home::show_kind(
                                    ui,
                                    &snap,
                                    torrent::library::TitleKind::Series,
                                    &mut actions,
                                ),
                                Screen::Movies => home::show_kind(
                                    ui,
                                    &snap,
                                    torrent::library::TitleKind::Movie,
                                    &mut actions,
                                ),
                                Screen::Downloads => downloads::show(ui, &snap, &mut actions),
                                Screen::Watchlist => {
                                    library::show_shelf(
                                        ui,
                                        &snap,
                                        library::Shelf::Watchlist,
                                        &mut actions,
                                    );
                                }
                                Screen::Favorites => {
                                    library::show_shelf(
                                        ui,
                                        &snap,
                                        library::Shelf::Favorites,
                                        &mut actions,
                                    );
                                }
                                Screen::Following => {
                                    following::show(ui, &snap, &mut actions);
                                }
                                Screen::Calendar => {
                                    calendar::show(ui, &snap, &mut actions);
                                }
                                Screen::Search => {
                                    search::show(ui, &snap, title_search, &mut actions);
                                }
                                Screen::Detail(id) => {
                                    detail::show(ui, &snap, id, detail_focus, &mut actions);
                                }
                                Screen::Library => library::show(ui, &snap, &mut actions),
                                Screen::Together => together::show(ui, &snap, &mut actions),
                                Screen::Review => super::review::show(ui, &snap, &mut actions),
                                Screen::Genre(name) => genre::show(ui, &snap, name, &mut actions),
                                Screen::Tv => {}
                                Screen::Settings => {
                                    if let Some(draft) = settings_draft.as_mut() {
                                        let before = draft.clone();
                                        settings::show(ui, draft, &snap, updater, &mut actions);
                                        if *draft != before {
                                            actions.push(Action::UpdateSettings(draft.clone()));
                                        }
                                    }
                                }
                                Screen::Title(id) => {
                                    if snap.shows.iter().all(|s| &s.id != id) {
                                        // On its way, with nothing known to show yet.
                                        ui.add_space(ui.available_height() * 0.42);
                                        ui.vertical_centered(egui::Ui::spinner);
                                    }
                                    if let Some(show) = snap.shows.iter().find(|s| &s.id == id) {
                                        let mut video =
                                            mpv.filter(|_| on_playing_page).map(|mpv| VideoFrame {
                                                mpv,
                                                state: &player_state,
                                                texture,
                                                ambient,
                                                render_px: &mut *render_px,
                                                thumbnails,
                                                pieces: &playing_pieces,
                                                has_next,
                                                episodes: &drawer,
                                                slot: &slot,
                                                floating,
                                                moving,
                                                marks,
                                                subtitles: (
                                                    snap.subtitle_style,
                                                    snap.subtitle_style_own,
                                                ),
                                                live: snap
                                                    .now_playing_live
                                                    .as_ref()
                                                    .map(|ch| (ch, snap.tv.channels.as_slice())),
                                                cast: &snap.cast,
                                                phone_link: phone_link(&snap),
                                                loading_state: snap.loading_state.as_ref(),
                                                stats_for_nerds,
                                                wheel_volume: snap.settings.wheel_volume,
                                                picture: (snap.look, snap.look_own),
                                                episode_panel: false,
                                                sleep: self.sleep,
                                                intro_marker: snap.intro_marker,
                                                intro_source: snap.intro_source,
                                                skip: torrent::library::choices::IntroSkip::of(
                                                    &snap.settings,
                                                ),
                                                next_countdown: if snap.settings.autoplay_next {
                                                    snap.settings.next_countdown
                                                } else {
                                                    0
                                                },
                                                transfer: playing_transfer,
                                                subsync_busy: snap.subsync_busy,
                                                pace: snap.pace.as_ref(),
                                                subsync_status: snap.subsync_status.as_deref(),
                                                whisper: &snap.whisper,
                                                heading: &heading,
                                                learn: player_view::Learn::of(&snap),
                                                catch_up: snap.settings.catch_up_subtitles,
                                                sound_output: snap.sound_output.as_ref(),
                                            });
                                        title_page::show(
                                            ui,
                                            &snap,
                                            show,
                                            season,
                                            video.as_mut(),
                                            thumbnails,
                                            &mut actions,
                                        );
                                    }
                                }
                            }
                            access::keep_in_sight(ui);
                        });
                });
            if let Some((from, by)) = rising.get() {
                theme::lift(ui, from, by);
            }
        }
        self.show_app_menu(&ctx, &snap, sidebar_hidden);
        if mode == Some(VideoMode::Page) && !floating {
            self.motion.drawn = slot.get();
        }

        let layer = egui::Id::NULL.with("sajilo-video");
        // egui hides a layer the first time it shows, to measure it, which left the
        // video black for a frame on its way to full screen. Do that ahead, empty.
        if !floating && egui::AreaState::load(&ctx, layer).is_none() {
            egui::Area::new(layer)
                .fixed_pos(egui::Pos2::ZERO)
                .interactable(false)
                .show(&ctx, |_| {});
        }
        // The video floats above the page while it moves, as the mini player, and in
        // full screen.
        if let (Some(mode), Some(mpv), true) = (mode, self.mpv, floating) {
            let screen = ctx.content_rect();
            let mini = mini_dock.unwrap_or_else(|| {
                Rect::from_min_size(
                    egui::pos2(screen.left() + 14.0, screen.bottom() - 180.0),
                    vec2(220.0, 124.0),
                )
            });
            let target = match mode {
                VideoMode::Full => screen,
                VideoMode::Mini => mini,
                VideoMode::Page => slot.get().unwrap_or(mini),
            };
            let (rect, opacity) = self.motion.place(target, now);
            let unused = std::cell::Cell::new(None);
            let mut video = VideoFrame {
                mpv,
                state: &player_state,
                texture,
                ambient,
                render_px: &mut self.render_px,
                thumbnails: &self.thumbnails,
                pieces: &playing_pieces,
                has_next,
                episodes: &drawer,
                slot: &unused,
                floating: false,
                moving,
                marks,
                subtitles: (snap.subtitle_style, snap.subtitle_style_own),
                live: snap
                    .now_playing_live
                    .as_ref()
                    .map(|ch| (ch, snap.tv.channels.as_slice())),
                cast: &snap.cast,
                phone_link: phone_link(&snap),
                loading_state: snap.loading_state.as_ref(),
                stats_for_nerds: self.stats_for_nerds,
                wheel_volume: snap.settings.wheel_volume,
                picture: (snap.look, snap.look_own),
                episode_panel: false,
                sleep: self.sleep,
                intro_marker: snap.intro_marker,
                intro_source: snap.intro_source,
                skip: torrent::library::choices::IntroSkip::of(&snap.settings),
                next_countdown: if snap.settings.autoplay_next {
                    snap.settings.next_countdown
                } else {
                    0
                },
                transfer: playing_transfer,
                subsync_busy: snap.subsync_busy,
                pace: snap.pace.as_ref(),
                subsync_status: snap.subsync_status.as_deref(),
                whisper: &snap.whisper,
                heading: &heading,
                learn: player_view::Learn::of(&snap),
                catch_up: snap.settings.catch_up_subtitles,
                sound_output: snap.sound_output.as_ref(),
            };
            let place = match mode {
                _ if self.popped.is_some() => player_view::Place::Floating,
                VideoMode::Full => player_view::Place::Full,
                VideoMode::Mini => player_view::Place::Mini,
                VideoMode::Page => player_view::Place::Page,
            };
            // Never faded in: it stands over black, so that is a dark flash.
            let shown = egui::Area::new(layer)
                .fade_in(false)
                .fixed_pos(rect.min)
                .constrain(false)
                .order(egui::Order::Middle)
                .show(&ctx, |ui| {
                    ui.multiply_opacity(opacity);
                    player_view::show(ui, &mut video, rect.size(), place)
                });
            actions.extend(shown.inner.into_iter().map(Action::Video));
        }
        if nothing_playing
            && self.launching.is_none()
            && self.motion.closing(now).is_none()
            && let Some(video) = &mut self.video
        {
            video.shrink(frame);
        }
        // A closed video shrinks and fades out from where it was.
        if let (Some((rect, t)), Some(texture)) = (
            self.motion
                .closing(now)
                .filter(|_| self.launching.is_none()),
            self.video.as_ref().and_then(VideoSurface::last_texture),
        ) {
            let painter = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Middle,
                egui::Id::NULL.with("sajilo-video-closing"),
            ));
            let rect =
                Rect::from_center_size(rect.center(), rect.size() * 0.08f32.mul_add(-t, 1.0));
            let fade = Color32::WHITE.gamma_multiply(1.0 - t);
            painter.rect_filled(rect, 18, Color32::BLACK.gamma_multiply(1.0 - t));
            painter.image(
                texture,
                rect,
                Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                fade,
            );
        }

        if let Some(action) = self.take_pending_resume(&snap) {
            actions.push(action);
        }
        for action in actions {
            self.apply(&ctx, &snap, action);
        }
        self.add_dialog(&ctx);
        self.addon_offer_dialog(&ctx);
        self.file_picker(&ctx, &snap);
        self.remove_dialog(&ctx, &snap);
        self.subtitle_window(&ctx, &snap);
        self.toasts(&ctx, &snap);
        self.vpn_banner(&ctx, &snap);
        self.notice(&ctx, &snap);
        self.profiles.start(&snap);
        let mut commands = Vec::new();
        self.profiles.show(&ctx, &snap, &mut commands);
        for command in commands {
            self.send(command);
        }
        self.update_banner(&ctx, &snap);
    }
}

/// A card above the player with a message and two buttons. `Some(true)` for
/// the first, `Some(false)` for the second.
/// Darkens the whole window by `amount` (0–1), under the question cards.
pub(super) fn dim_picture(ctx: &egui::Context, amount: f32) {
    if amount <= 0.0 {
        return;
    }
    let layer = egui::LayerId::new(egui::Order::Middle, egui::Id::NULL.with("bedtime-dim"));
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "amount is clamped to 0..=1"
    )]
    let alpha = (amount.clamp(0.0, 1.0) * 255.0) as u8;
    ctx.layer_painter(layer)
        .rect_filled(ctx.content_rect(), 0.0, Color32::from_black_alpha(alpha));
}

pub(super) fn timer_card(
    ctx: &egui::Context,
    id: &str,
    icon: Icon,
    text: &str,
    yes: &str,
    no: &str,
) -> Option<bool> {
    let mut answer = None;
    egui::Area::new(egui::Id::NULL.with(id))
        .anchor(Align2::CENTER_BOTTOM, vec2(0.0, -140.0))
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            Frame::new()
                .fill(theme::surface())
                .stroke(egui::Stroke::new(1.0, theme::border()))
                .corner_radius(theme::RADIUS_XL)
                .inner_margin(vec2(18.0, 14.0))
                .shadow(egui::epaint::Shadow {
                    offset: [0, 8],
                    blur: 28,
                    spread: 0,
                    color: Color32::from_black_alpha(120),
                })
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 12.0;
                        ui.label(RichText::new(icons::icon(icon)).size(20.0).color(ACCENT));
                        ui.label(RichText::new(text).size(15.5).strong().color(theme::text()));
                        ui.add_space(8.0);
                        if theme::primary_button(ui, yes).clicked() {
                            answer = Some(true);
                        }
                        if theme::secondary_button(ui, no).clicked() {
                            answer = Some(false);
                        }
                    });
                });
        });
    answer
}

/// What the system's now-playing controls show for the video playing.
pub(super) fn now_playing_info(
    snap: &Snapshot,
    duration_secs: f64,
) -> Option<crate::media_controls::NowPlaying> {
    use crate::media_controls::NowPlaying;
    if let Some(channel) = &snap.now_playing_live {
        return Some(NowPlaying {
            title: channel.name.clone(),
            show: Some(t("Live TV").to_owned()),
            cover_url: channel.logo.clone(),
            duration_secs: 0.0,
        });
    }
    if let Some((show_id, file_id)) = &snap.now_playing {
        let show = snap.shows.iter().find(|s| &s.id == show_id)?;
        let episode = show.episodes.iter().find(|e| e.file_id == *file_id);
        let (title, series) = match episode {
            Some(e) if show.is_series => (e.label.clone(), Some(show.title.clone())),
            _ => (show.title.clone(), None),
        };
        return Some(NowPlaying {
            title,
            show: series,
            cover_url: show.poster_url.clone(),
            duration_secs,
        });
    }
    let (title_id, _) = snap.now_playing_direct.as_ref()?;
    let title = snap.titles.iter().find(|t| &t.id == title_id);
    Some(NowPlaying {
        title: title.map_or_else(|| "Sajilo".to_owned(), |t| t.name.clone()),
        show: None,
        cover_url: title.and_then(|t| t.poster_url.clone()),
        duration_secs,
    })
}

pub(super) fn playing_title_id(snap: &Snapshot) -> Option<String> {
    if let Some((show, _)) = &snap.now_playing {
        return snap
            .shows
            .iter()
            .find(|s| &s.id == show)
            .and_then(|s| s.title_id.clone());
    }
    snap.now_playing_direct
        .as_ref()
        .map(|(title, _)| title.clone())
}

/// The playing series' episodes, for the player's episode list; none for a
/// movie, whose other files are extras. A stream
/// torrent may hold one season or one episode, so the title's other episodes
/// are listed too; choosing one of those finds streams for it.
pub(super) fn drawer_episodes(snap: &Snapshot) -> Vec<player_view::DrawerEpisode> {
    let Some((show_id, file_id)) = &snap.now_playing else {
        return Vec::new();
    };
    let Some(show) = snap.shows.iter().find(|s| &s.id == show_id && s.is_series) else {
        return Vec::new();
    };
    let show = super::queue::whole_series(snap, show);
    show.episodes
        .iter()
        .map(|e| player_view::DrawerEpisode {
            file_id: e.file_id,
            label: e.label.clone(),
            title: e.title.clone(),
            watched: e.watched,
            playing: e.file_id == *file_id,
            ready: e.size > 0 && e.downloaded >= e.size && !e.deleted,
            season: e.season,
            episode: e.episode,
            progress: if e.watched || e.duration_secs <= 0.0 {
                0.0
            } else {
                fraction(e.position_secs, e.duration_secs)
            },
            downloaded: fraction(e.downloaded as f64, e.size as f64),
            deleted: e.deleted,
            duration: e.duration_secs,
        })
        .collect()
}

/// The show (or film, or channel) playing, and the episode, for the top of
/// the player.
pub(super) fn player_heading(
    snap: &Snapshot,
    drawer: &[player_view::DrawerEpisode],
) -> player_view::PlayerHeading {
    if let Some(channel) = &snap.now_playing_live {
        return player_view::PlayerHeading {
            title: channel.name.clone(),
            episode: None,
        };
    }
    let episode_line = |season: u32, episode: u32, name: Option<&str>| {
        let code = format!("S{season} · E{episode}");
        match name.filter(|n| !n.trim().is_empty()) {
            Some(name) => format!("{code}  {name}"),
            None => code,
        }
    };
    if let Some((show_id, _)) = &snap.now_playing {
        let Some(show) = snap.shows.iter().find(|s| &s.id == show_id) else {
            return player_view::PlayerHeading::default();
        };
        let episode = drawer
            .iter()
            .find(|e| e.playing)
            .map(|e| match (e.season, e.episode) {
                (Some(season), Some(number)) => episode_line(season, number, e.title.as_deref()),
                _ => e.title.clone().unwrap_or_else(|| e.label.clone()),
            });
        let title = if show.title.is_empty() {
            &show.name
        } else {
            &show.title
        };
        return player_view::PlayerHeading {
            title: title.clone(),
            episode,
        };
    }
    if let Some((title_id, key)) = &snap.now_playing_direct {
        let title = snap
            .titles
            .iter()
            .find(|t| &t.id == title_id)
            .map(|t| t.name.clone())
            .unwrap_or_default();
        let episode = torrent::library::parse_episode_key(key).map(|(season, number)| {
            let name = snap
                .detail
                .title
                .as_ref()
                .filter(|t| &t.id == title_id)
                .and_then(|t| t.metadata.as_ref())
                .and_then(|m| {
                    m.episodes
                        .iter()
                        .find(|e| e.season == season && e.episode == number)
                })
                .map(|e| e.name.as_str());
            episode_line(season, number, name)
        });
        return player_view::PlayerHeading { title, episode };
    }
    player_view::PlayerHeading::default()
}

/// Saves the player's volume once it has stopped moving, so dragging the slider
/// or holding an arrow key writes the library once, not every frame.
#[derive(Default)]
pub(super) struct VolumeSaver {
    /// A volume and mute that differ from the saved ones, and when they were first
    /// seen like that.
    pending: Option<((f64, bool), Instant)>,
}

impl VolumeSaver {
    /// How long the volume must stay put before it is saved.
    pub(super) const SETTLE: Duration = Duration::from_millis(800);

    /// Looks at the player's volume this frame; returns it when it should be saved.
    pub(super) fn observe(
        &mut self,
        now: Instant,
        current: (f64, bool),
        saved: (f64, bool),
    ) -> Option<(f64, bool)> {
        let same = |a: (f64, bool), b: (f64, bool)| (a.0 - b.0).abs() < 0.5 && a.1 == b.1;
        if same(current, saved) {
            self.pending = None;
            return None;
        }
        match self.pending {
            Some((value, since)) if same(value, current) => {
                if now.duration_since(since) >= Self::SETTLE {
                    self.pending = None;
                    Some(current)
                } else {
                    None
                }
            }
            _ => {
                self.pending = Some((current, now));
                None
            }
        }
    }
}

/// `part` of `whole`, from 0 to 1.
#[expect(
    clippy::cast_possible_truncation,
    reason = "a share for drawing needs no more than f32"
)]
pub(super) fn fraction(part: f64, whole: f64) -> f32 {
    if whole > 0.0 {
        (part / whole).clamp(0.0, 1.0) as f32
    } else {
        0.0
    }
}

/// Starting query for what is playing: its title, the season and episode of a
/// series, and the preferred two-letter subtitle languages.
pub(super) fn subtitle_query_for(snap: &Snapshot) -> SubtitleQuery {
    let playing = snap.now_playing.as_ref().and_then(|(show_id, file_id)| {
        let show = snap.shows.iter().find(|s| &s.id == show_id)?;
        Some((show, show.episodes.iter().find(|e| e.file_id == *file_id)?))
    });
    let title = playing_title_id(snap).and_then(|id| snap.titles.iter().find(|t| t.id == id));
    let kind = title.map(|t| t.kind).or_else(|| {
        playing.map(|(show, _)| {
            if show.is_series {
                TitleKind::Series
            } else {
                TitleKind::Movie
            }
        })
    });
    let episode = playing
        .and_then(|(_, episode)| episode.season.zip(episode.episode))
        .or_else(|| {
            let (_, key) = snap.now_playing_direct.as_ref()?;
            torrent::library::parse_episode_key(key)
        })
        .filter(|_| kind != Some(TitleKind::Movie));
    let languages: Vec<&str> = snap
        .settings
        .subtitle_languages
        .split(',')
        .map(str::trim)
        .filter(|l| l.len() == 2)
        .collect();
    SubtitleQuery {
        text: title
            .map(|t| t.name.clone())
            .or_else(|| playing.map(|(show, _)| show.title.clone()))
            .unwrap_or_default(),
        languages: if languages.is_empty() {
            "en".to_owned()
        } else {
            languages.join(",")
        },
        season: episode.map(|(season, _)| season),
        episode: episode.map(|(_, episode)| episode),
        // Added by the controller, which knows it.
        imdb_id: None,
        kind,
    }
}

/// Whether a downloaded episode is the video with library `key`.
pub(super) fn local_key_matches(
    episode: &torrent::controller::EpisodeView,
    key: &str,
    show: &torrent::controller::ShowView,
) -> bool {
    if let Some((season, number)) = torrent::library::parse_episode_key(key) {
        episode.season == Some(season) && episode.episode == Some(number)
    } else if key == torrent::library::MOVIE_KEY {
        // The film comes before its extras.
        (!show.is_series || show.episodes.len() == 1)
            && show.episodes.first().map(|e| e.file_id) == Some(episode.file_id)
    } else {
        key.strip_prefix('f').and_then(|n| n.parse::<usize>().ok()) == Some(episode.file_id)
    }
}
