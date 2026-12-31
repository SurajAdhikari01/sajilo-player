//! The window: full screen, the pop-out and mini player, the menu bar,
//! system media keys, the sleep timer, join requests and the phone handoff.

use super::{
    Action, Command, Duration, Icon, Instant, KnockAnswer, OPEN_PALETTE, PlayerAction, REPORT_URL,
    Rect, SajiloApp, Screen, Snapshot, ViewportCommand, WINDOW_MIN, dim_picture, egui, knock_card,
    next_episode, now_playing_info, player_view, settings, sleep, theme, timer_card,
};
use crate::ui::i18n::{t, tf};

/// The window going in or out of full screen on a Mac.
///
/// The window itself grows or shrinks (see `full_screen.rs`), and it is the
/// movement: all stays as it was until its size changes, and from then on the
/// video fills the window, whatever size that has, drawn at every step.
pub(super) struct Zoom {
    /// Whether the video filled the window before.
    was_full: bool,
    from: egui::Vec2,
    since: Instant,
    /// The window has begun to change its size.
    resized: bool,
}

/// The longest a zoom takes.
const ZOOM: Duration = Duration::from_millis(1000);

impl SajiloApp {
    fn zoom_window(&mut self, ctx: &egui::Context, on: bool) {
        if cfg!(target_os = "macos") {
            self.zoom = Some(Zoom {
                was_full: self
                    .zoom
                    .take()
                    .filter(|zoom| !zoom.resized)
                    .map_or(!on, |zoom| zoom.was_full),
                from: ctx.content_rect().size(),
                since: Instant::now(),
                resized: false,
            });
        }
        crate::full_screen::set(ctx, on);
    }

    /// Whether the video fills the window in this frame, and whether the window
    /// has just begun to change its size.
    pub(super) fn follow_zoom(&mut self, ctx: &egui::Context) -> (bool, bool) {
        let Some(zoom) = &mut self.zoom else {
            return (self.fullscreen, false);
        };
        if zoom.since.elapsed() >= ZOOM {
            self.zoom = None;
            return (self.fullscreen, false);
        }
        ctx.request_repaint();
        let now = (ctx.content_rect().size() - zoom.from).length() > 1.0;
        let just_now = now && !zoom.resized;
        zoom.resized |= now;
        let full = if zoom.resized {
            self.fullscreen
        } else {
            zoom.was_full
        };
        (full, just_now)
    }

    /// Video full screen. The window itself only changes state when it was not
    /// already full screen, so leaving video full screen never takes the app out of
    /// a full-screen window the viewer chose.
    pub(super) fn set_fullscreen(&mut self, ctx: &egui::Context, on: bool) {
        if self.fullscreen == on {
            return;
        }
        self.fullscreen = on;
        if on {
            // macOS does not always report native full screen, so a window that is
            // maximized or already covers its monitor counts too.
            // Elsewhere a maximized window still has its title bar and the panel.
            let window_full = ctx.input(|i| {
                let v = i.viewport();
                let covers_monitor = match (v.outer_rect, v.monitor_size) {
                    (Some(rect), Some(monitor)) => {
                        rect.width() >= monitor.x - 2.0 && rect.height() >= monitor.y - 2.0
                    }
                    _ => false,
                };
                v.fullscreen.unwrap_or(false)
                    || (cfg!(target_os = "macos")
                        && (v.maximized.unwrap_or(false) || covers_monitor))
            });
            // Moving a maximized window would shrink it for good.
            let movable = !ctx.input(|i| i.viewport().maximized.unwrap_or(false));
            tracing::debug!(window_full, "entering video full screen");
            self.window_made_fullscreen = !window_full;
            if !window_full {
                self.end_pop_out(ctx);
                let main_screen = self.snapshot.borrow().settings.fullscreen_screen
                    == torrent::library::FullscreenScreen::Main;
                if main_screen
                    && movable
                    && let Some(rect) = ctx.input(|i| i.viewport().outer_rect)
                {
                    // The main screen's top left is the desktop's origin on every
                    // system; step in so the menu bar or taskbar can't catch it.
                    self.fullscreen_return = Some((rect.min, false));
                    ctx.send_viewport_cmd(ViewportCommand::OuterPosition(egui::pos2(48.0, 48.0)));
                }
                self.zoom_window(ctx, true);
            }
        } else if std::mem::take(&mut self.window_made_fullscreen) {
            self.zoom_window(ctx, false);
            if let Some((_, waiting)) = &mut self.fullscreen_return {
                *waiting = true;
            }
        }
    }

    /// F11, as in browsers and other players on Linux and Windows: the video fills
    /// the screen while one plays, else the window does.
    pub(super) fn full_screen_key(&mut self, ctx: &egui::Context, playing: bool) {
        if !ctx.input(|i| i.key_pressed(egui::Key::F11)) {
            return;
        }
        if playing {
            self.set_fullscreen(ctx, !self.fullscreen);
        } else {
            let full = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
            crate::full_screen::set(ctx, !full);
        }
    }

    /// Puts a window that full screen moved to the main screen back where it
    /// was, once it has left full screen (moving it before is ignored).
    pub(super) fn return_from_main_screen(&mut self, ctx: &egui::Context) {
        let left_fullscreen = ctx.input(|i| i.viewport().fullscreen) == Some(false);
        if let Some((position, true)) = self.fullscreen_return
            && left_fullscreen
        {
            self.fullscreen_return = None;
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition(position));
        }
    }

    /// Floats the window small above other windows with just the video, or
    /// puts it back as it was.
    pub(super) fn toggle_pop_out(&mut self, ctx: &egui::Context) {
        if self.popped.is_some() || self.pop_out_pending.is_some() {
            self.pop_out_pending = None;
            self.end_pop_out(ctx);
            return;
        }
        let window_fullscreen = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
        self.set_fullscreen(ctx, false);
        if window_fullscreen {
            // macOS animates out of full screen and ignores a resize meanwhile, which
            // left a full-screen window with the video in one corner. Leave full
            // screen first; the window floats once it has.
            crate::full_screen::set(ctx, false);
            self.window_made_fullscreen = false;
            self.pop_out_pending = Some(Instant::now());
            return;
        }
        self.start_pop_out(ctx);
    }

    /// Floats the window once it has left full screen (or after a moment, if the
    /// system never says so).
    pub(super) fn finish_pending_pop_out(&mut self, ctx: &egui::Context) {
        let Some(since) = self.pop_out_pending else {
            return;
        };
        // The window says it left full screen as soon as it is asked to, while
        // macOS still animates out; resizing then strands it in an empty black
        // full-screen space. Wait until it no longer covers its screen.
        let left = ctx.input(|i| {
            let v = i.viewport();
            let covers_monitor = match (v.outer_rect, v.monitor_size) {
                (Some(rect), Some(monitor)) => {
                    rect.width() >= monitor.x - 2.0 && rect.height() >= monitor.y - 2.0
                }
                _ => false,
            };
            v.fullscreen == Some(false) && !covers_monitor
        });
        let waited = since.elapsed();
        if (left && waited >= Duration::from_millis(300)) || waited >= Duration::from_millis(2500) {
            self.pop_out_pending = None;
            self.start_pop_out(ctx);
        } else {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
    }

    pub(super) fn start_pop_out(&mut self, ctx: &egui::Context) {
        let (outer, inner, maximized) = ctx.input(|i| {
            let v = i.viewport();
            (v.outer_rect, v.inner_rect, v.maximized.unwrap_or(false))
        });
        self.popped = Some(PopOut {
            position: outer.map(|r| r.min),
            size: inner.map(|r| r.size()),
            maximized,
        });
        let size = POP_OUT_SIZE;
        if maximized {
            ctx.send_viewport_cmd(ViewportCommand::Maximized(false));
        }
        ctx.send_viewport_cmd(ViewportCommand::MinInnerSize(POP_OUT_MIN));
        ctx.send_viewport_cmd(ViewportCommand::InnerSize(size));
        // The bottom right of where the window was, so it stays on that screen.
        if let Some(outer) = outer {
            let at = pop_out_position(outer, size);
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition(at));
        }
        ctx.send_viewport_cmd(ViewportCommand::WindowLevel(egui::WindowLevel::AlwaysOnTop));
    }

    pub(super) fn end_pop_out(&mut self, ctx: &egui::Context) {
        let Some(popped) = self.popped.take() else {
            return;
        };
        ctx.send_viewport_cmd(ViewportCommand::WindowLevel(egui::WindowLevel::Normal));
        ctx.send_viewport_cmd(ViewportCommand::MinInnerSize(WINDOW_MIN));
        if let Some(size) = popped.size {
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(size.max(WINDOW_MIN)));
        }
        if let Some(position) = popped.position {
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition(position));
        }
        if popped.maximized {
            ctx.send_viewport_cmd(ViewportCommand::Maximized(true));
        }
    }

    pub(super) fn toggle_mini_player(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        self.set_fullscreen(ctx, false);
        let on_playing_page = match &self.screen {
            Screen::Title(id) => super::plays_on(snap, id),
            Screen::Tv => snap.now_playing_live.is_some(),
            _ => false,
        };
        if on_playing_page {
            self.back_or_home();
        } else if snap.now_playing_live.is_some() {
            self.go(Screen::Tv);
        } else if let Some((show, _)) = &snap.now_playing {
            self.go(Screen::Title(show.clone()));
        } else if let Some((title, _)) = &snap.now_playing_direct {
            self.go(Screen::Title(title.clone()));
        }
    }

    /// Does what a menu bar item asks.
    pub(super) fn menu_command(
        &mut self,
        ctx: &egui::Context,
        snap: &Snapshot,
        active: bool,
        command: crate::menubar::MenuCommand,
        actions: &mut Vec<Action>,
    ) {
        use crate::menubar::MenuCommand as M;
        match command {
            M::Settings => self.go(Screen::Settings),
            M::CheckUpdates => {
                self.updater.check(ctx);
                settings::search_for(ctx, "updates");
                self.go(Screen::Settings);
            }
            M::AddMedia => self.add_open = true,
            M::Home => self.go(Screen::Home),
            M::Series => self.go(Screen::Series),
            M::Movies => self.go(Screen::Movies),
            M::LiveTv => self.go(Screen::Tv),
            M::Library => self.go(Screen::Library),
            M::Downloads => self.go(Screen::Downloads),
            M::Search => {
                ctx.data_mut(|d| d.insert_temp(egui::Id::NULL.with(OPEN_PALETTE), true));
            }
            M::FullScreen => {
                let full = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
                crate::full_screen::set(ctx, !full);
            }
            M::Appearance => actions.push(Action::ToggleAppearance),
            M::Shortcuts => player_view::toggle_shortcuts(ctx),
            M::ReportProblem => ctx.open_url(egui::OpenUrl::new_tab(REPORT_URL)),
            M::Quit => ctx.send_viewport_cmd(ViewportCommand::Close),
            M::PlayPause | M::NextEpisode | M::Back10 | M::Forward10 => {
                let Some(mpv) = self.mpv.filter(|_| active) else {
                    return;
                };
                if snap.cast.covers_player {
                    use torrent::controller::CastControlAction;
                    self.send(Command::CastControl(match command {
                        M::PlayPause => player_view::cast_toggle(&snap.cast),
                        M::NextEpisode => CastControlAction::Next,
                        M::Back10 => player_view::cast_jump(&snap.cast, -10.0),
                        _ => player_view::cast_jump(&snap.cast, 10.0),
                    }));
                    return;
                }
                match command {
                    M::PlayPause => {
                        mpv.command("cycle", &["pause"]);
                    }
                    M::NextEpisode => actions.push(Action::Video(PlayerAction::NextEpisode)),
                    M::Back10 => player_view::seek_relative(mpv, -10.0),
                    _ => player_view::seek_relative(mpv, 10.0),
                }
            }
        }
    }

    /// Closing the window would stop the TV: asks first, and can leave the
    /// window out of the way instead.
    pub(super) fn quit_while_casting(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        let Some(device) = &snap.cast.active_device else {
            self.quit_asked = false;
            return;
        };
        if ctx.input(|i| i.viewport().close_requested()) && !self.quit_anyway {
            self.closing = None;
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.quit_asked = true;
        }
        if !self.quit_asked {
            return;
        }
        let text = tf(format!("{} is still playing", device.friendly_name));
        match timer_card(
            ctx,
            "cast-quit",
            Icon::Cast,
            &text,
            t("Keep playing"),
            t("Stop and quit"),
        ) {
            Some(true) => {
                self.quit_asked = false;
                ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
            }
            Some(false) => {
                self.quit_asked = false;
                self.quit_anyway = true;
                self.send(Command::CastControl(
                    torrent::controller::CastControlAction::Stop,
                ));
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
            None => {}
        }
    }

    /// Links from later launches, media keys, and what the system's
    /// now-playing controls show.
    pub(super) fn desktop_hooks(
        &mut self,
        ctx: &egui::Context,
        snap: &Snapshot,
        active: bool,
        player_state: &torrent::player::PlayerState,
    ) -> Vec<Action> {
        use crate::media_controls::{PlayState, Remote};
        let launches = self
            .inbox
            .as_ref()
            .map(crate::single_instance::Inbox::drain)
            .unwrap_or_default();
        for args in launches {
            crate::media_controls::raise(ctx);
            for arg in args {
                self.open_argument(arg);
            }
        }
        self.follow_link_watch(snap, player_state);
        let mut actions = Vec::new();
        for command in crate::menubar::take() {
            self.menu_command(ctx, snap, active, command, &mut actions);
        }
        let Some(mpv) = self.mpv else {
            return actions;
        };
        let presses = self
            .media
            .as_ref()
            .map(crate::media_controls::MediaKeys::presses)
            .unwrap_or_default();
        for press in presses {
            match press {
                Remote::Raise => crate::media_controls::raise(ctx),
                Remote::Quit => ctx.send_viewport_cmd(ViewportCommand::Close),
                _ if !active => {}
                Remote::Play
                | Remote::Pause
                | Remote::Toggle
                | Remote::Next
                | Remote::Restart
                | Remote::SeekBy(_)
                | Remote::SeekTo(_)
                    if snap.cast.covers_player =>
                {
                    use torrent::controller::CastControlAction;
                    self.send(Command::CastControl(match press {
                        Remote::Play => CastControlAction::Play,
                        Remote::Pause => CastControlAction::Pause,
                        Remote::Next => CastControlAction::Next,
                        Remote::Restart => CastControlAction::Seek(0.0),
                        Remote::SeekBy(secs) => player_view::cast_jump(&snap.cast, secs),
                        Remote::SeekTo(secs) => CastControlAction::Seek(secs),
                        _ => player_view::cast_toggle(&snap.cast),
                    }));
                }
                Remote::Play => {
                    mpv.set_property("pause", false);
                }
                Remote::Pause => {
                    mpv.set_property("pause", true);
                }
                Remote::Toggle => {
                    mpv.command("cycle", &["pause"]);
                }
                Remote::Next => {
                    if let Some((show, file_id)) = next_episode(snap) {
                        self.send(Command::Play { show, file_id });
                    }
                }
                Remote::Restart => {
                    mpv.command("seek", &["0", "absolute"]);
                }
                Remote::Stop => actions.push(Action::Video(PlayerAction::Close)),
                Remote::SeekBy(secs) => player_view::seek_relative(mpv, secs),
                Remote::SeekTo(secs) => {
                    mpv.command("seek", &[&format!("{secs:.1}"), "absolute"]);
                }
                Remote::Volume(volume) => {
                    mpv.set_property("volume", volume);
                }
            }
        }
        if let Some(media) = &mut self.media {
            let paused = player_state.paused;
            let position = player_state.position;
            let duration = player_state.duration;
            let playing = active.then(|| now_playing_info(snap, duration)).flatten();
            let state = match (&playing, paused) {
                (None, _) => PlayState::Stopped,
                (Some(_), true) => PlayState::Paused,
                (Some(_), false) => PlayState::Playing,
            };
            media.update(playing.as_ref(), state, position);
        }
        actions
    }

    /// The sleep timer and "Still watching?": pause when due, and the cards
    /// that ask.
    pub(super) fn sleep_and_still_there(
        &mut self,
        ctx: &egui::Context,
        snap: &Snapshot,
        active: bool,
        player_state: &torrent::player::PlayerState,
    ) -> Vec<Action> {
        let mut actions = Vec::new();
        let Some(mpv) = self.mpv.filter(|_| active) else {
            self.sleep = sleep::SleepTimer::Off;
            self.still_there.answered();
            return actions;
        };
        let now = Instant::now();
        let interacted = ctx.input(|i| {
            i.events.iter().any(|e| {
                matches!(
                    e,
                    egui::Event::Key { pressed: true, .. }
                        | egui::Event::PointerButton { pressed: true, .. }
                        | egui::Event::MouseWheel { .. }
                )
            })
        });
        if self.still_there.observe(
            snap.now_playing.as_ref(),
            interacted,
            snap.settings.still_there_after,
        ) {
            mpv.set_property("pause", true);
        }
        let position = player_state.position;
        let duration = player_state.duration;
        let end = snap.marks.credits.unwrap_or(duration);
        match self.sleep.tick(now, position, end) {
            sleep::SleepTick::Nothing => {}
            sleep::SleepTick::Pause => {
                mpv.set_property("pause", true);
                self.sleep = sleep::SleepTimer::Off;
                self.toast = Some((t("Sleep timer paused the video").to_owned(), now));
            }
            sleep::SleepTick::Warn(left) => {
                dim_picture(ctx, sleep::dim_amount(left));
                let text = tf(format!(
                    "Pausing in {}",
                    theme::format_time(left.as_secs_f64().ceil())
                ));
                match timer_card(
                    ctx,
                    "sleep-card",
                    Icon::Moon,
                    &text,
                    "+10 min",
                    t("Turn off"),
                ) {
                    Some(true) => self.sleep = self.sleep.snooze(now),
                    Some(false) => self.sleep = sleep::SleepTimer::Off,
                    None => ctx.request_repaint_after(Duration::from_millis(250)),
                }
            }
        }
        let still_dim = ctx.animate_bool_with_time(
            egui::Id::NULL.with("still-dim"),
            self.still_there.asking,
            1.5,
        );
        if still_dim > 0.0 {
            dim_picture(ctx, still_dim * sleep::MAX_DIM);
        }
        if self.still_there.asking {
            let show = now_playing_info(snap, 0.0)
                .and_then(|p| p.show.or(Some(p.title)))
                .unwrap_or_default();
            let text = tf(format!("Still watching {show}?"));
            match timer_card(ctx, "still-card", Icon::Tv, &text, t("Continue"), t("Stop")) {
                Some(true) => {
                    self.still_there.answered();
                    mpv.set_property("pause", false);
                }
                Some(false) => {
                    self.still_there.answered();
                    actions.push(Action::Video(PlayerAction::Close));
                }
                None => {}
            }
        }
        self.phone_handoff(ctx, snap, mpv, player_state, now);
        actions
    }

    /// A device asks to join home sharing: ask here, over any screen.
    pub(super) fn knock_prompt(&mut self, ctx: &egui::Context) {
        let (knock, more) = {
            let snap = std::sync::Arc::clone(&self.snapshot.borrow());
            let waiting: Vec<_> = snap
                .home
                .knocks
                .iter()
                .filter(|k| !self.knocks_later.contains(&k.id))
                .cloned()
                .collect();
            (waiting.first().cloned(), waiting.len().saturating_sub(1))
        };
        let Some(knock) = knock else {
            return;
        };
        if self.knock_alerted.as_ref() != Some(&knock.id) {
            self.knock_alerted = Some(knock.id.clone());
            // Wherever the person is: bounce the Dock icon or flash the taskbar.
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(
                egui::UserAttentionType::Informational,
            ));
        }
        match knock_card(ctx, &knock, more) {
            Some(KnockAnswer::Allow) => self.send(Command::AnswerDevice {
                id: knock.id,
                allow: true,
            }),
            Some(KnockAnswer::Block) => self.send(Command::AnswerDevice {
                id: knock.id,
                allow: false,
            }),
            Some(KnockAnswer::Later) => {
                self.knocks_later.insert(knock.id);
            }
            None => {}
        }
    }

    /// Playing again here after the phone got further: offer to continue
    /// from the phone's place, for a little while.
    pub(super) fn phone_handoff(
        &mut self,
        ctx: &egui::Context,
        snap: &Snapshot,
        mpv: &torrent::remote::Remote,
        player_state: &torrent::player::PlayerState,
        now: Instant,
    ) {
        use torrent::cast::handoff::{Resume, resume_choice};
        const OFFER_FOR: Duration = Duration::from_secs(15);
        let started = self.handoff_was_paused && !player_state.paused;
        self.handoff_was_paused = player_state.paused;
        if started && snap.cast.active_device.is_none() {
            let remote = snap.cast.phone_here;
            if let Resume::Offer { remote_secs } =
                resume_choice(player_state.position, remote, player_state.duration)
                && self.handoff_declined != Some(remote_secs)
            {
                self.handoff_offer = Some((remote_secs, now));
            }
        }
        let Some((remote_secs, since)) = self.handoff_offer else {
            return;
        };
        if now.duration_since(since) > OFFER_FOR {
            self.handoff_offer = None;
            return;
        }
        let text = tf(format!(
            "Your phone got to {}",
            theme::format_time(remote_secs)
        ));
        match timer_card(
            ctx,
            "handoff-card",
            Icon::Smartphone,
            &text,
            t("Continue from there"),
            t("Stay here"),
        ) {
            Some(true) => {
                mpv.command("seek", &[&format!("{remote_secs:.3}"), "absolute"]);
                self.handoff_offer = None;
            }
            Some(false) => {
                self.handoff_offer = None;
                self.handoff_declined = Some(remote_secs);
            }
            None => ctx.request_repaint_after(Duration::from_millis(500)),
        }
    }
}

/// The floating window: a 16:9 video.
pub(super) const POP_OUT_SIZE: egui::Vec2 = egui::Vec2::new(480.0, 270.0);
pub(super) const POP_OUT_MIN: egui::Vec2 = egui::Vec2::new(320.0, 180.0);

/// How the window was before it floated on top.
pub(super) struct PopOut {
    position: Option<egui::Pos2>,
    size: Option<egui::Vec2>,
    maximized: bool,
}

/// The floating window's spot: tucked into the bottom right of where the
/// window was, so it stays on the same screen.
pub(super) fn pop_out_position(window: Rect, size: egui::Vec2) -> egui::Pos2 {
    const MARGIN: f32 = 24.0;
    let x = (window.right() - size.x - MARGIN).max(window.left());
    let y = (window.bottom() - size.y - MARGIN).max(window.top());
    egui::pos2(x, y)
}
