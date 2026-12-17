//! The in-window video player: the video itself plus transport controls.
//!
//! Controls talk to mpv directly (pause, seek, volume, tracks); everything that
//! affects downloading goes through the controller.

use eframe::egui::{self, Align2, Color32, FontId, Rect, Sense, Stroke, Ui, Vec2, pos2, vec2};
use libmpv2::Mpv;

use super::access;
use super::icons::{self, Icon};
use super::player_menu;
use super::theme::{self, ACCENT};

/// What the viewer asked the player to do that the app must handle.
pub enum PlayerAction {
    Close,
    ToggleFullscreen,
    /// Toggle the borderless desktop Mini-Player (`PiP`) window.
    TogglePip,
    /// Shrink the whole window to the video, floating above other windows.
    TogglePopOut,
    /// Set or turn off the sleep timer.
    SetSleepTimer(SleepChoice),
    /// Mark where this title's opening runs, or forget it with `None`.
    SetIntroMarker(Option<(f64, f64)>),
    /// Open the title page of what is playing (from the mini player).
    Expand,
    /// Open the online subtitle search.
    SearchSubtitles,
    /// Align the active subtitle track to the video's speech.
    SyncSubtitles,
    /// Make subtitles from the video's speech (`E5`).
    MakeSubtitles(torrent::transcribe::Output),
    /// Play the next episode of the series.
    NextEpisode,
    /// Play another episode of the series, by file id.
    PlayEpisode(usize),
    /// Find streams for an episode the playing torrent doesn't hold, and play it.
    FindEpisode {
        season: u32,
        episode: u32,
    },
    /// Change the picture or sound: for this title only (`own`), else
    /// everywhere. `None` drops the title's own look.
    SetLook {
        look: Option<Picture>,
        own: bool,
    },
    /// Leave the video page (or full screen) while it keeps playing.
    Back,
    /// Change how subtitles look: for this title only (`own`), else everywhere.
    /// `None` drops the title's own style.
    SetSubtitleStyle {
        style: Option<torrent::player::SubtitleStyle>,
        own: bool,
    },
    /// Switch to another Live TV channel from the player's channel drawer.
    PlayChannel(String),
    /// Scan for DLNA TVs and ensure the LAN web player URL is ready.
    DiscoverCastDevices,
    /// Start home sharing so a phone can pick up this video.
    OpenPhone,
    /// Start casting to the DLNA renderer with this UDN.
    CastToDevice(String),
    /// Control playback on the active DLNA renderer.
    CastControl(torrent::controller::CastControlAction),
    /// Stop casting and resume playback locally on the laptop.
    StopCast,
    /// Open the Streams drawer to switch to another source.
    SwitchSource,
    /// Show or hide the episode panel beside the player.
    ToggleEpisodePanel,
}

/// A sleep timer picked in the More menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SleepChoice {
    Off,
    Minutes(u64),
    EndOfVideo,
}

/// The video texture for this frame and the pixel size it should be rendered at next.
/// The picture and sound choices the player menu changes: fit, enhancement,
/// smooth motion and loudness levelling.
pub type Picture = torrent::library::look::Look;

#[expect(
    clippy::struct_excessive_bools,
    reason = "independent per-frame facts the window passes in"
)]
pub struct VideoFrame<'a> {
    pub mpv: &'static Mpv,
    /// Live playback properties from `mpv-events` (never blocks on `mpv`).
    pub state: &'a torrent::player::PlayerState,
    pub texture: Option<egui::TextureId>,
    pub render_px: &'a mut [i32; 2],
    /// Seek-bar preview frames.
    pub thumbnails: &'a crate::thumbnails::Thumbnailer,
    /// Piece map of the playing file (0–255 per cell), to know what is downloaded.
    pub pieces: &'a [u8],
    /// A next episode exists, so show the skip button.
    pub has_next: bool,
    /// The series' episodes, for the episode list; empty for a film.
    pub episodes: &'a [DrawerEpisode],
    /// Where the layout put the video this frame.
    pub slot: &'a std::cell::Cell<Option<Rect>>,
    /// Only reserve the space: the app draws the video on top while it animates.
    pub floating: bool,
    /// The video is moving between places; keep the controls out of the way.
    pub moving: bool,
    /// The opening and end credits, from the file's chapters.
    pub marks: torrent::player::Marks,
    /// How subtitles look for this title, and whether the style is its own.
    pub subtitles: (torrent::player::SubtitleStyle, bool),
    /// Active Live TV channel and channel list for quick switching, if playing live.
    pub live: Option<(
        &'a torrent::controller::TvChannelView,
        &'a [torrent::controller::TvChannelView],
    )>,
    /// LAN casting state (DLNA devices, active TV remote, and web player URL).
    pub cast: &'a torrent::controller::CastView,
    /// The link a phone scans to carry on with this video: home sharing's,
    /// else the single-video web player's.
    pub phone_link: Option<&'a str>,
    /// Active startup race / loading state for Stats for Nerds.
    pub loading_state: Option<&'a torrent::controller::LoadingSnapshot>,
    /// Whether the `I` ("Stats for Nerds") overlay is toggled on.
    pub stats_for_nerds: bool,
    /// Scrolling over the video changes the volume.
    pub wheel_volume: bool,
    /// Picture fit, enhancement, smooth motion and loudness levelling, and
    /// whether they are this title's own.
    pub picture: (Picture, bool),
    /// The page beside the player has an episode panel: the Episodes button
    /// toggles it instead of opening its own menu.
    pub episode_panel: bool,
    /// The sleep timer as set.
    pub sleep: super::sleep::SleepTimer,
    /// The viewer's own intro marker for this title.
    pub intro_marker: Option<(f64, f64)>,
    /// Where the opening being skipped came from.
    pub intro_source: Option<torrent::player::IntroSource>,
    /// Over intros and recaps: nothing, a Skip button, or skipping by itself.
    pub skip: torrent::library::choices::IntroSkip,
    /// Seconds the Next episode card counts down from; 0 for no countdown.
    pub next_countdown: u32,
    /// How the playing torrent is doing, for Stats for nerds.
    pub transfer: Option<super::stats::Transfer>,
    /// True while speech-to-subtitle alignment is running.
    pub subsync_busy: bool,
    /// Status message from the last speech-to-subtitle alignment.
    pub subsync_status: Option<&'a str>,
    /// Subtitles from speech: models and progress.
    pub whisper: &'a torrent::controller::WhisperView,
    /// What is playing, shown beside Back while the controls are up.
    pub heading: &'a PlayerHeading,
}

/// The name of what is playing, for the top of the player.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlayerHeading {
    /// The show or film.
    pub title: String,
    /// `S1 · E2  Episode name`, for an episode.
    pub episode: Option<String>,
}

/// One episode in the player's episode list.
/// The `file_id` of a listed episode that no file of the torrent holds.
pub const NOT_HELD: usize = usize::MAX;

#[expect(
    clippy::struct_excessive_bools,
    reason = "independent facts about one row of the list"
)]
pub struct DrawerEpisode {
    /// [`NOT_HELD`] for an episode the playing torrent doesn't have.
    pub file_id: usize,
    /// `S01E02`.
    pub label: String,
    /// Episode name, when known.
    pub title: Option<String>,
    pub watched: bool,
    pub playing: bool,
    /// On disk, so it starts straight away.
    pub ready: bool,
    pub season: Option<u32>,
    pub episode: Option<u32>,
    /// How far it was watched, 0 to 1; 0 when not started or finished.
    pub progress: f32,
    /// Share of the file on disk, 0 to 1.
    pub downloaded: f32,
    /// Removed after watching; playing it fetches it again.
    pub deleted: bool,
    /// Length in seconds, once known.
    pub duration: f64,
}

/// Playback state read from mpv each frame.
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent mpv flags read each frame"
)]
pub(super) struct Status {
    paused: bool,
    pub(super) position: f64,
    duration: f64,
    cached_until: f64,
    volume: f64,
    muted: bool,
    waiting: bool,
    buffering_pct: i64,
    /// Playback speed, 1.0 normally.
    pub(super) speed: f64,
    /// A seek is still finding its spot (fetching it, for a torrent).
    seeking: bool,
    /// HDR format of the video, for the badge.
    hdr: torrent::player::HdrKind,
}

impl Status {
    fn from_state(state: &torrent::player::PlayerState) -> Self {
        Self {
            paused: state.paused,
            position: state.position,
            duration: state.duration,
            cached_until: state.position + state.cached_secs,
            volume: state.volume,
            muted: state.muted,
            speed: state.speed,
            waiting: state.paused_for_cache || !state.position_known,
            buffering_pct: state.buffering_pct,
            seeking: state.seeking,
            hdr: state.hdr,
        }
    }
}

/// How long a seek runs before "Loading…" shows, in seconds: quick seeks
/// within what is downloaded don't flash it.
const SLOW_SEEK_SECS: f64 = 0.4;

/// Whether a seek that started at `since` (if one is running) has taken long
/// enough to say so.
fn seek_is_slow(since: Option<f64>, now: f64) -> bool {
    since.is_some_and(|started| now - started >= SLOW_SEEK_SECS)
}

/// Tracks when the running seek began; true once it is slow.
fn slow_seek(ui: &Ui, seeking: bool) -> bool {
    let id = egui::Id::NULL.with("player-seek-started");
    let now = ui.input(|i| i.time);
    let since = ui.ctx().data_mut(|d| {
        if seeking {
            Some(*d.get_temp_mut_or_insert_with(id, || now))
        } else {
            d.remove::<f64>(id);
            None
        }
    });
    if since.is_some() {
        // No new frames arrive while seeking: keep checking.
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(100));
    }
    seek_is_slow(since, now)
}

/// "Loading…" over the last frame while a seek fetches its spot.
fn loading_pill(ui: &mut Ui, rect: Rect, compact: bool) {
    ui.painter()
        .rect_filled(rect, 0, Color32::from_black_alpha(51));
    if compact {
        let spinner = Rect::from_center_size(rect.center(), vec2(44.0, 44.0));
        ui.place(
            spinner,
            egui::Spinner::new().size(44.0).color(Color32::WHITE),
        );
        return;
    }
    let pill = Rect::from_center_size(rect.center(), vec2(132.0, 36.0));
    ui.painter()
        .rect_filled(pill, 18, Color32::from_black_alpha(200));
    let spinner =
        Rect::from_center_size(pos2(pill.left() + 24.0, pill.center().y), vec2(16.0, 16.0));
    ui.place(
        spinner,
        egui::Spinner::new().size(16.0).color(Color32::WHITE),
    );
    ui.painter().text(
        pos2(pill.left() + 42.0, pill.center().y),
        Align2::LEFT_CENTER,
        "Loading…",
        FontId::proportional(13.0),
        Color32::WHITE,
    );
}

/// Where the video is drawn, which decides its controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// On the title or TV page.
    Page,
    /// The corner mini player.
    Mini,
    /// Full screen.
    Full,
    /// The small window floating on top of other windows.
    Floating,
}

/// Draws the video in `size` and its controls.
pub fn show(
    ui: &mut Ui,
    video: &mut VideoFrame<'_>,
    size: Vec2,
    place: Place,
) -> Vec<PlayerAction> {
    let compact = place == Place::Mini;
    let fullscreen = place == Place::Full;
    // The floating window is small: it gets its own controls and no prompts.
    let small = compact || place == Place::Floating;
    let mut actions = Vec::new();
    let sense = if place == Place::Floating {
        Sense::click_and_drag()
    } else {
        Sense::click()
    };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    if place == Place::Floating && response.drag_started() {
        // The floating window has no room for a title bar: drag the video to move it.
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
    }
    video.slot.set(Some(rect));
    if video.floating {
        return actions;
    }
    // Keep mpv's render size while the video glides between places: resizing its
    // framebuffer every frame of the move made the animation stutter. The frame is
    // scaled meanwhile and re-rendered sharp once it lands.
    if !video.moving {
        let ppp = ui.ctx().pixels_per_point();
        *video.render_px = [px(rect.width() * ppp), px(rect.height() * ppp)];
    }

    let radius = if compact { 12 } else { 0 };
    ui.painter().rect_filled(rect, radius, Color32::BLACK);
    if let Some(texture) = video.texture {
        egui::Image::new((texture, rect.size()))
            .corner_radius(radius)
            .paint_at(ui, rect);
    }

    if !compact {
        seek_flash(ui, rect);
    }
    let mpv = video.mpv;
    let status = Status::from_state(video.state);
    if !compact && !video.moving && video.texture.is_some() {
        pause_indicator(ui, rect, &status);
    }
    if status.waiting && (compact || video.texture.is_some()) {
        if compact {
            let spinner = Rect::from_center_size(rect.center(), vec2(44.0, 44.0));
            ui.place(
                spinner,
                egui::Spinner::new().size(44.0).color(Color32::WHITE),
            );
        } else {
            // Keep the last frame frozen at 80% brightness and float a compact pill.
            ui.painter()
                .rect_filled(rect, 0, Color32::from_black_alpha(51));
            let now_secs = ui.input(|i| i.time);
            let rebuf_id = egui::Id::NULL.with("rebuffer-history");
            let rebuffer_count = ui.ctx().data_mut(|d| {
                let (was_waiting, mut times): (bool, Vec<f64>) =
                    d.get_temp(rebuf_id).unwrap_or((false, Vec::new()));
                times.retain(|t| now_secs - *t <= 60.0);
                if !was_waiting {
                    times.push(now_secs);
                }
                let count = times.len();
                d.insert_temp(rebuf_id, (true, times));
                count
            });
            let pill_w = if rebuffer_count >= 2 { 258.0 } else { 148.0 };
            let pill_rect = Rect::from_center_size(rect.center(), vec2(pill_w, 36.0));
            ui.painter()
                .rect_filled(pill_rect, 18, Color32::from_black_alpha(200));
            let mut pill_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(pill_rect)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            pill_ui.add_space(14.0);
            let label = if status.buffering_pct > 0 {
                format!("Buffering {}%", status.buffering_pct.clamp(0, 100))
            } else {
                "Buffering…".to_owned()
            };
            pill_ui.label(egui::RichText::new(label).size(13.0).color(Color32::WHITE));
            if rebuffer_count >= 2 {
                pill_ui.add_space(10.0);
                if theme::pill(&mut pill_ui, "Switch Source", false).clicked() {
                    actions.push(PlayerAction::SwitchSource);
                }
            }
        }
    } else if !compact {
        let rebuf_id = egui::Id::NULL.with("rebuffer-history");
        let now_secs = ui.input(|i| i.time);
        ui.ctx().data_mut(|d| {
            if let Some((_, mut times)) = d.get_temp::<(bool, Vec<f64>)>(rebuf_id) {
                times.retain(|t| now_secs - *t <= 60.0);
                d.insert_temp(rebuf_id, (false, times));
            }
        });
    }
    if !status.waiting && slow_seek(ui, status.seeking) && video.texture.is_some() {
        loading_pill(ui, rect, compact);
    }
    if video.stats_for_nerds && !compact {
        if let Some(state) = video.loading_state {
            super::launch::paint_stats_for_nerds(ui, rect, state);
        } else {
            super::stats::paint(ui, rect, video.mpv, video.transfer);
        }
    }

    if response.double_clicked() {
        actions.push(match place {
            Place::Mini => PlayerAction::Expand,
            Place::Floating => PlayerAction::TogglePopOut,
            Place::Page | Place::Full => PlayerAction::ToggleFullscreen,
        });
    } else if response.clicked() && !compact {
        toggle_pause(mpv, status.paused);
    }

    // Keep the controls (and so any open menu) up while a menu is open, even when the
    // pointer moves onto the part of the menu that sticks out above the video.
    // Otherwise they hide after a short rest of the mouse, unless it is on the bar itself.
    let show_controls = !video.moving
        && (status.paused
            || egui::Popup::is_any_open(ui.ctx())
            || (ui.rect_contains_pointer(rect) && !pointer_resting(ui, rect)));
    // Fade the controls in and out instead of popping them.
    let opacity =
        ui.ctx()
            .animate_bool_with_time(ui.scope_id().with("controls"), show_controls, 0.2);
    let lift = match place {
        Place::Mini => 0.0,
        Place::Floating => FLOAT_BAR,
        Place::Page | Place::Full => 110.0,
    };
    lift_subtitles(ui, mpv, rect, lift * opacity);
    // What N and S may do this frame; the prompts below fill in the intro.
    ui.ctx().data_mut(|d| {
        d.insert_temp(next_available_id(), video.has_next && !compact);
        d.insert_temp::<Option<f64>>(intro_available_id(), None);
    });
    if !compact && video.wheel_volume && response.hovered() && !egui::Popup::is_any_open(ui.ctx()) {
        wheel_volume(ui, mpv, &status);
    }
    if !small && video.has_next && !video.moving {
        let prompt = NextPrompt {
            marks: video.marks,
            countdown: video.next_countdown,
        };
        next_episode_prompt(ui, rect, prompt, &status, opacity, &mut actions);
    }
    if video.skip == torrent::library::choices::IntroSkip::Auto
        && !video.moving
        && let Some(end) = auto_skip_target(video.marks, status.position)
    {
        let _ignored = mpv.command("seek", &[&format!("{end:.3}"), "absolute"]);
    }
    if !small && !video.moving {
        ui.ctx().data_mut(|d| {
            d.insert_temp(
                intro_available_id(),
                skip_target(video.marks, status.position),
            );
        });
    }
    if !small && !video.moving && video.skip != torrent::library::choices::IntroSkip::Off {
        skip_prompt(
            ui,
            rect,
            mpv,
            video.marks.recap,
            "Skip recap",
            "Jump past the recap",
            &status,
            opacity,
        );
        skip_prompt(
            ui,
            rect,
            mpv,
            video.marks.intro,
            "Skip intro",
            "Jump past the opening",
            &status,
            opacity,
        );
    }
    if opacity <= 0.0 {
        if fullscreen {
            ui.ctx().set_cursor_icon(egui::CursorIcon::None);
        }
        return actions;
    }

    let mut controls = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    controls.multiply_opacity(opacity);
    if compact {
        compact_controls(&controls, rect, mpv, &status, &mut actions);
    } else if place == Place::Floating {
        float_controls(&controls, rect, video, &status, &mut actions);
    } else {
        full_controls(
            &mut controls,
            rect,
            video,
            &status,
            fullscreen,
            &mut actions,
        );
        let help_id = egui::Id::NULL.with("player-shortcuts-open");
        if ui
            .ctx()
            .data(|d| d.get_temp::<bool>(help_id).unwrap_or(false))
        {
            shortcuts_overlay(&controls, rect, help_id);
        }
    }
    actions
}

/// Scrolling over the video turns the volume up or down, and the page does not
/// scroll with it.
fn wheel_volume(ui: &Ui, mpv: &Mpv, status: &Status) {
    let delta = ui.input_mut(|i| {
        let delta = i.smooth_scroll_delta.y;
        i.smooth_scroll_delta = Vec2::ZERO;
        delta
    });
    if let Some(volume) = wheel_step(status.volume, delta) {
        let _ignored = mpv.set_property("volume", volume);
        if status.muted && volume > 0.0 {
            let _ignored = mpv.set_property("mute", false);
        }
    }
}

/// The volume after scrolling `delta` points (up is louder), or `None` when it
/// does not change. About 5% per notch of a mouse wheel.
fn wheel_step(volume: f64, delta: f32) -> Option<f64> {
    if delta.abs() < 0.5 {
        return None;
    }
    let next = f64::from(delta).mul_add(0.1, volume).clamp(0.0, 100.0);
    ((next - volume).abs() > f64::EPSILON).then_some(next)
}

/// Seconds without mouse movement before the controls hide.
const HIDE_AFTER_SECS: f64 = 2.5;

/// Whether the mouse has been still over the video (but not on its control bar) for
/// `HIDE_AFTER_SECS`.
fn pointer_resting(ui: &Ui, rect: Rect) -> bool {
    let id = ui.scope_id().with("pointer-last-moved");
    let (now, moved) = ui.input(|i| {
        (
            i.time,
            i.pointer.delta() != Vec2::ZERO || i.pointer.any_down(),
        )
    });
    let last = if moved {
        ui.ctx().data_mut(|d| d.insert_temp(id, now));
        now
    } else {
        ui.ctx().data_mut(|d| *d.get_temp_mut_or(id, now))
    };
    let on_bar = ui
        .ctx()
        .pointer_hover_pos()
        .is_some_and(|p| p.y >= rect.bottom() - 96.0);
    let idle = now - last;
    if idle < HIDE_AFTER_SECS {
        #[expect(clippy::cast_possible_truncation, reason = "a few seconds")]
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs_f32(
                (HIDE_AFTER_SECS - idle) as f32,
            ));
    }
    !on_bar && idle >= HIDE_AFTER_SECS
}

fn full_controls(
    ui: &mut Ui,
    rect: Rect,
    video: &VideoFrame<'_>,
    status: &Status,
    fullscreen: bool,
    actions: &mut Vec<PlayerAction>,
) {
    if let Some(device) = &video.cast.active_device {
        cast_remote_controls(ui, rect, video, device, fullscreen, actions);
        return;
    }
    let mpv = video.mpv;
    let bar_height = 150.0;
    let bar = Rect::from_min_max(pos2(rect.left(), rect.bottom() - bar_height), rect.max);
    theme::vertical_gradient(
        ui,
        bar,
        Color32::TRANSPARENT,
        Color32::from_black_alpha(220),
    );

    // Top bar: a soft shade with Back on the left; it fades with the other controls.
    let top = Rect::from_min_max(rect.min, pos2(rect.right(), rect.top() + 84.0));
    theme::vertical_gradient(
        ui,
        top,
        Color32::from_black_alpha(170),
        Color32::TRANSPARENT,
    );
    if back_button(ui, rect.left_top() + vec2(18.0, 14.0), fullscreen).clicked() {
        actions.push(PlayerAction::Back);
    }

    // Close in the top-right corner.
    let close = Rect::from_min_size(rect.right_top() + vec2(-52.0, 14.0), vec2(38.0, 38.0));
    let heading_left = rect.left() + 18.0 + BACK_SIDE + 14.0;
    let heading_right = close.left()
        - if status.hdr.badge().is_some() {
            80.0
        } else {
            16.0
        };
    player_heading(
        ui,
        heading_left..=heading_right,
        rect.top() + 33.0,
        video.heading,
    );
    if round_button(ui, close, Icon::X, "Close video").clicked() {
        actions.push(PlayerAction::Close);
    }
    if let Some(badge) = status.hdr.badge() {
        hdr_badge(ui, pos2(close.left() - 10.0, close.center().y), badge);
    }

    // Layout: a full-width seek bar, then a row of dark capsules: play on its own,
    // then volume and time on the left, and every other control grouped on the right.
    let row: f32 = 48.0;
    let row_top = rect.bottom() - row - 16.0;
    let y = row_top + row / 2.0;
    let track = Rect::from_min_max(
        pos2(rect.left() + 20.0, row_top - 22.0),
        pos2(rect.right() - 20.0, row_top - 18.0),
    );
    if video.live.is_none() {
        seek_bar(ui, track, video, status);
    }

    // Decide what fits before drawing: on a narrow window the less-used buttons fold
    // into a More menu, then the end time, the volume slider and the total go, so
    // nothing ever overlaps.
    let has_episodes = video.episodes.len() > 1;
    let has_live_channels = video.live.is_some_and(|(_, chs)| !chs.is_empty());
    let list_slots = if has_episodes || has_live_channels {
        1.0
    } else {
        0.0
    };
    let time_texts = time_texts(video, status);
    let time_widths: Vec<f32> = time_texts
        .iter()
        .map(|text| {
            ui.painter()
                .layout_no_wrap(text.clone(), FontId::proportional(15.0), Color32::WHITE)
                .size()
                .x
                .min(LIVE_BADGE_MAX)
                + 32.0
        })
        .collect();
    let mut x = rect.left() + 16.0;
    let left_fixed = PLAY_GROUP + 8.0 + if video.has_next { row + 8.0 } else { 0.0 };
    // Live TV can't be handed to a TV or phone: the LAN server only serves
    // torrents and direct streams, so cast and phone are left out.
    let can_cast = video.live.is_none();
    let cast_slots = if can_cast { 0.0 } else { -2.0 };
    let fit = fit_bar(
        rect.width() - 32.0 - left_fixed,
        6.0 + list_slots + cast_slots,
        4.0 + list_slots + cast_slots.max(-1.0),
        &time_widths,
    );

    // Play / pause between back and forward 10 seconds, in one capsule.
    let transport = Rect::from_min_size(pos2(x, row_top), vec2(PLAY_GROUP, row));
    capsule(ui, transport);
    let back = Rect::from_center_size(pos2(transport.left() + 26.0, y), vec2(40.0, 40.0));
    let play = Rect::from_center_size(transport.center(), vec2(row, row));
    let forward = Rect::from_center_size(pos2(transport.right() - 26.0, y), vec2(40.0, 40.0));
    let now = ui.input(|i| i.time);
    let jump = jump_secs(ui.ctx());
    for (rect, icon, tip, secs) in [
        (
            back,
            Icon::RotateCcw,
            format!("Back {jump} seconds (J)"),
            -jump,
        ),
        (
            forward,
            Icon::RotateCw,
            format!("Forward {jump} seconds (L)"),
            jump,
        ),
    ] {
        if jump_button(ui, rect, icon, &tip, jump).clicked() {
            seek_relative(mpv, secs);
            note_skip(ui.ctx(), secs > 0.0, secs.abs(), now);
        }
    }
    let play_icon = if status.paused {
        Icon::Play
    } else {
        Icon::Pause
    };
    if icon_button(ui, play, play_icon, "Play / pause (Space or K)").clicked() {
        toggle_pause(mpv, status.paused);
    }
    x += PLAY_GROUP + 8.0;

    if video.has_next {
        let next = Rect::from_min_size(pos2(x, row_top), vec2(row, row));
        capsule(ui, next);
        if icon_button(ui, next, Icon::SkipForward, "Next episode").clicked() {
            actions.push(PlayerAction::NextEpisode);
        }
        x += row + 8.0;
    }

    // Volume: icon plus slider in one capsule (just the icon when space is short).
    let volume_width = if fit.slider { VOLUME_WIDTH } else { row };
    let volume = Rect::from_min_size(pos2(x, row_top), vec2(volume_width, row));
    capsule(ui, volume);
    let volume_icon = if status.muted || status.volume <= 0.0 {
        Icon::VolumeX
    } else {
        Icon::Volume2
    };
    if icon_button(
        ui,
        Rect::from_min_size(volume.min, vec2(row, row)),
        volume_icon,
        "Mute (M)",
    )
    .clicked()
    {
        let _ignored = mpv.set_property("mute", !status.muted);
    }
    if fit.slider {
        volume_slider(
            ui,
            Rect::from_min_size(pos2(volume.left() + row - 4.0, y - 12.0), vec2(96.0, 24.0)),
            mpv,
            status,
        );
    }
    x = volume.right() + 8.0;

    // Time (or the LIVE badge for Live TV), in the longest form that fits.
    if let Some(index) = fit.time
        && let (Some(text), Some(&width)) = (time_texts.get(index), time_widths.get(index))
    {
        let time_rect = Rect::from_min_size(pos2(x, row_top), vec2(width, row));
        capsule(ui, time_rect);
        if video.live.is_some() {
            ui.painter().text(
                pos2(time_rect.left() + 16.0, time_rect.center().y),
                Align2::LEFT_CENTER,
                "●",
                FontId::proportional(11.0),
                ACCENT,
            );
            let mut job = egui::text::LayoutJob::simple_singleline(
                text.trim_start_matches("●  ").to_owned(),
                FontId::proportional(14.5),
                Color32::WHITE,
            );
            job.wrap = egui::text::TextWrapping::truncate_at_width(time_rect.width() - 46.0);
            let galley = ui.painter().layout_job(job);
            ui.painter().galley(
                pos2(
                    time_rect.left() + 30.0,
                    time_rect.center().y - galley.size().y / 2.0,
                ),
                galley,
                Color32::WHITE,
            );
        } else {
            let galley = ui.painter().layout_no_wrap(
                text.clone(),
                FontId::proportional(15.0),
                Color32::WHITE,
            );
            ui.painter().galley(
                time_rect.center() - galley.size() / 2.0,
                galley,
                Color32::WHITE,
            );
        }
    }

    // Right group, laid out from the right edge: full screen, Settings, the
    // mini-player (folded into Settings when narrow), Audio & subtitles, cast,
    // then the episodes or channels.
    let slots = if fit.fold {
        4.0 + cast_slots.max(-1.0)
    } else {
        6.0 + cast_slots
    } + list_slots;
    let group = Rect::from_min_size(
        pos2(slots.mul_add(-SLOT, rect.right() - 16.0) - 8.0, row_top),
        vec2(slots.mul_add(SLOT, 8.0), row),
    );
    capsule(ui, group);
    let mut index = 0.0_f32;
    let mut next_slot = || {
        let slot = Rect::from_center_size(
            pos2(index.mul_add(-SLOT, group.right() - 26.0), y),
            vec2(40.0, 40.0),
        );
        index += 1.0;
        slot
    };

    let fullscreen_icon = if fullscreen {
        Icon::Minimize
    } else {
        Icon::Maximize
    };
    if icon_button(ui, next_slot(), fullscreen_icon, "Full screen (F)").clicked() {
        actions.push(PlayerAction::ToggleFullscreen);
    }

    let menu_height = (rect.height() - 160.0).max(160.0);
    // Settings: speed, picture, audio sync, sleep timer, intro, and the window
    // actions (with the mini-player too when the bar is narrow).
    let settings = icon_button(ui, next_slot(), Icon::Settings, "Settings");
    let settings_page = settings.id.with("page");
    let shown = popup(&settings, player_menu::PANEL_WIDTH)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            menu_scroll(ui, menu_height).show(ui, |ui| {
                player_menu::settings_menu(ui, settings_page, video, status, fit.fold, actions);
            });
        });
    menu_settled(ui.ctx(), shown.as_ref());
    if shown.is_none() {
        player_menu::reset(ui, settings_page);
    }

    if !fit.fold {
        let pip = icon_button(
            ui,
            next_slot(),
            Icon::PictureInPicture2,
            "Mini-player (P)\nShift-click to float on top (Shift P)",
        );
        if pip.clicked() {
            if ui.input(|i| i.modifiers.shift) {
                actions.push(PlayerAction::TogglePopOut);
            } else {
                actions.push(PlayerAction::TogglePip);
            }
        }
    }

    // Audio & subtitles: tracks, then timing and style pages.
    let subs = icon_button(ui, next_slot(), Icon::Captions, "Audio & subtitles");
    let subs_page = subs.id.with("page");
    let shown = popup(&subs, player_menu::PANEL_WIDTH)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            menu_scroll(ui, menu_height).show(ui, |ui| {
                player_menu::subtitles_menu(ui, subs_page, video, actions);
            });
        });
    menu_settled(ui.ctx(), shown.as_ref());
    if shown.is_none() {
        player_menu::reset(ui, subs_page);
    }

    if can_cast {
        let cast_label = if fit.fold {
            "Cast to TV or phone"
        } else {
            "Cast to TV"
        };
        let cast_btn = icon_button(ui, next_slot(), Icon::Cast, cast_label);
        let cast_open_id = cast_btn.id.with("cast-open");
        let cast_shown = popup(&cast_btn, player_menu::PANEL_WIDTH)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                let was_open = ui.data(|d| d.get_temp::<bool>(cast_open_id).unwrap_or(false));
                if !was_open {
                    ui.data_mut(|d| d.insert_temp(cast_open_id, true));
                    actions.push(PlayerAction::DiscoverCastDevices);
                }
                // The phone has its own button unless the bar folded it away.
                cast_menu(
                    ui,
                    video.cast,
                    video.phone_link,
                    status.position,
                    fit.fold,
                    actions,
                );
            });
        menu_settled(ui.ctx(), cast_shown.as_ref());
        if cast_shown.is_none() {
            ui.data_mut(|d| d.remove::<bool>(cast_open_id));
        }

        if !fit.fold {
            let phone_btn = icon_button(ui, next_slot(), Icon::Smartphone, "Continue on phone");
            let phone_open_id = phone_btn.id.with("phone-open");
            let phone_shown = popup(&phone_btn, player_menu::PANEL_WIDTH)
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show(|ui| {
                    // When the popup opened (or Try again was pressed).
                    let now = ui.input(|i| i.time);
                    let opened = ui.data(|d| d.get_temp::<f64>(phone_open_id));
                    let opened = opened.unwrap_or_else(|| {
                        ui.data_mut(|d| d.insert_temp(phone_open_id, now));
                        actions.push(PlayerAction::DiscoverCastDevices);
                        actions.push(PlayerAction::OpenPhone);
                        now
                    });
                    if let Some(url) = video.phone_link {
                        let handoff = phone_handoff_url(url, status.position);
                        menu_card(ui, |ui| phone_card(ui, &handoff));
                    } else if now - opened < PHONE_START_WAIT {
                        menu_card(ui, |ui| {
                            cast_status_row(
                                ui,
                                true,
                                "Preparing phone handoff…",
                                "Starting local stream on this Wi-Fi",
                            );
                        });
                        ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
                    } else {
                        // Never spin for ever: say so, and offer another go.
                        menu_card(ui, |ui| {
                            cast_status_row(
                                ui,
                                false,
                                "Couldn't start phone sharing",
                                "Another app may be using the network port, or the firewall blocked it. Try again, or restart Sajilo.",
                            );
                            if theme::primary_button(ui, "Try again").clicked() {
                                ui.data_mut(|d| d.insert_temp(phone_open_id, now));
                                actions.push(PlayerAction::OpenPhone);
                            }
                        });
                    }
                });
            menu_settled(ui.ctx(), phone_shown.as_ref());
            if phone_shown.is_none() {
                ui.data_mut(|d| d.remove::<f64>(phone_open_id));
            }
        }
    }

    if has_episodes {
        let list_rect = next_slot();
        let list = icon_button(ui, list_rect, Icon::ListVideo, "Episodes");
        next_download_ring(ui, list_rect, up_next(video.episodes));
        if video.episode_panel {
            if list.clicked() {
                actions.push(PlayerAction::ToggleEpisodePanel);
            }
        } else {
            let scrolled = list.id.with("scrolled");
            let season_id = scrolled.with("season");
            let shown = popup(&list, EPISODE_MENU_WIDTH).show(|ui| {
                let mut season = ui
                    .data(|d| d.get_temp::<Option<u32>>(season_id))
                    .unwrap_or_else(|| default_season(video.episodes));
                let first = !ui.data(|d| d.get_temp::<bool>(scrolled).unwrap_or(false));
                ui.data_mut(|d| d.insert_temp(scrolled, true));
                let changed = episode_heading(ui, video.episodes, &mut season);
                ui.data_mut(|d| d.insert_temp(season_id, season));
                // The list gets its own area under the heading, so rows never scroll
                // beneath it.
                let list_height = (menu_height - EPISODE_HEADING).max(120.0);
                let width = ui.available_width();
                ui.allocate_ui(vec2(width, list_height), |ui| {
                    let mut scroll = egui::ScrollArea::vertical()
                        .id_salt(("episodes", season))
                        .max_height(list_height);
                    // Open on the episode playing, or the first one not watched, in the
                    // middle of the list.
                    if (first || changed)
                        && let Some(index) = episode_scroll_index(video.episodes, season)
                    {
                        #[expect(clippy::cast_precision_loss, reason = "a season is short")]
                        let top = index as f32 * (EPISODE_ROW + 2.0);
                        let offset = top - (list_height - EPISODE_ROW) / 2.0;
                        scroll = scroll.vertical_scroll_offset(offset.max(0.0));
                    }
                    menu_card(ui, |ui| {
                        scroll.show(ui, |ui| episode_list(ui, video.episodes, season, actions));
                    });
                });
            });
            menu_settled(ui.ctx(), shown.as_ref());
            if shown.is_none() {
                ui.data_mut(|d| {
                    d.remove::<bool>(scrolled);
                    d.remove::<Option<u32>>(season_id);
                });
            }
        }
    } else if let Some((current_ch, channels)) = video.live
        && !channels.is_empty()
    {
        let ch_btn = icon_button(ui, next_slot(), Icon::Tv, "Switch channel");
        popup(&ch_btn, player_menu::PANEL_WIDTH).show(|ui| {
            player_menu::header(ui, "Channels", false);
            menu_scroll(ui, menu_height).show(ui, |ui| {
                menu_card(ui, |ui| {
                    for ch in channels.iter().filter(|c| !c.offline).take(100) {
                        let detail = if ch.country_code.is_empty() {
                            ch.categories.first().cloned().unwrap_or_default()
                        } else {
                            ch.country_code.clone()
                        };
                        if menu_row(ui, ch.id == current_ch.id, None, &ch.name, &detail).clicked() {
                            actions.push(PlayerAction::PlayChannel(ch.id.clone()));
                            ui.close();
                        }
                    }
                });
            });
        });
    }
}

/// Width of the capsule holding jump back, play and jump forward.
const PLAY_GROUP: f32 = 136.0;

/// A circular-arrow button with the jump length inside it, for jumping back or
/// forward.
/// A small outlined format badge (HDR, HLG, DV), right-aligned to `right_center`.
fn hdr_badge(ui: &Ui, right_center: egui::Pos2, text: &str) {
    let galley =
        ui.painter()
            .layout_no_wrap(text.to_owned(), FontId::proportional(12.0), Color32::WHITE);
    let size = galley.size() + vec2(14.0, 6.0);
    let rect = Rect::from_min_size(
        pos2(right_center.x - size.x, right_center.y - size.y / 2.0),
        size,
    );
    ui.painter()
        .rect_filled(rect, 4.0, Color32::from_black_alpha(140));
    ui.painter().rect_stroke(
        rect,
        4.0,
        egui::Stroke::new(1.0, Color32::from_white_alpha(170)),
        egui::StrokeKind::Inside,
    );
    ui.painter()
        .galley(rect.center() - galley.size() / 2.0, galley, Color32::WHITE);
}

fn jump_button(ui: &Ui, rect: Rect, icon: Icon, tip: &str, secs: f64) -> egui::Response {
    let response = ui
        .interact(rect, ui.scope_id().with(tip), Sense::click())
        .on_hover_text(tip)
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let response = access::button(response, tip);
    let hover = ui
        .ctx()
        .animate_bool_with_time(response.id, response.hovered(), theme::HOVER_SECS);
    if hover > 0.0 {
        ui.painter().circle_filled(
            rect.center(),
            rect.width() / 2.0 - 2.0,
            Color32::from_white_alpha(alpha(28.0 * hover)),
        );
    }
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        icons::icon(icon),
        FontId::proportional(26.0),
        Color32::WHITE,
    );
    ui.painter().text(
        rect.center() + vec2(0.0, 0.5),
        Align2::CENTER_CENTER,
        format!("{secs}"),
        FontId::proportional(8.5),
        Color32::WHITE,
    );
    response
}

/// Width of one button in the right-hand group.
const SLOT: f32 = 44.0;
/// Width of the volume capsule with its slider.
const VOLUME_WIDTH: f32 = 152.0;
/// The widest the Live TV badge gets.
const LIVE_BADGE_MAX: f32 = 340.0;

/// What the bottom bar shows, from most to least: whether the less-used buttons
/// fold into More, whether volume keeps its slider, and which time text (an index
/// into the forms from longest to shortest) shows, if any.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct BarFit {
    fold: bool,
    slider: bool,
    time: Option<usize>,
}

/// The fullest bar that fits in `free` pixels (the width after play and next):
/// first fold the buttons, then shorten the time, then drop the volume slider,
/// then shorten the time further, then drop it.
fn fit_bar(free: f32, full_slots: f32, folded_slots: f32, times: &[f32]) -> BarFit {
    let candidates = [
        (false, true, Some(0)),
        (true, true, Some(0)),
        (true, true, Some(1)),
        (true, false, Some(1)),
        (true, false, Some(2)),
        (true, false, None),
    ];
    for (fold, slider, time) in candidates {
        let time_width = match time {
            Some(index) => match times.get(index) {
                Some(width) => width + 8.0,
                None => continue,
            },
            None => 0.0,
        };
        let slots = if fold { folded_slots } else { full_slots };
        let volume = if slider { VOLUME_WIDTH } else { 48.0 };
        let need = volume + 8.0 + time_width + slots.mul_add(SLOT, 8.0) + 8.0;
        if need <= free {
            return BarFit { fold, slider, time };
        }
    }
    BarFit {
        fold: true,
        slider: false,
        time: None,
    }
}

/// The time text from longest to shortest: elapsed / total · ends at, elapsed /
/// total, elapsed. For Live TV: the badge with the channel, then just LIVE.
fn time_texts(video: &VideoFrame<'_>, status: &Status) -> Vec<String> {
    if let Some((channel, _)) = video.live {
        return vec![
            format!("●  LIVE  ·  {}", channel.name),
            "●  LIVE".to_owned(),
        ];
    }
    let position = theme::format_time(status.position);
    let both = format!("{position} / {}", theme::format_time(status.duration));
    let mut texts = Vec::with_capacity(3);
    if let Some(ends) = ends_at(status.duration - status.position, status.speed) {
        texts.push(format!("{both}   ·   Ends at {ends}"));
    }
    texts.push(both);
    texts.push(position);
    texts
}

/// Opens or closes the keyboard shortcuts sheet.
pub(super) fn toggle_shortcuts(ctx: &egui::Context) {
    let help_id = egui::Id::NULL.with("player-shortcuts-open");
    ctx.data_mut(|d| {
        let open = d.get_temp::<bool>(help_id).unwrap_or(false);
        d.insert_temp(help_id, !open);
    });
}

/// Mark where the opening runs, for titles whose files don't say: "starts
/// here", then "ends here". Every episode of the title gets the button.
pub(super) fn intro_marker_rows(
    ui: &mut Ui,
    marker: Option<(f64, f64)>,
    position: f64,
    actions: &mut Vec<PlayerAction>,
) {
    let start_id = egui::Id::NULL.with("intro-marker-start");
    let start = ui.ctx().data(|d| d.get_temp::<f64>(start_id));
    let now = theme::format_time(position);
    menu_card(ui, |ui| {
        match start {
            Some(start) if position > start + 1.0 => {
                let detail = format!("{} – {now}", theme::format_time(start));
                if menu_row(ui, false, Some(Icon::Flag), "Intro ends here", &detail).clicked() {
                    actions.push(PlayerAction::SetIntroMarker(Some((start, position))));
                    ui.ctx().data_mut(|d| d.remove::<f64>(start_id));
                    ui.close();
                }
            }
            _ => {
                if menu_row(ui, false, Some(Icon::Flag), "Intro starts here", &now).clicked() {
                    ui.ctx().data_mut(|d| d.insert_temp(start_id, position));
                }
            }
        }
        if let Some((from, to)) = marker
            && menu_row(
                ui,
                false,
                Some(Icon::X),
                "Forget marked intro",
                &format!("{} – {}", theme::format_time(from), theme::format_time(to)),
            )
            .clicked()
        {
            actions.push(PlayerAction::SetIntroMarker(None));
            ui.close();
        }
    });
}

/// A menu's scrolling body, up to `height` tall.
///
/// The popup lends its content only last frame's size, so after a short page
/// the menu stayed short, and a longer page then spilled down over the control
/// bar. The body claims its full height every frame instead, and when the menu
/// changes size the frame is drawn again, placed for the new size.
fn menu_scroll(ui: &mut Ui, height: f32) -> egui::ScrollArea {
    ui.set_max_height(height);
    egui::ScrollArea::vertical().max_height(height)
}

/// Draws a frame again when a menu `shown` changed size, so it is placed above
/// its button at its new size instead of last frame's.
fn menu_settled<T>(ctx: &egui::Context, shown: Option<&egui::InnerResponse<T>>) {
    let Some(shown) = shown else {
        return;
    };
    let id = shown.response.id.with("menu-size");
    let size = shown.response.rect.size();
    let last = ctx.data(|d| d.get_temp::<Vec2>(id));
    ctx.data_mut(|d| d.insert_temp(id, size));
    if last.is_some_and(|last| (last - size).length() > 0.5) {
        ctx.request_discard("player menu changed size");
    }
}

/// Every player menu opens above its button in the same panel, and stays above
/// it (it never flips down over the control bar).
fn popup(button: &egui::Response, width: f32) -> egui::Popup<'static> {
    egui::Popup::menu(button)
        .align(egui::RectAlign::TOP_END)
        .align_alternatives(&[])
        .gap(10.0)
        .width(width)
        .frame(player_menu::panel_frame())
}

/// The ring on the Episodes button: how much of the next episode is on disk, so
/// it is clear at a glance whether it will start straight away. A small dot
/// once it is all there; nothing when it is not downloading.
fn next_download_ring(ui: &Ui, rect: Rect, next: Option<&DrawerEpisode>) {
    let Some(readiness) = next.map(readiness) else {
        return;
    };
    let center = rect.center();
    match readiness {
        Readiness::Ready => {
            ui.painter().circle(
                center + vec2(11.0, -11.0),
                3.5,
                theme::good(),
                Stroke::new(1.5, Color32::from_rgb(28, 28, 32)),
            );
        }
        Readiness::Downloading(done) => {
            let radius = 17.5;
            ui.painter().circle_stroke(
                center,
                radius,
                Stroke::new(2.0, Color32::from_white_alpha(28)),
            );
            progress_arc(
                ui.painter(),
                center,
                radius,
                done,
                Stroke::new(2.0, theme::info().gamma_multiply(0.9)),
            );
        }
        Readiness::Streams => {}
    }
}

/// Width of the episode list.
const EPISODE_MENU_WIDTH: f32 = 400.0;

/// The link the phone card shows: the one it had when it came on screen, kept
/// while it stays there, so the QR code doesn't redraw as playback moves on.
/// Shown again later, it picks up the position from then.
fn steady_url(ui: &Ui, url: &str) -> String {
    let id = egui::Id::NULL.with("phone-card-url");
    let frame = ui.ctx().cumulative_frame_nr();
    let base = url.split(['?', '&']).next().unwrap_or(url).to_owned();
    let kept = ui.data(|d| d.get_temp::<(u64, String, String)>(id));
    let shown = match kept {
        Some((last, kept_base, kept_url)) if last + 1 >= frame && kept_base == base => kept_url,
        _ => url.to_owned(),
    };
    ui.data_mut(|d| d.insert_temp(id, (frame, base, shown.clone())));
    shown
}

fn phone_handoff_url(base: &str, position_secs: f64) -> String {
    if position_secs.is_finite() && position_secs >= 1.0 {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "clamped positive playback seconds"
        )]
        let secs = position_secs.floor() as u64;
        let sep = if base.contains('?') { '&' } else { '?' };
        format!("{base}{sep}t={secs}")
    } else {
        base.to_owned()
    }
}

fn cast_menu(
    ui: &mut Ui,
    cast: &torrent::controller::CastView,
    phone_link: Option<&str>,
    position_secs: f64,
    with_phone: bool,
    actions: &mut Vec<PlayerAction>,
) {
    ui.spacing_mut().item_spacing.y = 2.0;
    if cast_header(ui, cast.discovering) {
        actions.push(PlayerAction::DiscoverCastDevices);
    }
    menu_card(ui, |ui| {
        for dev in &cast.devices {
            let active = cast
                .active_device
                .as_ref()
                .is_some_and(|a| a.udn == dev.udn);
            let kind = if dev.chromecast {
                "Chromecast"
            } else {
                "DLNA TV"
            };
            if menu_row(ui, active, Some(Icon::Tv), &dev.friendly_name, kind).clicked() {
                actions.push(PlayerAction::CastToDevice(dev.udn.clone()));
                ui.close();
            }
        }
        if cast.devices.is_empty() {
            let (title, detail) = if cast.discovering {
                (
                    "Looking for TVs…",
                    "Chromecast and DLNA TVs on this network",
                )
            } else {
                ("No TVs found", NO_TVS_HINT)
            };
            cast_status_row(ui, cast.discovering, title, detail);
        }
    });
    if let Some(err) = &cast.error {
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.add_space(8.0);
            ui.label(egui::RichText::new(err).size(12.0).color(theme::error()));
        });
    }
    if let Some(url) = phone_link.filter(|_| with_phone) {
        let handoff = phone_handoff_url(url, position_secs);
        ui.add_space(6.0);
        menu_heading(ui, "Phone or tablet");
        menu_card(ui, |ui| phone_card(ui, &handoff));
    }
}

/// What to check when no TV turns up. macOS blocks the search until the app
/// is allowed on the local network, and then it looks just like no TV.
const NO_TVS_HINT: &str = if cfg!(target_os = "macos") {
    "Check the TV is on and on the same Wi-Fi, and that Sajilo is allowed in \
     System Settings › Privacy & Security › Local Network"
} else {
    "Check the TV is on and on the same network"
};

/// The Cast title with a search-again button on the right, which turns into a
/// spinner while it looks. Returns whether the button was clicked.
fn cast_header(ui: &mut Ui, discovering: bool) -> bool {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
    ui.painter().text(
        pos2(rect.left() + 8.0, rect.center().y),
        Align2::LEFT_CENTER,
        "Cast",
        FontId::proportional(16.0),
        Color32::WHITE,
    );
    let button =
        Rect::from_center_size(pos2(rect.right() - 18.0, rect.center().y), vec2(30.0, 30.0));
    let clicked = if discovering {
        // Painted, not placed: placing it moved everything below it down.
        egui::Spinner::new().color(theme::muted()).paint_at(
            ui,
            Rect::from_center_size(button.center(), vec2(18.0, 18.0)),
        );
        false
    } else {
        season_button(ui, button, Icon::RefreshCw, "Search for TVs again", true).clicked()
    };
    ui.add_space(6.0);
    clicked
}

/// A row in the TV card while there is no TV to pick: a spinner while looking,
/// else a faint TV.
/// How long the phone popup waits for sharing to start before saying it
/// couldn't (seconds).
const PHONE_START_WAIT: f64 = 12.0;

fn cast_status_row(ui: &mut Ui, looking: bool, title: &str, detail: &str) {
    let width = ui.available_width();
    let text_left = 26.0 + 16.0 + 12.0;
    // The detail wraps, and the row grows to fit it.
    let detail = ui.painter().layout(
        detail.to_owned(),
        FontId::proportional(12.0),
        theme::muted(),
        (width - text_left - 10.0).max(80.0),
    );
    let height = (detail.size().y + 40.0).max(52.0);
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let icon_box = Rect::from_center_size(
        pos2(rect.left() + 26.0, rect.top() + 26.0),
        vec2(32.0, 32.0),
    );
    ui.painter()
        .rect_filled(icon_box, theme::RADIUS_SM, Color32::from_white_alpha(10));
    if looking {
        egui::Spinner::new().color(theme::muted()).paint_at(
            ui,
            Rect::from_center_size(icon_box.center(), vec2(20.0, 20.0)),
        );
    } else {
        ui.painter().text(
            icon_box.center(),
            Align2::CENTER_CENTER,
            icons::icon(Icon::Tv),
            FontId::proportional(16.0),
            theme::muted(),
        );
    }
    let left = icon_box.right() + 12.0;
    ui.painter().text(
        pos2(left, rect.top() + 17.0),
        Align2::LEFT_CENTER,
        title,
        FontId::proportional(14.0),
        theme::text_soft(),
    );
    ui.painter()
        .galley(pos2(left, rect.top() + 28.0), detail, theme::muted());
}

/// A QR code for `url`, big enough to scan from arm's length, with the
/// standard four-square white border. Placed by the surrounding layout.
pub(super) fn qr_code(ui: &mut Ui, url: &str, max_side: f32) {
    let Ok(code) = qrcode::QrCode::new(url.as_bytes()) else {
        return;
    };
    let side = code.width();
    // Whole pixels per cell, as big as fits (the quiet zone is 4 cells a side,
    // at least 2 for a compact code), never under 4 so phones read it from
    // across a sofa.
    #[expect(clippy::cast_precision_loss, reason = "QR matrix side is small")]
    let cell = (max_side / (side as f32 + 6.0)).floor().max(4.0);
    let quiet = cell * 3.0;
    #[expect(clippy::cast_precision_loss, reason = "QR matrix side is small")]
    let px = (side as f32).mul_add(cell, quiet * 2.0);
    let (qr_rect, _) = ui.allocate_exact_size(vec2(px, px), Sense::hover());
    ui.painter().rect_filled(qr_rect, 6.0, Color32::WHITE);
    let origin = qr_rect.min + vec2(quiet, quiet);
    for y in 0..side {
        for x in 0..side {
            if code[(x, y)] == qrcode::Color::Dark {
                #[expect(clippy::cast_precision_loss, reason = "QR matrix side is small")]
                let r = Rect::from_min_size(
                    origin + vec2((x as f32) * cell, (y as f32) * cell),
                    vec2(cell, cell),
                );
                ui.painter().rect_filled(r, 0.0, Color32::BLACK);
            }
        }
    }
}

/// The phone card: a QR code above how to use it, and a button to copy the link.
fn phone_card(ui: &mut Ui, url: &str) {
    let url = steady_url(ui, url);
    let url = url.as_str();
    let copied_id = egui::Id::NULL.with("cast-link-copied");
    // The code on top and the words under it: side by side, a code big enough
    // to scan left the words no room.
    ui.vertical_centered(|ui| {
        ui.add_space(6.0);
        qr_code(ui, url, (ui.available_width() - 16.0).min(300.0));
        ui.add_space(14.0);
        ui.vertical(|ui| {
            ui.add_space(8.0);
            ui.label(
                egui::RichText::new("Watch on your phone")
                    .size(14.0)
                    .color(Color32::WHITE),
            );
            ui.add_space(2.0);
            ui.label(
                egui::RichText::new("Scan with the camera. Your phone must be on the same Wi-Fi.")
                    .size(12.0)
                    .color(theme::muted()),
            );
            ui.add_space(8.0);
            let now = ui.input(|i| i.time);
            let copied = ui
                .data(|d| d.get_temp::<f64>(copied_id))
                .is_some_and(|at| now - at < 1.5);
            let label = if copied {
                icons::with_label(Icon::Check, "Copied")
            } else {
                icons::with_label(Icon::Copy, "Copy link")
            };
            let button = egui::Button::new(egui::RichText::new(label).size(12.5))
                .fill(Color32::from_white_alpha(14))
                .corner_radius(theme::RADIUS_SM);
            if ui.add(button).on_hover_text(url).clicked() {
                ui.ctx().copy_text(url.to_owned());
                ui.data_mut(|d| d.insert_temp(copied_id, now));
            }
            if copied {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(300));
            }
        });
    });
}

fn cast_remote_controls(
    ui: &mut Ui,
    rect: Rect,
    video: &VideoFrame<'_>,
    device: &torrent::controller::CastDeviceView,
    fullscreen: bool,
    actions: &mut Vec<PlayerAction>,
) {
    use torrent::controller::CastControlAction;
    let cast = video.cast;
    ui.painter()
        .rect_filled(rect, 0.0, Color32::from_rgb(16, 18, 22));
    let top = Rect::from_min_max(rect.min, pos2(rect.right(), rect.top() + 84.0));
    theme::vertical_gradient(
        ui,
        top,
        Color32::from_black_alpha(170),
        Color32::TRANSPARENT,
    );
    if back_button(ui, rect.left_top() + vec2(18.0, 14.0), fullscreen).clicked() {
        actions.push(PlayerAction::Back);
    }

    ui.painter().text(
        rect.center() - vec2(0.0, 26.0),
        Align2::CENTER_CENTER,
        icons::with_label(Icon::Tv, &format!("Casting to {}", device.friendly_name)),
        FontId::proportional(20.0),
        Color32::WHITE,
    );
    let back_btn_rect = Rect::from_center_size(rect.center() + vec2(0.0, 14.0), vec2(210.0, 38.0));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(back_btn_rect));
    child.centered_and_justified(|ui| {
        if theme::primary_button(ui, &icons::with_label(Icon::Monitor, "Move back to Laptop"))
            .clicked()
        {
            actions.push(PlayerAction::StopCast);
        }
    });

    let row: f32 = 48.0;
    let row_top = rect.bottom() - row - 16.0;
    let y = row_top + row / 2.0;
    let track = Rect::from_min_max(
        pos2(rect.left() + 20.0, row_top - 22.0),
        pos2(rect.right() - 20.0, row_top - 18.0),
    );
    let duration = cast.duration_secs.max(1.0);
    #[expect(clippy::cast_possible_truncation, reason = "seek fraction")]
    let frac = (cast.position_secs / duration).clamp(0.0, 1.0) as f32;
    theme::progress_line(ui, track, frac, ACCENT);
    let seek_resp = ui
        .interact(
            track.expand2(vec2(0.0, 10.0)),
            ui.scope_id().with("cast-seek"),
            Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if seek_resp.clicked()
        && let Some(pos) = seek_resp.interact_pointer_pos()
    {
        let ratio = f64::from(((pos.x - track.left()) / track.width().max(1.0)).clamp(0.0, 1.0));
        actions.push(PlayerAction::CastControl(CastControlAction::Seek(
            ratio * duration,
        )));
    }

    let play = Rect::from_min_size(pos2(rect.left() + 16.0, row_top), vec2(row, row));
    capsule(ui, play);
    let (icon, tip, next_action) = if cast.paused {
        (Icon::Play, "Play on TV", CastControlAction::Play)
    } else {
        (Icon::Pause, "Pause on TV", CastControlAction::Pause)
    };
    if icon_button(ui, play, icon, tip).clicked() {
        actions.push(PlayerAction::CastControl(next_action));
    }

    let stop = Rect::from_min_size(pos2(play.right() + 8.0, row_top), vec2(row, row));
    capsule(ui, stop);
    if icon_button(ui, stop, Icon::Square, "Stop casting").clicked() {
        actions.push(PlayerAction::CastControl(CastControlAction::Stop));
    }

    let time_text = format!(
        "{} / {}",
        theme::format_time(cast.position_secs),
        theme::format_time(cast.duration_secs)
    );
    ui.painter().text(
        pos2(stop.right() + 16.0, y),
        Align2::LEFT_CENTER,
        time_text,
        FontId::proportional(13.5),
        Color32::WHITE,
    );
}

/// "Episodes" with how many of them are watched.
fn episode_heading(ui: &mut Ui, episodes: &[DrawerEpisode], season: &mut Option<u32>) -> bool {
    let seasons = episode_seasons(episodes);
    let shown: Vec<&DrawerEpisode> = episodes.iter().filter(|e| e.season == *season).collect();
    let watched = shown.iter().filter(|e| e.watched).count();
    let summary = match season {
        Some(number) if seasons.len() > 1 => {
            format!("Season {number}  ·  {watched} of {} watched", shown.len())
        }
        _ => format!("{watched} of {} watched", shown.len()),
    };
    // The same title row as every other player menu, buttons where Cast has its own.
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
    ui.painter().text(
        pos2(rect.left() + 8.0, rect.center().y),
        Align2::LEFT_CENTER,
        "Episodes",
        FontId::proportional(16.0),
        Color32::WHITE,
    );
    let mut changed = false;
    if seasons.len() > 1 {
        let at = seasons.iter().position(|s| s == season).unwrap_or(0);
        let next =
            Rect::from_center_size(pos2(rect.right() - 18.0, rect.center().y), vec2(30.0, 30.0));
        let previous = next.translate(vec2(-34.0, 0.0));
        for (button, icon, tip, to) in [
            (
                previous,
                Icon::ChevronLeft,
                "Previous season",
                at.checked_sub(1),
            ),
            (
                next,
                Icon::ChevronRight,
                "Next season",
                Some(at + 1).filter(|&i| i < seasons.len()),
            ),
        ] {
            if season_button(ui, button, icon, tip, to.is_some()).clicked()
                && let Some(to) = to
            {
                *season = seasons[to];
                changed = true;
            }
        }
    }
    ui.add_space(6.0);
    menu_heading(ui, &summary);
    changed
}

/// A round chevron button in the episode heading; faint and inert when there is
/// no season that way.
fn season_button(ui: &Ui, rect: Rect, icon: Icon, tip: &str, enabled: bool) -> egui::Response {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let response = ui
        .interact(rect, ui.scope_id().with(tip), sense)
        .on_hover_text(tip);
    let response = access::button(response, tip);
    let fill = if enabled && response.hovered() {
        Color32::from_white_alpha(34)
    } else {
        Color32::from_white_alpha(14)
    };
    ui.painter()
        .circle_filled(rect.center(), rect.width() / 2.0, fill);
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        icons::icon(icon),
        FontId::proportional(16.0),
        Color32::from_white_alpha(if enabled { 235 } else { 60 }),
    );
    if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    }
}

/// The seasons of a series in order; one `None` when episodes have no season.
fn episode_seasons(episodes: &[DrawerEpisode]) -> Vec<Option<u32>> {
    let mut seasons: Vec<Option<u32>> = episodes.iter().map(|e| e.season).collect();
    seasons.sort_unstable();
    seasons.dedup();
    seasons
}

/// The season the list opens on: the one playing, else the first.
fn default_season(episodes: &[DrawerEpisode]) -> Option<u32> {
    episodes
        .iter()
        .find(|e| e.playing)
        .or_else(|| episodes.first())
        .and_then(|e| e.season)
}

/// One season's episodes. The one playing stands out, watched ones fade back,
/// and clicking another plays it. When `scroll` is set the list scrolls to the
/// episode playing, or to the first unwatched one.
fn episode_list(
    ui: &mut Ui,
    episodes: &[DrawerEpisode],
    season: Option<u32>,
    actions: &mut Vec<PlayerAction>,
) {
    let next = up_next(episodes).map(|e| e.file_id);
    ui.spacing_mut().item_spacing.y = 2.0;
    for episode in episodes.iter().filter(|e| e.season == season) {
        let row = episode_row(ui, episode, next == Some(episode.file_id));
        if !episode.playing && row.clicked() {
            if episode.file_id != NOT_HELD {
                actions.push(PlayerAction::PlayEpisode(episode.file_id));
            } else if let (Some(season), Some(number)) = (episode.season, episode.episode) {
                actions.push(PlayerAction::FindEpisode {
                    season,
                    episode: number,
                });
            }
            ui.close();
        }
    }
}

/// Height of the episode menu above its list: the title row and the season line,
/// with the card's margins.
const EPISODE_HEADING: f32 = 84.0;

/// Height of one row in the episode menu.
const EPISODE_ROW: f32 = 54.0;

/// Which row of `season` the episode menu opens on: the one playing, else the
/// first not watched.
fn episode_scroll_index(episodes: &[DrawerEpisode], season: Option<u32>) -> Option<usize> {
    let mut shown = episodes.iter().filter(|e| e.season == season);
    let playing = shown.clone().position(|e| e.playing);
    playing.or_else(|| shown.position(|e| !e.watched))
}

/// One episode: its number, the name, a status line, and a thin bar for how far
/// it was watched (or, while it downloads, how much is on disk).
fn episode_row(ui: &mut Ui, episode: &DrawerEpisode, is_next: bool) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), EPISODE_ROW), Sense::click());
    let response = if episode.playing {
        response
    } else {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    };
    let painter = ui.painter();
    let hover = ui
        .ctx()
        .animate_bool_with_time(response.id, response.hovered(), theme::HOVER_SECS);
    if episode.playing {
        painter.rect_filled(rect, 10, ACCENT.gamma_multiply(0.12));
        let bar = Rect::from_min_size(
            pos2(rect.left() + 2.0, rect.top() + 12.0),
            vec2(3.0, rect.height() - 24.0),
        );
        painter.rect_filled(bar, 2, ACCENT);
    } else if hover > 0.0 {
        painter.rect_filled(rect, 10, Color32::from_white_alpha(alpha(14.0 * hover)));
    }
    let state = readiness(episode);
    let faded = episode.watched && !episode.playing;
    let strength = if faded { 0.5 } else { 1.0 };

    // The number, or what a click does.
    let number_at = pos2(rect.left() + 26.0, rect.center().y);
    let (mark, size, color) = if episode.playing {
        (icons::icon(Icon::AudioLines), 17.0, ACCENT)
    } else if hover > 0.5 {
        (icons::icon(Icon::Play), 15.0, Color32::WHITE)
    } else {
        let number = episode
            .episode
            .map_or_else(|| episode.label.clone(), |n| n.to_string());
        (
            number,
            15.0,
            Color32::from_white_alpha(alpha(150.0 * strength)),
        )
    };
    painter.text(
        number_at,
        Align2::CENTER_CENTER,
        mark,
        FontId::proportional(size),
        color,
    );

    // Name and status.
    let left = rect.left() + 50.0;
    let right = rect.right() - 36.0;
    let name = episode
        .title
        .clone()
        .unwrap_or_else(|| episode.label.clone());
    let name_color = Color32::from_white_alpha(alpha(if episode.playing {
        255.0
    } else {
        235.0 * strength
    }));
    let mut job =
        egui::text::LayoutJob::simple_singleline(name, FontId::proportional(14.5), name_color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(right - left);
    let galley = painter.layout_job(job);
    painter.galley(pos2(left, rect.top() + 9.0), galley, name_color);
    let mut job = egui::text::LayoutJob::simple_singleline(
        episode_subline(episode),
        FontId::proportional(12.0),
        theme::muted().gamma_multiply(strength.max(0.8)),
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(right - left);
    let galley = painter.layout_job(job);
    painter.galley(pos2(left, rect.top() + 29.0), galley, Color32::WHITE);

    // Right-hand mark: watched, on disk, or how much is downloaded.
    let mark = pos2(rect.right() - 18.0, rect.center().y);
    if faded {
        painter.text(
            mark,
            Align2::CENTER_CENTER,
            icons::icon(Icon::Check),
            FontId::proportional(15.0),
            theme::good().gamma_multiply(0.7),
        );
    } else if !episode.playing {
        match state {
            // A blue ring fills as it downloads and turns green once it is all there.
            Readiness::Ready => {
                painter.circle_stroke(mark, 7.0, Stroke::new(2.0, theme::good()));
            }
            Readiness::Downloading(done) => {
                painter.circle_stroke(
                    mark,
                    7.0,
                    Stroke::new(2.0, theme::info().gamma_multiply(0.35)),
                );
                progress_arc(painter, mark, 7.0, done, Stroke::new(2.0, theme::info()));
            }
            Readiness::Streams => {
                painter.circle_stroke(
                    mark,
                    7.0,
                    Stroke::new(2.0, theme::info().gamma_multiply(0.35)),
                );
            }
        }
    }

    // How far it was watched, along the bottom of the text.
    if episode.progress > 0.0 {
        let track = Rect::from_min_max(
            pos2(left, rect.bottom() - 6.0),
            pos2(right, rect.bottom() - 4.0),
        );
        painter.rect_filled(track, 1, Color32::from_white_alpha(18));
        let mut done = track;
        done.set_width(track.width() * episode.progress.clamp(0.0, 1.0));
        painter.rect_filled(done, 1, ACCENT);
    }
    if episode.playing {
        response
    } else {
        response.on_hover_text(episode_status(episode, is_next))
    }
}

/// The line under an episode's name: its code and length, or the time left.
fn episode_subline(episode: &DrawerEpisode) -> String {
    let code = episode.title.is_some().then_some(episode.label.as_str());
    let length = if episode.progress > 0.0 && !episode.watched && episode.duration > 0.0 {
        let left = episode.duration * (1.0 - f64::from(episode.progress));
        Some(format!("{} left", format_minutes(left)))
    } else {
        (episode.duration > 0.0).then(|| format_minutes(episode.duration))
    };
    code.into_iter()
        .chain(length.as_deref())
        .collect::<Vec<_>>()
        .join("  ·  ")
}

/// A clockwise arc from the top, `done` (0 to 1) of the way round.
pub(super) fn progress_arc(
    painter: &egui::Painter,
    center: egui::Pos2,
    radius: f32,
    done: f32,
    stroke: Stroke,
) {
    let steps = 40;
    let points: Vec<egui::Pos2> = (0..=steps)
        .map(|i| {
            #[expect(
                clippy::cast_precision_loss,
                reason = "a few dozen points along an arc"
            )]
            let t = i as f32 / steps as f32;
            let angle = done
                .clamp(0.0, 1.0)
                .mul_add(t * std::f32::consts::TAU, -std::f32::consts::FRAC_PI_2);
            center + radius * vec2(angle.cos(), angle.sin())
        })
        .collect();
    painter.add(egui::Shape::line(points, stroke));
}

/// What an episode's marks mean, in words, for its tooltip. The next episode
/// says whether it is ready to start at once.
fn episode_status(episode: &DrawerEpisode, is_next: bool) -> String {
    let length = (episode.duration > 0.0).then(|| format_minutes(episode.duration));
    let with_length = |text: &str| {
        length
            .as_ref()
            .map_or_else(|| text.to_owned(), |l| format!("{text}  ·  {l}"))
    };
    if episode.playing {
        return "Now playing".to_owned();
    }
    if is_next {
        return match readiness(episode) {
            Readiness::Ready => "Up next  ·  Downloaded, starts at once".to_owned(),
            Readiness::Downloading(done) => {
                format!("Up next  ·  {:.0}% downloaded", done * 100.0)
            }
            Readiness::Streams => "Up next  ·  Streams when played".to_owned(),
        };
    }
    if episode.watched {
        with_length("Watched")
    } else {
        match readiness(episode) {
            Readiness::Ready => "Downloaded".to_owned(),
            Readiness::Downloading(done) => format!("Downloading  {:.0}%", done * 100.0),
            Readiness::Streams => "Streams when played".to_owned(),
        }
    }
}

/// Whether an episode is on disk, partly downloaded, or will stream.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Readiness {
    Ready,
    /// This share of it is on disk, 0 to 1.
    Downloading(f32),
    Streams,
}

fn readiness(episode: &DrawerEpisode) -> Readiness {
    if episode.ready {
        Readiness::Ready
    } else if !episode.deleted && episode.downloaded > 0.0 {
        Readiness::Downloading(episode.downloaded.min(1.0))
    } else {
        Readiness::Streams
    }
}

/// The episode after the one playing, in list order.
fn up_next(episodes: &[DrawerEpisode]) -> Option<&DrawerEpisode> {
    let playing = episodes.iter().position(|e| e.playing)?;
    episodes.get(playing + 1)
}

/// `42 min`, or `1 h 5 min`.
pub(super) fn format_minutes(secs: f64) -> String {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "an episode's length in minutes is small and not negative"
    )]
    let minutes = (secs / 60.0).round().max(1.0) as u32;
    if minutes < 60 {
        format!("{minutes} min")
    } else {
        format!("{} h {} min", minutes / 60, minutes % 60)
    }
}

/// The dark translucent pill behind a group of controls.
fn capsule(ui: &Ui, rect: Rect) {
    ui.painter().rect_filled(
        rect,
        rect.height() / 2.0,
        Color32::from_rgba_unmultiplied(28, 28, 32, 170),
    );
}

/// A rounded card that groups a menu's rows, as Settings groups its own.
pub(super) fn menu_card(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .fill(theme::sidebar_bg())
        .stroke(Stroke::new(1.0, theme::border()))
        .corner_radius(theme::RADIUS_MD)
        .inner_margin(egui::Margin::same(4))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 2.0;
            add(ui);
        });
}

/// A small uppercase section title.
pub(super) fn menu_heading(ui: &mut Ui, text: &str) {
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.add_space(10.0);
        ui.label(
            egui::RichText::new(text.to_uppercase())
                .size(11.0)
                .strong()
                .extra_letter_spacing(0.8)
                .color(theme::muted()),
        );
    });
    ui.add_space(4.0);
}

/// A faint line between groups of rows.
pub(super) fn menu_divider(ui: &mut Ui) {
    ui.add_space(4.0);
    let rect = ui.available_rect_before_wrap();
    ui.painter().hline(
        rect.x_range().shrink(8.0),
        rect.top(),
        Stroke::new(1.0, Color32::from_white_alpha(14)),
    );
    ui.add_space(5.0);
}

/// One row in a menu. A choice (no icon) gets a radio mark on the left, filled
/// with the accent when chosen; an action gets its icon in a small tile.
pub(super) fn menu_row(
    ui: &mut Ui,
    selected: bool,
    icon: Option<Icon>,
    title: &str,
    detail: &str,
) -> egui::Response {
    let height = if detail.is_empty() { 36.0 } else { 46.0 };
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let hover = ui
        .ctx()
        .animate_bool_with_time(response.id, response.hovered(), theme::HOVER_SECS);
    let chosen =
        ui.ctx()
            .animate_bool_with_time(response.id.with("chosen"), selected, theme::HOVER_SECS);
    if selected {
        ui.painter()
            .rect_filled(rect, theme::RADIUS_SM, ACCENT.gamma_multiply(0.12));
    }
    if hover > 0.0 {
        ui.painter().rect_filled(
            rect,
            theme::RADIUS_SM,
            Color32::from_white_alpha(alpha(14.0 * hover)),
        );
    }
    let mark = pos2(rect.left() + 20.0, rect.center().y);
    if let Some(icon) = icon {
        let icon_tile = Rect::from_center_size(mark, vec2(28.0, 28.0));
        ui.painter()
            .rect_filled(icon_tile, theme::RADIUS_SM, Color32::from_white_alpha(12));
        ui.painter().text(
            mark,
            Align2::CENTER_CENTER,
            icons::icon(icon),
            FontId::proportional(14.0),
            Color32::from_white_alpha(220),
        );
    } else {
        ui.painter().circle_stroke(
            mark,
            7.5,
            Stroke::new(
                1.5,
                Color32::from_white_alpha(70).lerp_to_gamma(ACCENT, chosen),
            ),
        );
        if chosen > 0.0 {
            ui.painter().circle_filled(mark, 4.0 * chosen, ACCENT);
        }
    }
    let left = rect.left() + 42.0;
    let max_width = rect.right() - left - 10.0;
    let title_color = if selected {
        Color32::WHITE
    } else {
        Color32::from_white_alpha(225)
    };
    let mut job = egui::text::LayoutJob::simple_singleline(
        title.to_owned(),
        FontId::proportional(14.0),
        title_color,
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(max_width);
    let title_galley = ui.painter().layout_job(job);
    if detail.is_empty() {
        ui.painter().galley(
            pos2(left, rect.center().y - title_galley.size().y / 2.0),
            title_galley,
            title_color,
        );
    } else {
        ui.painter()
            .galley(pos2(left, rect.top() + 6.0), title_galley, title_color);
        let mut job = egui::text::LayoutJob::simple_singleline(
            detail.to_owned(),
            FontId::proportional(11.5),
            theme::muted(),
        );
        job.wrap = egui::text::TextWrapping::truncate_at_width(max_width);
        let detail_galley = ui.painter().layout_job(job);
        ui.painter().galley(
            pos2(left, rect.bottom() - 8.0 - detail_galley.size().y),
            detail_galley,
            theme::muted(),
        );
    }
    response
}

/// A setting with a switch on the right; the whole row flips it. Returns whether
/// it was flipped.
pub(super) fn switch_row(ui: &mut Ui, on: bool, title: &str, detail: &str) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let hover = ui
        .ctx()
        .animate_bool_with_time(response.id, response.hovered(), theme::HOVER_SECS);
    if hover > 0.0 {
        ui.painter().rect_filled(
            rect,
            theme::RADIUS_SM,
            Color32::from_white_alpha(alpha(14.0 * hover)),
        );
    }
    let knob = Rect::from_center_size(pos2(rect.right() - 29.0, rect.center().y), vec2(38.0, 22.0));
    theme::paint_switch(ui, knob, response.id, on);
    let left = rect.left() + 12.0;
    let max_width = knob.left() - left - 10.0;
    for (text, size, color, top) in [
        (title, 14.0, Color32::from_white_alpha(230), true),
        (detail, 11.5, theme::muted(), false),
    ] {
        let mut job = egui::text::LayoutJob::simple_singleline(
            text.to_owned(),
            FontId::proportional(size),
            color,
        );
        job.wrap = egui::text::TextWrapping::truncate_at_width(max_width);
        let galley = ui.painter().layout_job(job);
        let y = if top {
            rect.top() + 6.0
        } else {
            rect.bottom() - 8.0 - galley.size().y
        };
        ui.painter().galley(pos2(left, y), galley, color);
    }
    response.clicked()
}

/// A small round button with an icon, for the timing stepper.
fn mini_button(ui: &mut Ui, icon: Icon, tip: &str) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(30.0, 30.0), Sense::click());
    let response = access::button(response, tip)
        .on_hover_text(tip)
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let hover = ui
        .ctx()
        .animate_bool_with_time(response.id, response.hovered(), theme::HOVER_SECS);
    ui.painter().circle_filled(
        rect.center(),
        15.0,
        Color32::from_white_alpha(alpha(22.0f32.mul_add(hover, 14.0))),
    );
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        icons::icon(icon),
        FontId::proportional(14.0),
        Color32::WHITE,
    );
    response
}

/// A label on the left with its control filling the rest of the row.
fn adjust_row(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.set_min_height(38.0);
        ui.add_space(12.0);
        let (rect, _) = ui.allocate_exact_size(vec2(70.0, 30.0), Sense::hover());
        ui.painter().text(
            rect.left_center(),
            Align2::LEFT_CENTER,
            label,
            FontId::proportional(13.5),
            Color32::from_white_alpha(225),
        );
        add(ui);
    });
}

/// A timing stepper for an mpv delay property (`sub-delay`, `audio-delay`):
/// earlier, the offset in words, later, and back in sync.
pub(super) fn adjust_delay(ui: &mut Ui, mpv: &Mpv, property: &str, delay: f64, what: &str) {
    ui.horizontal(|ui| {
        ui.set_min_height(44.0);
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.add_space(8.0);
        if mini_button(ui, Icon::Minus, &format!("{what} earlier by 0.1 s")).clicked() {
            let _ignored = mpv.set_property(property, delay - 0.1);
        }
        let (value, _) = ui.allocate_exact_size(vec2(110.0, 30.0), Sense::hover());
        let color = if delay.abs() < 0.05 {
            theme::text_soft()
        } else {
            Color32::WHITE
        };
        ui.painter().text(
            value.center(),
            Align2::CENTER_CENTER,
            player_menu::delay_label(delay),
            FontId::proportional(13.5),
            color,
        );
        if mini_button(ui, Icon::Plus, &format!("{what} later by 0.1 s")).clicked() {
            let _ignored = mpv.set_property(property, delay + 0.1);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add_space(8.0);
            if delay.abs() >= 0.05 && mini_button(ui, Icon::RotateCcw, "Back in sync").clicked() {
                let _ignored = mpv.set_property(property, 0.0);
            }
        });
    });
}

/// The title's subtitle look: position, size, backdrop, outline, colours and
/// ASS styling, saved for every title or this one only.
pub(super) fn subtitle_look(
    ui: &mut Ui,
    style: torrent::player::SubtitleStyle,
    own: bool,
    actions: &mut Vec<PlayerAction>,
) {
    let mut changed = style;
    menu_card(ui, |ui| {
        let width = |ui: &Ui| (ui.available_width() - 56.0).max(80.0);
        let slider = |ui: &mut Ui, label: &str, value: &mut u32, range, text: String| {
            adjust_row(ui, label, |ui| {
                ui.spacing_mut().slider_width = width(ui);
                ui.add(egui::Slider::new(value, range).show_value(false));
                ui.label(egui::RichText::new(text).size(12.5).color(theme::muted()));
            });
        };
        let height = 100 - style.position.clamp(50, 100);
        slider(
            ui,
            "Position",
            &mut changed.position,
            50..=100,
            if height == 0 {
                "Low".to_owned()
            } else {
                format!("{height}%")
            },
        );
        slider(
            ui,
            "Size",
            &mut changed.size,
            50..=200,
            format!("{}%", style.size),
        );
        slider(
            ui,
            "Backdrop",
            &mut changed.background,
            0..=100,
            if style.background == 0 {
                "Off".to_owned()
            } else {
                format!("{}%", style.background)
            },
        );
        slider(
            ui,
            "Outline",
            &mut changed.outline,
            0..=60,
            if style.outline == 0 {
                "Off".to_owned()
            } else {
                format!("{:.1}", f64::from(style.outline) / 10.0)
            },
        );
        adjust_row(ui, "Colour", |ui| {
            if let Some(c) =
                theme::color_swatches(ui, style.color, &torrent::player::SUBTITLE_COLORS)
            {
                changed.color = c;
            }
        });
        adjust_row(ui, "Edge", |ui| {
            if let Some(c) =
                theme::color_swatches(ui, style.outline_color, &torrent::player::OUTLINE_COLORS)
            {
                changed.outline_color = c;
            }
        });
        menu_divider(ui);
        if switch_row(
            ui,
            style.native_ass,
            "Keep styled subtitles' look",
            "Anime .ass fonts, colours and signs",
        ) {
            changed.native_ass = !style.native_ass;
        }
        if switch_row(
            ui,
            own,
            "Only for this title",
            if own {
                "Other titles keep the default look"
            } else {
                "Changes apply to every title"
            },
        ) {
            actions.push(PlayerAction::SetSubtitleStyle {
                style: (!own).then_some(style),
                own: true,
            });
        }
    });
    if changed != style {
        actions.push(PlayerAction::SetSubtitleStyle {
            style: Some(changed),
            own,
        });
    }
}

/// One audio or subtitle track as mpv lists it.
struct Track {
    id: i64,
    title: String,
    lang: String,
    codec: String,
    external: bool,
    selected: bool,
}

/// The tracks of one `kind`, marked selected when `property` (`aid`, `sid` or
/// `secondary-sid`) shows them.
fn tracks(state: &torrent::player::PlayerState, kind: &str, property: &str) -> Vec<Track> {
    let want = match kind {
        "audio" => torrent::player::TrackKind::Audio,
        "sub" => torrent::player::TrackKind::Subtitle,
        _ => return Vec::new(),
    };
    let showing = match property {
        "aid" => state.aid,
        "sid" => state.sid,
        "secondary-sid" => state.secondary_sid,
        _ => None,
    };
    state
        .tracks
        .iter()
        .filter(|t| t.kind == want)
        .map(|t| Track {
            id: t.id,
            title: t.title.clone(),
            lang: t.lang.clone(),
            codec: t.codec.clone(),
            external: t.external,
            selected: showing == Some(t.id),
        })
        .collect()
}

/// The name of the track `property` shows, if any.
pub(super) fn showing_track(
    state: &torrent::player::PlayerState,
    kind: &str,
    property: &str,
) -> Option<String> {
    tracks(state, kind, property)
        .iter()
        .find(|t| t.selected)
        .map(|t| track_text(t).0)
}

/// The tracks of one kind (`sub` or `audio`) that `property` (`aid`, `sid` or
/// `secondary-sid`) picks from, with Off for subtitles.
pub(super) fn track_menu(
    ui: &mut Ui,
    mpv: &Mpv,
    state: &torrent::player::PlayerState,
    kind: &str,
    property: &str,
) {
    menu_card(ui, |ui| {
        let list = tracks(state, kind, property);
        if kind == "sub"
            && menu_row(ui, !list.iter().any(|t| t.selected), None, "Off", "").clicked()
        {
            let _ignored = mpv.set_property(property, "no");
        }
        if list.is_empty() {
            ui.horizontal(|ui| {
                ui.add_space(40.0);
                ui.label(
                    egui::RichText::new(if kind == "sub" {
                        "None in this video yet"
                    } else {
                        "No audio tracks"
                    })
                    .size(12.5)
                    .color(theme::muted()),
                );
            });
        }
        let texts: Vec<(String, String)> = list.iter().map(track_text).collect();
        for (track, (title, detail)) in list.iter().zip(&texts) {
            // Two tracks that would read the same get their number, so they can be told apart.
            let twin = texts
                .iter()
                .filter(|t| t.0 == *title && t.1 == *detail)
                .count()
                > 1;
            let detail = if twin {
                format!("{detail} · #{}", track.id)
            } else {
                detail.clone()
            };
            if menu_row(ui, track.selected, None, title, &detail).clicked() {
                let _ignored = mpv.set_property(property, track.id);
            }
        }
    });
}

/// A track's name (its language, else its title) and a detail line: the rest of the
/// title (such as "SDH"), the kind of track, and whether it came from a file.
fn track_text(track: &Track) -> (String, String) {
    let language = language_name(&track.lang);
    // Loaded files are often titled after their extension; that says nothing.
    let title = Some(track.title.trim()).filter(|t| {
        !t.is_empty() && !["sub", "srt", "idx"].contains(&t.to_ascii_lowercase().as_str())
    });
    let mut detail = Vec::new();
    let name = match (language, title) {
        (Some(language), Some(title)) if !title.eq_ignore_ascii_case(language) => {
            detail.push(title.to_owned());
            language.to_owned()
        }
        (Some(language), _) => language.to_owned(),
        (None, Some(title)) => title.to_owned(),
        (None, None) if !track.lang.is_empty() => track.lang.clone(),
        (None, None) if track.external => "Loaded subtitles".to_owned(),
        (None, None) => format!("Track {}", track.id),
    };
    if let Some(kind) = codec_name(&track.codec) {
        detail.push(kind);
    }
    if track.external {
        detail.push("From file".to_owned());
    }
    (name, detail.join(" · "))
}

/// A readable name for a track's codec.
fn codec_name(codec: &str) -> Option<String> {
    let name = match codec.to_ascii_lowercase().as_str() {
        "" => return None,
        "subrip" | "srt" | "webvtt" | "mov_text" | "text" => "Text",
        "ass" | "ssa" => "Styled text",
        "dvd_subtitle" | "dvdsub" | "vobsub" => "Image · DVD",
        "hdmv_pgs_subtitle" | "pgs" | "pgssub" => "Image · Blu-ray",
        "ac3" => "Dolby Digital",
        "eac3" => "Dolby Digital Plus",
        "truehd" => "Dolby TrueHD",
        "dts" => "DTS",
        other => return Some(other.to_uppercase()),
    };
    Some(name.to_owned())
}

/// English names for common ISO 639 codes (two- or three-letter).
fn language_name(code: &str) -> Option<&'static str> {
    let name = match code.to_ascii_lowercase().as_str() {
        "en" | "eng" => "English",
        "es" | "spa" => "Spanish",
        "fr" | "fre" | "fra" => "French",
        "de" | "ger" | "deu" => "German",
        "it" | "ita" => "Italian",
        "pt" | "por" => "Portuguese",
        "pb" => "Portuguese (Brazil)",
        "ru" | "rus" => "Russian",
        "ja" | "jpn" => "Japanese",
        "ko" | "kor" => "Korean",
        "zh" | "chi" | "zho" => "Chinese",
        "ar" | "ara" => "Arabic",
        "hi" | "hin" => "Hindi",
        "ne" | "nep" => "Nepali",
        "nl" | "dut" | "nld" => "Dutch",
        "sv" | "swe" => "Swedish",
        "no" | "nor" => "Norwegian",
        "da" | "dan" => "Danish",
        "fi" | "fin" => "Finnish",
        "pl" | "pol" => "Polish",
        "tr" | "tur" => "Turkish",
        "el" | "gre" | "ell" => "Greek",
        "he" | "heb" => "Hebrew",
        "cs" | "cze" | "ces" => "Czech",
        "hu" | "hun" => "Hungarian",
        "ro" | "rum" | "ron" => "Romanian",
        "uk" | "ukr" => "Ukrainian",
        "id" | "ind" => "Indonesian",
        "th" | "tha" => "Thai",
        "vi" | "vie" => "Vietnamese",
        "bn" | "ben" => "Bengali",
        "ta" | "tam" => "Tamil",
        _ => return None,
    };
    Some(name)
}

fn compact_controls(
    ui: &Ui,
    rect: Rect,
    mpv: &Mpv,
    status: &Status,
    actions: &mut Vec<PlayerAction>,
) {
    ui.painter()
        .rect_filled(rect, 12, Color32::from_black_alpha(90));
    let center = Rect::from_center_size(rect.center(), vec2(52.0, 52.0));
    let play_icon = if status.paused {
        Icon::Play
    } else {
        Icon::Pause
    };
    if round_button(ui, center, play_icon, "Play / pause").clicked() {
        toggle_pause(mpv, status.paused);
    }
    let close = Rect::from_min_size(rect.right_top() + vec2(-40.0, 8.0), vec2(32.0, 32.0));
    if round_button(ui, close, Icon::X, "Close video").clicked() {
        actions.push(PlayerAction::Close);
    }
    let expand = Rect::from_min_size(rect.left_top() + vec2(8.0, 8.0), vec2(32.0, 32.0));
    if round_button(ui, expand, Icon::Maximize2, "Back to the title page").clicked() {
        actions.push(PlayerAction::Expand);
    }
    let full = Rect::from_min_size(rect.left_top() + vec2(46.0, 8.0), vec2(32.0, 32.0));
    if round_button(ui, full, Icon::Maximize, "Full screen (F)").clicked() {
        actions.push(PlayerAction::ToggleFullscreen);
    }
    let line = Rect::from_min_max(
        pos2(rect.left() + 12.0, rect.bottom() - 10.0),
        pos2(rect.right() - 12.0, rect.bottom() - 7.0),
    );
    theme::progress_line(ui, line, fraction(status.position, status.duration), ACCENT);
}

/// Height of the floating window's bottom controls.
const FLOAT_BAR: f32 = 64.0;

/// The floating window's controls: back to the window and close at the top,
/// jump back, play and jump forward in the middle, the seek bar and times at the
/// bottom. Everything else is a click away in the full window.
fn float_controls(
    ui: &Ui,
    rect: Rect,
    video: &VideoFrame<'_>,
    status: &Status,
    actions: &mut Vec<PlayerAction>,
) {
    let mpv = video.mpv;
    ui.painter()
        .rect_filled(rect, 0, Color32::from_black_alpha(70));
    let top = Rect::from_min_max(rect.min, pos2(rect.right(), rect.top() + 56.0));
    theme::vertical_gradient(
        ui,
        top,
        Color32::from_black_alpha(150),
        Color32::TRANSPARENT,
    );
    let bottom = Rect::from_min_max(
        pos2(rect.left(), rect.bottom() - FLOAT_BAR - 16.0),
        rect.max,
    );
    theme::vertical_gradient(
        ui,
        bottom,
        Color32::TRANSPARENT,
        Color32::from_black_alpha(200),
    );

    let back = Rect::from_min_size(rect.left_top() + vec2(10.0, 10.0), vec2(32.0, 32.0));
    if round_button(ui, back, Icon::Maximize2, "Back to the window (Shift P)").clicked() {
        actions.push(PlayerAction::TogglePopOut);
    }
    let close = Rect::from_min_size(rect.right_top() + vec2(-42.0, 10.0), vec2(32.0, 32.0));
    if round_button(ui, close, Icon::X, "Close video").clicked() {
        actions.push(PlayerAction::Close);
    }

    // Jump back, play and jump forward across the middle.
    let middle = rect.center() - vec2(0.0, 8.0);
    let jump = jump_secs(ui.ctx());
    let now = ui.input(|i| i.time);
    for (offset, icon, tip, secs) in [
        (
            -64.0,
            Icon::RotateCcw,
            format!("Back {jump} seconds (J)"),
            -jump,
        ),
        (
            64.0,
            Icon::RotateCw,
            format!("Forward {jump} seconds (L)"),
            jump,
        ),
    ] {
        let at = Rect::from_center_size(middle + vec2(offset, 0.0), vec2(40.0, 40.0));
        if jump_button(ui, at, icon, &tip, jump).clicked() {
            seek_relative(mpv, secs);
            note_skip(ui.ctx(), secs > 0.0, secs.abs(), now);
        }
    }
    let play_icon = if status.paused {
        Icon::Play
    } else {
        Icon::Pause
    };
    let play = Rect::from_center_size(middle, vec2(52.0, 52.0));
    if round_button(ui, play, play_icon, "Play / pause (Space)").clicked() {
        toggle_pause(mpv, status.paused);
    }

    // Seek bar with the time on either side above it.
    let track = Rect::from_min_max(
        pos2(rect.left() + 14.0, rect.bottom() - 18.0),
        pos2(rect.right() - 14.0, rect.bottom() - 14.0),
    );
    if video.live.is_none() {
        seek_bar(ui, track, video, status);
        let font = FontId::proportional(12.5);
        let y = track.top() - 14.0;
        ui.painter().text(
            pos2(track.left(), y),
            Align2::LEFT_CENTER,
            theme::format_time(status.position),
            font.clone(),
            Color32::WHITE,
        );
        if status.duration > 0.0 {
            ui.painter().text(
                pos2(track.right(), y),
                Align2::RIGHT_CENTER,
                format!(
                    "-{}",
                    theme::format_time((status.duration - status.position).max(0.0))
                ),
                font,
                Color32::from_white_alpha(200),
            );
        }
    }
}

/// Saves the current frame (without subtitles) to `~/Pictures/Sajilo`.
pub(super) fn screenshot(mpv: &Mpv) {
    let dir = torrent::library::home_dir().join("Pictures").join("Sajilo");
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let path = dir.join(format!("Sajilo-{stamp}.png"));
    let _ignored = mpv.command("screenshot-to-file", &[&path.to_string_lossy(), "video"]);
}

pub(super) fn format_speed(speed: f64) -> String {
    let text = format!("{speed:.2}");
    format!("{}×", text.trim_end_matches('0').trim_end_matches('.'))
}

/// Chapter start times and titles, if the file has chapters.
fn chapters(state: &torrent::player::PlayerState) -> Vec<(f64, String)> {
    state
        .chapters
        .iter()
        .map(|c| (c.start, c.title.clone()))
        .collect()
}

/// Seconds before the end the "Next episode" button appears when the file has no
/// credits chapter.
const CREDITS_FALLBACK_SECS: f64 = 45.0;

/// Where the end credits start: the credits chapter the core found, else a fixed
/// time before the end. `None` while the length is unknown.
fn credits_start(marks: torrent::player::Marks, duration: f64) -> Option<f64> {
    if duration <= 0.0 {
        return None;
    }
    let fallback = if duration > 600.0 {
        CREDITS_FALLBACK_SECS
    } else {
        15.0
    };
    Some(marks.credits.unwrap_or(duration - fallback))
}

/// What the Next episode card needs to know about the video.
#[derive(Clone, Copy)]
struct NextPrompt {
    marks: torrent::player::Marks,
    /// Seconds to count down from once the credits start; 0 for none.
    countdown: u32,
}

/// Whole seconds left on a `secs`-second countdown that started with the
/// credits at `start`; `Some(0)` means it has run out. `None` when there is no
/// countdown or the credits haven't started. It follows the position, so
/// pausing holds it.
fn countdown_left(position: f64, start: f64, secs: u32) -> Option<u32> {
    if secs == 0 || position < start {
        return None;
    }
    let left = (f64::from(secs) - (position - start))
        .ceil()
        .clamp(0.0, f64::from(secs));
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to 0..=secs"
    )]
    Some(left as u32)
}

/// A "Next episode" button in the bottom-right corner during the end credits. With
/// a countdown it reads "Next episode in 8", fills as the seconds pass and plays
/// the episode when they run out; a click anywhere else on the video stops it.
/// Without one, the fill tracks how much of the credits has passed. It rides above
/// the control bar while that shows.
fn next_episode_prompt(
    ui: &Ui,
    rect: Rect,
    prompt: NextPrompt,
    status: &Status,
    controls: f32,
    actions: &mut Vec<PlayerAction>,
) {
    let Some(start) = credits_start(prompt.marks, status.duration) else {
        return;
    };
    let showing = status.position >= start && status.position < status.duration - 0.5;
    // Set once the countdown is stopped or has played the episode; cleared when
    // the credits are left (seeking back, or the next video).
    let stopped_id = ui.scope_id().with("next-countdown-stopped");
    let mut stopped = showing && ui.ctx().data(|d| d.get_temp(stopped_id).unwrap_or(false));
    let t = ui
        .ctx()
        .animate_bool_with_time(ui.scope_id().with("next-prompt"), showing, 0.24);
    if t <= 0.0 {
        ui.ctx().data_mut(|d| d.insert_temp(stopped_id, false));
        return;
    }
    let seconds_left =
        countdown_left(status.position, start, prompt.countdown).filter(|_| !stopped);
    let label = seconds_left.map_or_else(
        || "Next episode".to_owned(),
        |n| format!("Next episode in {n}"),
    );
    let size = vec2(if seconds_left.is_some() { 236.0 } else { 196.0 }, 48.0);
    let lift = 96.0f32.mul_add(controls, 28.0);
    let min = pos2(
        rect.right() - size.x - 28.0,
        12.0f32.mul_add(1.0 - t, rect.bottom() - size.y - lift),
    );
    let button = Rect::from_min_size(min, size);
    let response = ui
        .interact(button, ui.scope_id().with("next-episode"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text("Play the next episode now");
    let response = access::button(response, "Play the next episode now");
    let hover = ui
        .ctx()
        .animate_bool_with_time(response.id, response.hovered(), theme::HOVER_SECS);
    let painter = ui.painter();
    painter.rect_filled(
        button,
        12,
        Color32::from_rgb(20, 20, 24).gamma_multiply(0.92 * t),
    );
    let span = if seconds_left.is_some() {
        f64::from(prompt.countdown)
    } else {
        status.duration - start
    };
    #[expect(clippy::cast_possible_truncation, reason = "a 0..=1 fraction")]
    let progress = ((status.position - start) / span.max(1.0)).clamp(0.0, 1.0) as f32;
    let fill = Rect::from_min_max(
        button.min,
        pos2(
            button.width().mul_add(progress, button.left()),
            button.bottom(),
        ),
    );
    painter.rect_filled(
        fill,
        12,
        ACCENT.gamma_multiply(0.25f32.mul_add(hover, 0.45) * t),
    );
    painter.rect_stroke(
        button,
        12,
        Stroke::new(1.0, Color32::WHITE.gamma_multiply(0.25 * t)),
        egui::StrokeKind::Inside,
    );
    painter.text(
        pos2(button.left() + 26.0, button.center().y),
        Align2::CENTER_CENTER,
        icons::icon(Icon::SkipForward),
        FontId::proportional(18.0),
        Color32::WHITE.gamma_multiply(t),
    );
    painter.text(
        pos2(button.left() + 46.0, button.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(16.0),
        Color32::WHITE.gamma_multiply(t),
    );
    let clicked_elsewhere = ui.input(|i| {
        i.pointer.primary_clicked() && i.pointer.interact_pos().is_some_and(|p| rect.contains(p))
    }) && !response.hovered();
    if showing && (response.clicked() || seconds_left == Some(0)) {
        actions.push(PlayerAction::NextEpisode);
        stopped = true;
    } else if seconds_left.is_some() && clicked_elsewhere {
        stopped = true;
    }
    ui.ctx().data_mut(|d| d.insert_temp(stopped_id, stopped));
}

/// A "Skip intro" button in the bottom-right corner during the opening, which jumps
/// to its end. It rides above the control bar while that shows.
/// Where S jumps to: the end of the recap or opening playing now.
fn skip_target(marks: torrent::player::Marks, position: f64) -> Option<f64> {
    [marks.recap, marks.intro]
        .into_iter()
        .flatten()
        .find(|(start, end)| position >= *start && position < end - 1.0)
        .map(|(_, end)| end)
}

/// A "Skip intro" or "Skip recap" button while that part plays.
/// How far into a recap or intro playback may be for it to be skipped by
/// itself: starting in the middle of one (resuming, seeking back) leaves the
/// Skip button instead.
const AUTO_SKIP_WINDOW: f64 = 2.0;

/// Where to jump when skipping automatically: the end of the recap or intro
/// that playback has just entered.
fn auto_skip_target(marks: torrent::player::Marks, position: f64) -> Option<f64> {
    [marks.recap, marks.intro]
        .into_iter()
        .flatten()
        .find(|(start, end)| {
            position >= *start && position < start + AUTO_SKIP_WINDOW && position < end - 1.0
        })
        .map(|(_, end)| end)
}

fn skip_prompt(
    ui: &Ui,
    rect: Rect,
    mpv: &Mpv,
    range: Option<(f64, f64)>,
    label: &str,
    tip: &str,
    status: &Status,
    controls: f32,
) {
    let Some((start, end)) = range else {
        return;
    };
    let showing = status.position >= start && status.position < end - 1.0;
    let t = ui
        .ctx()
        .animate_bool_with_time(ui.scope_id().with((label, "prompt")), showing, 0.24);
    if t <= 0.0 {
        return;
    }
    let size = vec2(156.0, 48.0);
    let lift = 96.0f32.mul_add(controls, 28.0);
    let min = pos2(
        rect.right() - size.x - 28.0,
        12.0f32.mul_add(1.0 - t, rect.bottom() - size.y - lift),
    );
    let button = Rect::from_min_size(min, size);
    let response = ui
        .interact(button, ui.scope_id().with((label, "skip")), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tip);
    let response = access::button(response, label);
    let hover = ui
        .ctx()
        .animate_bool_with_time(response.id, response.hovered(), theme::HOVER_SECS);
    let painter = ui.painter();
    painter.rect_filled(
        button,
        12,
        Color32::from_rgb(20, 20, 24).gamma_multiply((0.08f32.mul_add(hover, 0.92)) * t),
    );
    painter.rect_stroke(
        button,
        12,
        Stroke::new(
            1.0,
            Color32::WHITE.gamma_multiply(0.25f32.mul_add(hover, 0.25) * t),
        ),
        egui::StrokeKind::Inside,
    );
    painter.text(
        pos2(button.left() + 26.0, button.center().y),
        Align2::CENTER_CENTER,
        icons::icon(Icon::SkipForward),
        FontId::proportional(18.0),
        Color32::WHITE.gamma_multiply(t),
    );
    painter.text(
        pos2(button.left() + 46.0, button.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(16.0),
        Color32::WHITE.gamma_multiply(t),
    );
    if showing && response.clicked() {
        let _ignored = mpv.command("seek", &[&format!("{end:.3}"), "absolute"]);
    }
}

/// Whether the moment at `fraction` of the file is already on disk or in mpv's cache,
/// so a preview can be grabbed without new downloading.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "cell index of a fraction in 0..=1, checked non-negative"
)]
fn is_loaded(fraction: f32, at: f64, status: &Status, pieces: &[u8]) -> bool {
    let cached = at >= status.position - 2.0 && at <= status.cached_until;
    let cell = (fraction * pieces.len() as f32).floor();
    let on_disk = !pieces.is_empty()
        && cell >= 0.0
        && pieces
            .get(cell as usize)
            .is_some_and(|&fill| fill == u8::MAX);
    cached || on_disk
}

/// How a seek-bar seek is made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScrubSeek {
    /// To the nearest keyframe: cheap, for following a drag.
    Fast,
    /// To the exact spot: for a click or letting go.
    Exact,
}

/// Fewest seconds between seeks while dragging.
const SCRUB_EVERY_SECS: f64 = 0.1;

/// Whether to seek this frame: exactly on a click or when a drag ends; while
/// dragging, a fast seek at most every [`SCRUB_EVERY_SECS`] and only once the
/// previous one has landed, so seeks never pile up behind the pointer.
fn scrub_seek(settle: bool, dragging: bool, seeking: bool, since_last: f64) -> Option<ScrubSeek> {
    if settle {
        return Some(ScrubSeek::Exact);
    }
    (dragging && !seeking && since_last >= SCRUB_EVERY_SECS).then_some(ScrubSeek::Fast)
}

fn seek_bar(ui: &Ui, track: Rect, video: &VideoFrame<'_>, status: &Status) {
    let mpv = video.mpv;
    let hit = track.expand2(vec2(0.0, 10.0));
    let response = ui
        .interact(hit, ui.scope_id().with("seek"), Sense::click_and_drag())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let active = ui.ctx().animate_bool_with_time(
        response.id,
        response.hovered() || response.dragged(),
        theme::HOVER_SECS,
    );
    // A thin line that thickens under the pointer.
    let track = track.expand2(vec2(0.0, active));
    let painter = ui.painter();
    painter.rect_filled(track, 3.0, Color32::from_white_alpha(45));
    // Downloaded parts of the file, from the piece map.
    if !video.pieces.is_empty() {
        let cell_width = track.width() / video.pieces.len() as f32;
        for (i, _) in video
            .pieces
            .iter()
            .enumerate()
            .filter(|(_, fill)| **fill == u8::MAX)
        {
            let x = cell_width.mul_add(i as f32, track.left());
            let cell = Rect::from_min_max(
                pos2(x, track.top()),
                pos2((x + cell_width).min(track.right()), track.bottom()),
            );
            painter.rect_filled(cell, 0.0, Color32::from_white_alpha(30));
        }
    }
    let cached = Rect::from_min_size(
        track.min,
        vec2(
            track.width() * fraction(status.cached_until, status.duration),
            track.height(),
        ),
    );
    painter.rect_filled(cached, 3.0, Color32::from_white_alpha(95));
    // While hovering, the part up to the pointer brightens, like a ruler.
    if let Some(pointer) = response.hover_pos() {
        let upto = Rect::from_min_max(
            track.min,
            pos2(pointer.x.clamp(track.left(), track.right()), track.bottom()),
        );
        painter.rect_filled(upto, 3.0, Color32::from_white_alpha(60));
    }
    let played = Rect::from_min_size(
        track.min,
        vec2(
            track.width() * fraction(status.position, status.duration),
            track.height(),
        ),
    );
    painter.rect_filled(played, 3.0, ACCENT);
    painter.circle_filled(
        pos2(played.right(), track.center().y),
        2.0f32.mul_add(active, 6.0),
        ACCENT,
    );
    let last_id = response.id.with("last-scrub-seek");
    let now = ui.input(|i| i.time);
    let since_last = now
        - ui.ctx()
            .data(|d| d.get_temp::<f64>(last_id))
            .unwrap_or(f64::MIN);
    if let Some(pointer) = response
        .interact_pointer_pos()
        .or_else(|| response.hover_pos())
        && status.duration > 0.0
        && let Some(kind) = scrub_seek(
            response.clicked() || response.drag_stopped(),
            response.dragged(),
            status.seeking,
            since_last,
        )
    {
        let target = f64::from(((pointer.x - track.left()) / track.width()).clamp(0.0, 1.0))
            * status.duration;
        let flags = match kind {
            ScrubSeek::Fast => "absolute+keyframes",
            ScrubSeek::Exact => "absolute+exact",
        };
        let _ignored = mpv.command("seek", &[&format!("{target:.1}"), flags]);
        ui.ctx().data_mut(|d| d.insert_temp(last_id, now));
    }

    let chapters = if status.duration > 0.0 {
        chapters(video.state)
    } else {
        Vec::new()
    };
    for (time, _) in chapters.iter().filter(|(t, _)| *t > 0.0) {
        let x = f32::mul_add(
            track.width(),
            fraction(*time, status.duration),
            track.left(),
        );
        ui.painter().line_segment(
            [pos2(x, track.top()), pos2(x, track.bottom())],
            Stroke::new(2.0, Color32::from_black_alpha(170)),
        );
    }

    if let Some(pointer) = response.hover_pos()
        && status.duration > 0.0
    {
        let along = ((pointer.x - track.left()) / track.width()).clamp(0.0, 1.0);
        let at = f64::from(along) * status.duration;
        let chapter = chapters
            .iter()
            .rev()
            .find(|(t, _)| *t <= at)
            .map(|(_, title)| title.as_str())
            .filter(|t| meaningful_chapter(t));
        let loaded = is_loaded(along, at, status, video.pieces);
        let thumbnail = if loaded {
            video
                .state
                .path
                .as_deref()
                .and_then(|url| video.thumbnails.request(url, at, ui.ctx()))
        } else {
            None
        };
        preview(
            ui,
            pointer.x,
            track,
            at,
            loaded,
            thumbnail.as_deref(),
            chapter,
        );
    }
}

/// Whether a chapter title says something: many files name chapters by their
/// start time ("00:13:35.231") or just number them, which only repeats the clock.
fn meaningful_chapter(title: &str) -> bool {
    let title = title.trim();
    let numbered = title
        .strip_prefix("Chapter")
        .is_some_and(|rest| rest.trim().chars().all(|c| c.is_ascii_digit()));
    !title.is_empty()
        && !numbered
        && !title
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, ':' | '.' | ' '))
}

/// The floating preview above the seek bar: the chapter name, a white-framed
/// frame from that moment when it is loaded, and a time pill.
fn preview(
    ui: &Ui,
    x: f32,
    track: Rect,
    at: f64,
    loaded: bool,
    thumbnail: Option<&std::path::Path>,
    chapter: Option<&str>,
) {
    const SIZE: Vec2 = Vec2::new(240.0, 135.0);
    let left = (x - SIZE.x / 2.0).clamp(track.left(), (track.right() - SIZE.x).max(track.left()));
    let painter = ui.ctx().layer_painter(egui::LayerId::new(
        egui::Order::Tooltip,
        ui.scope_id().with("seek-preview"),
    ));
    let pill_top = track.top() - 52.0;
    let top = if loaded {
        let frame = Rect::from_min_size(pos2(left, pill_top - SIZE.y - 10.0), SIZE);
        painter.rect_filled(frame, 10, theme::bg());
        if let Some(path) = thumbnail {
            // Paint on the preview's own layer: the controls' layer sits below it, so
            // an image drawn there was hidden behind the dark frame.
            let texture = egui::Image::new(crate::artwork::file_uri(path))
                .load_for_size(ui.ctx(), frame.size())
                .ok()
                .and_then(|poll| poll.texture_id());
            if let Some(texture) = texture {
                let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                painter.add(
                    egui::epaint::RectShape::filled(frame, 10, Color32::WHITE)
                        .with_texture(texture, uv),
                );
            }
        } else {
            painter.circle_stroke(
                frame.center(),
                11.0,
                Stroke::new(2.0, Color32::from_white_alpha(90)),
            );
        }
        painter.rect_stroke(
            frame,
            10,
            Stroke::new(2.0, Color32::WHITE),
            egui::StrokeKind::Outside,
        );
        frame.top()
    } else {
        pill_top
    };
    if let Some(chapter) = chapter {
        painter.text(
            pos2(left + SIZE.x / 2.0, top - 8.0),
            Align2::CENTER_BOTTOM,
            chapter,
            FontId::proportional(14.0),
            Color32::WHITE,
        );
    }
    let label = if loaded {
        theme::format_time(at)
    } else {
        format!("{} · not downloaded yet", theme::format_time(at))
    };
    let galley = painter.layout_no_wrap(label, FontId::proportional(14.0), Color32::WHITE);
    let pill = Rect::from_center_size(
        pos2(left + SIZE.x / 2.0, pill_top + 16.0),
        galley.size() + vec2(28.0, 14.0),
    );
    painter.rect_filled(
        pill,
        pill.height() / 2.0,
        Color32::from_rgba_unmultiplied(28, 28, 32, 200),
    );
    painter.galley(pill.center() - galley.size() / 2.0, galley, Color32::WHITE);
}

fn icon_button(ui: &Ui, rect: Rect, icon: Icon, tip: &str) -> egui::Response {
    let response = ui
        .interact(rect, ui.scope_id().with(tip), Sense::click())
        .on_hover_text(tip);
    let response = access::button(response, tip);
    if response.hovered() {
        ui.painter().circle_filled(
            rect.center(),
            rect.width().min(rect.height()) / 2.0 - 2.0,
            Color32::from_white_alpha(28),
        );
    }
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        icons::icon(icon),
        FontId::proportional(22.0),
        Color32::WHITE,
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn round_button(ui: &Ui, rect: Rect, icon: Icon, tip: &str) -> egui::Response {
    let response = ui
        .interact(rect, ui.scope_id().with(("round", tip)), Sense::click())
        .on_hover_text(tip);
    let response = access::button(response, tip);
    let fill = if response.hovered() {
        ACCENT
    } else {
        Color32::from_black_alpha(160)
    };
    ui.painter()
        .circle(rect.center(), rect.width() / 2.0, fill, Stroke::NONE);
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        icons::icon(icon),
        FontId::proportional(rect.width() * 0.45),
        Color32::WHITE,
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Gives mpv the picture fit: whole picture, cropped to fill, or stretched.
pub fn apply_fit(mpv: &Mpv, fit: torrent::library::VideoFit) {
    use torrent::library::VideoFit;
    let (keep_aspect, panscan) = match fit {
        VideoFit::Fit => ("yes", 0.0),
        VideoFit::Fill => ("yes", 1.0),
        VideoFit::Stretch => ("no", 0.0),
    };
    let _ignored = mpv.set_property("keepaspect", keep_aspect);
    let _ignored = mpv.set_property("panscan", panscan);
}

pub fn toggle_pause(mpv: &Mpv, paused: bool) {
    let _ignored = mpv.set_property("pause", !paused);
}

pub fn seek_relative(mpv: &Mpv, secs: f64) {
    let _ignored = mpv.command("seek", &[&format!("{secs}"), "relative"]);
}

/// Seconds the arrow keys skip.
const SKIP_SECS: f64 = 5.0;
/// How long the skip ripple stays on screen after the last press.
const FLASH_SECS: f64 = 0.75;

/// The last arrow-key skip, for the ripple on that side of the video.
#[derive(Clone, Copy)]
struct SkipFlash {
    forward: bool,
    /// Seconds skipped by presses in a row in this direction.
    total: f64,
    /// When the first and the latest press of the row happened.
    first: f64,
    last: f64,
}

fn flash_id() -> egui::Id {
    egui::Id::NULL.with("sajilo-skip-flash")
}

fn note_skip(ctx: &egui::Context, forward: bool, secs: f64, now: f64) {
    ctx.data_mut(|d| {
        let previous = d
            .get_temp::<SkipFlash>(flash_id())
            .filter(|f| f.forward == forward && now - f.last < FLASH_SECS);
        let flash = previous.map_or(
            SkipFlash {
                forward,
                total: secs,
                first: now,
                last: now,
            },
            |f| SkipFlash {
                total: f.total + secs,
                last: now,
                ..f
            },
        );
        d.insert_temp(flash_id(), flash);
    });
    ctx.request_repaint();
}

/// YouTube-style skip feedback: a soft half-circle on the side that was skipped
/// toward, with three chevrons lighting up in turn and the seconds skipped.
#[expect(clippy::cast_possible_truncation, reason = "animation fractions")]
fn seek_flash(ui: &Ui, rect: Rect) {
    let Some(flash) = ui.ctx().data(|d| d.get_temp::<SkipFlash>(flash_id())) else {
        return;
    };
    let now = ui.input(|i| i.time);
    let since_last = now - flash.last;
    if since_last >= FLASH_SECS {
        ui.ctx().data_mut(|d| d.remove::<SkipFlash>(flash_id()));
        return;
    }
    ui.ctx().request_repaint();
    let appear = ((now - flash.first) / 0.12).clamp(0.0, 1.0) as f32;
    let vanish = ((FLASH_SECS - since_last) / 0.25).clamp(0.0, 1.0) as f32;
    let fade = appear.min(vanish);

    let side_width = rect.width() * 0.36;
    let side = if flash.forward {
        Rect::from_min_max(pos2(rect.right() - side_width, rect.top()), rect.max)
    } else {
        Rect::from_min_max(rect.min, pos2(rect.left() + side_width, rect.bottom()))
    };
    let painter = ui.painter_at(side);
    // A big circle whose inner edge bulges into the video.
    let radius = rect.height().max(side_width) * 0.9;
    let center_x = if flash.forward {
        side.left() + radius
    } else {
        side.right() - radius
    };
    let grow = 0.15f32.mul_add(appear, 0.85);
    painter.circle_filled(
        pos2(center_x, rect.center().y),
        radius * grow,
        Color32::from_white_alpha(alpha(26.0 * fade)),
    );

    // Three chevrons, lit one after another in the skip direction.
    let mid = side.center();
    let phase = ((now - flash.first) / 0.16) as f32 % 3.0;
    for i in 0..3u8 {
        let slot = f32::from(i);
        let order = if flash.forward { slot } else { 2.0 - slot };
        let lit = (1.0 - (phase - order).abs()).max(0.0);
        let x = (slot - 1.0).mul_add(16.0, mid.x);
        let y = mid.y - 14.0;
        let (tip, back) = if flash.forward {
            (7.0, -7.0)
        } else {
            (-7.0, 7.0)
        };
        let shade = 0.65f32.mul_add(lit, 0.35) * fade;
        painter.add(egui::Shape::convex_polygon(
            vec![
                pos2(x + back, y - 8.0),
                pos2(x + tip, y),
                pos2(x + back, y + 8.0),
            ],
            Color32::WHITE.gamma_multiply(shade),
            Stroke::NONE,
        ));
    }
    painter.text(
        mid + vec2(0.0, 16.0),
        Align2::CENTER_CENTER,
        format!("{:.0} seconds", flash.total),
        FontId::proportional(15.0),
        Color32::WHITE.gamma_multiply(fade),
    );
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to 0..=255"
)]
pub(super) const fn alpha(value: f32) -> u8 {
    value.clamp(0.0, 255.0) as u8
}

/// Keyboard shortcuts while a video is playing. Returns true when F was pressed.
/// Result of handling player keyboard shortcuts for one frame.
#[derive(Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent one-frame key flags"
)]
pub struct KeyResult {
    pub toggle_fullscreen: bool,
    pub toggle_pip: bool,
    /// Shift+P: float the video on top of other windows.
    pub toggle_pop_out: bool,
    pub toggle_stats: bool,
    /// N was pressed and there is a next episode.
    pub next_episode: bool,
}

pub fn handle_keys(
    ctx: &egui::Context,
    mpv: &Mpv,
    state: &torrent::player::PlayerState,
) -> KeyResult {
    if ctx.egui_wants_keyboard_input() {
        return KeyResult::default();
    }
    // Read the keys first and act after: calling into egui (or mpv, whose callbacks
    // ask egui to repaint) while `ctx.input` holds its lock deadlocked the app.
    let (now, keys, shift, texts) = ctx.input(|i| {
        let keys: Vec<egui::Key> = egui::Key::ALL
            .iter()
            .copied()
            .filter(|&k| i.key_pressed(k))
            .collect();
        let texts: Vec<String> = i
            .events
            .iter()
            .filter_map(|e| match e {
                egui::Event::Text(t) => Some(t.clone()),
                _ => None,
            })
            .collect();
        (i.time, keys, i.modifiers.shift, texts)
    });
    let pressed = |key: egui::Key| keys.contains(&key);
    let typed = |text: &str| texts.iter().any(|t| t == text);
    if pressed(egui::Key::Questionmark) || (pressed(egui::Key::Slash) && shift) || typed("?") {
        toggle_shortcuts(ctx);
    }
    if pressed(egui::Key::Space) || pressed(egui::Key::K) {
        toggle_pause(mpv, state.paused);
    }
    for (key, secs) in [
        (egui::Key::ArrowLeft, -SKIP_SECS),
        (egui::Key::ArrowRight, SKIP_SECS),
        (egui::Key::J, -jump_secs(ctx)),
        (egui::Key::L, jump_secs(ctx)),
    ] {
        if pressed(key) {
            seek_relative(mpv, secs);
            note_skip(ctx, secs > 0.0, secs.abs(), now);
        }
    }
    if pressed(egui::Key::ArrowUp) {
        let _ignored = mpv.command("add", &["volume", "5"]);
    }
    if pressed(egui::Key::ArrowDown) {
        let _ignored = mpv.command("add", &["volume", "-5"]);
    }
    // Shift with , or . (that is < and >) changes speed; alone they step frames.
    let slower = typed("<") || (shift && pressed(egui::Key::Comma));
    let faster = typed(">") || (shift && pressed(egui::Key::Period));
    if slower || faster {
        let speed = state.speed;
        let _ignored = mpv.set_property("speed", step_speed(speed, faster));
    } else {
        if pressed(egui::Key::Comma) {
            let _ignored = mpv.command("frame-back-step", &[]);
        }
        if pressed(egui::Key::Period) {
            let _ignored = mpv.command("frame-step", &[]);
        }
    }
    if pressed(egui::Key::OpenBracket) {
        let _ignored = mpv.command("multiply", &["speed", "0.9"]);
    }
    if pressed(egui::Key::CloseBracket) {
        let _ignored = mpv.command("multiply", &["speed", "1.1111"]);
    }
    if pressed(egui::Key::Z) {
        let _ignored = mpv.command("add", &["sub-delay", "-0.1"]);
    }
    if pressed(egui::Key::X) {
        let _ignored = mpv.command("add", &["sub-delay", "0.1"]);
    }
    if pressed(egui::Key::M) {
        let _ignored = mpv.command("cycle", &["mute"]);
    }
    if pressed(egui::Key::C) {
        toggle_subtitles(ctx, mpv, state.sid);
    }
    let digit = DIGITS
        .iter()
        .zip(0u8..)
        .find_map(|(&key, n)| pressed(key).then_some(n));
    if let Some(digit) = digit
        && let Some(at) = percent_target(digit, state.duration)
    {
        let _ignored = mpv.command("seek", &[&format!("{at:.3}"), "absolute"]);
    }
    let (has_next, intro_end) = ctx.data(|d| {
        (
            d.get_temp::<bool>(next_available_id()).unwrap_or(false),
            d.get_temp::<Option<f64>>(intro_available_id()).flatten(),
        )
    });
    if pressed(egui::Key::S)
        && let Some(end) = intro_end
    {
        let _ignored = mpv.command("seek", &[&format!("{end:.3}"), "absolute"]);
    }
    KeyResult {
        toggle_fullscreen: pressed(egui::Key::F),
        toggle_pip: !shift && pressed(egui::Key::P),
        toggle_pop_out: shift && pressed(egui::Key::P),
        toggle_stats: pressed(egui::Key::I),
        next_episode: has_next && pressed(egui::Key::N),
    }
}

/// The number keys, 0 to 9, for jumping to a tenth of the video.
const DIGITS: [egui::Key; 10] = [
    egui::Key::Num0,
    egui::Key::Num1,
    egui::Key::Num2,
    egui::Key::Num3,
    egui::Key::Num4,
    egui::Key::Num5,
    egui::Key::Num6,
    egui::Key::Num7,
    egui::Key::Num8,
    egui::Key::Num9,
];

/// The jump lengths offered in Settings.
const JUMP_CHOICES: [u32; 4] = [5, 10, 15, 30];

/// Seconds J, L and the on-screen buttons jump for the `jump_secs` setting;
/// anything not offered means the default 10.
fn jump_length(setting: u32) -> f64 {
    f64::from(if JUMP_CHOICES.contains(&setting) {
        setting
    } else {
        10
    })
}

fn jump_secs_id() -> egui::Id {
    egui::Id::NULL.with("player-jump-secs")
}

/// Keeps the jump length setting where the keys and buttons find it; set
/// each frame before the player draws.
pub fn set_jump_secs(ctx: &egui::Context, setting: u32) {
    ctx.data_mut(|d| d.insert_temp(jump_secs_id(), jump_length(setting)));
}

/// Seconds J, L and the on-screen buttons jump.
fn jump_secs(ctx: &egui::Context) -> f64 {
    ctx.data(|d| d.get_temp(jump_secs_id())).unwrap_or(10.0)
}

/// The shortcut list's row for J and L, which follows the setting.
const JUMP_ROW: &str = "Back or forward 10 seconds";

/// The playback speeds offered, slowest first.
const SPEEDS: [f64; 7] = [0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0];

/// The next speed step up or down from `current`; a speed between steps moves to
/// the nearest step in that direction, and the ends stay put.
fn step_speed(current: f64, faster: bool) -> f64 {
    const NEAR: f64 = 0.01;
    let next = if faster {
        SPEEDS.iter().copied().find(|&s| s > current + NEAR)
    } else {
        SPEEDS.iter().rev().copied().find(|&s| s < current - NEAR)
    };
    next.unwrap_or(if faster {
        SPEEDS[SPEEDS.len() - 1]
    } else {
        SPEEDS[0]
    })
}

/// Where digit `n` jumps: `n` tenths of the way in; nothing until the length is known.
fn percent_target(digit: u8, duration: f64) -> Option<f64> {
    (duration > 0.0 && digit <= 9).then(|| duration * f64::from(digit) / 10.0)
}

/// Turns subtitles off, or back on with the track that was showing before.
fn toggle_subtitles(ctx: &egui::Context, mpv: &Mpv, current: Option<i64>) {
    let last_id = egui::Id::NULL.with("player-last-subtitle");
    if let Some(id) = current {
        ctx.data_mut(|d| d.insert_temp(last_id, id));
        let _ignored = mpv.set_property("sid", "no");
    } else {
        match ctx.data(|d| d.get_temp::<i64>(last_id)) {
            Some(id) => {
                let _ignored = mpv.set_property("sid", id);
            }
            None => {
                let _ignored = mpv.set_property("sid", "auto");
            }
        }
    }
}

/// Set each frame by the player: whether N can play a next episode.
fn next_available_id() -> egui::Id {
    egui::Id::NULL.with("player-next-available")
}

/// Set each frame by the player: where S skips to while Skip intro shows.
fn intro_available_id() -> egui::Id {
    egui::Id::NULL.with("player-intro-available")
}

/// The shortcuts, by group: what each does and its keys.
const SHORTCUTS: [(&str, &[(&str, &[&str])]); 4] = [
    (
        "Playback",
        &[
            ("Play or pause", &["Space", "K"]),
            ("Back or forward 5 seconds", &["←", "→"]),
            (JUMP_ROW, &["J", "L"]),
            ("Jump to 0%–90%", &["0–9"]),
            ("Slower or faster", &["<", ">"]),
            ("Fine speed steps", &["[", "]"]),
            ("Previous or next frame", &[",", "."]),
        ],
    ),
    (
        "Episodes",
        &[
            ("Next episode", &["N"]),
            ("Skip intro (when shown)", &["S"]),
        ],
    ),
    (
        "Sound and subtitles",
        &[
            ("Volume", &["↑", "↓"]),
            ("Mute", &["M"]),
            ("Subtitles on or off", &["C"]),
            ("Subtitles earlier or later", &["Z", "X"]),
        ],
    ),
    (
        "Window",
        &[
            ("Full screen", &["F"]),
            ("Mini-player", &["P"]),
            ("Float on top of other windows", &["Shift", "P"]),
            ("Stats for nerds", &["I"]),
            ("This list", &["?"]),
            ("Back, or leave full screen", &["Esc"]),
        ],
    ),
];

fn shortcuts_overlay(ui: &Ui, rect: Rect, help_id: egui::Id) {
    const PAD: f32 = 24.0;
    const HEADER: f32 = 44.0;
    const GROUP: f32 = 30.0;
    const ROW: f32 = 28.0;
    const COLUMN: f32 = 340.0;
    const GAP: f32 = 32.0;
    // Two columns when the window is wide enough, so the list never runs off screen.
    let two = rect.width() >= 2.0f32.mul_add(COLUMN, 2.0f32.mul_add(PAD, GAP + 24.0));
    let split = if two { 2 } else { SHORTCUTS.len() };
    let (left, right) = SHORTCUTS.split_at(split);
    let column_height = |groups: &[(&str, &[(&str, &[&str])])]| {
        let rows: usize = groups.iter().map(|(_, rows)| rows.len()).sum();
        #[expect(clippy::cast_precision_loss, reason = "a few dozen rows")]
        let height = ROW.mul_add(rows as f32, GROUP * groups.len() as f32);
        height
    };
    let height = 2.0f32.mul_add(PAD, HEADER + 6.0) + column_height(left).max(column_height(right));
    let width = if two {
        2.0f32.mul_add(COLUMN, 2.0f32.mul_add(PAD, GAP))
    } else {
        2.0f32.mul_add(PAD, COLUMN)
    };
    let box_rect = Rect::from_center_size(
        rect.center(),
        vec2(
            width.min(rect.width() - 24.0),
            height.min(rect.height() - 24.0),
        ),
    );
    // Dim the video behind, then the card.
    ui.painter()
        .rect_filled(rect, 0, Color32::from_black_alpha(110));
    let painter = ui.painter().with_clip_rect(box_rect);
    painter.rect_filled(box_rect, theme::RADIUS_LG, player_menu::PANEL_FILL);
    painter.rect_stroke(
        box_rect,
        theme::RADIUS_LG,
        Stroke::new(1.0, theme::border()),
        egui::StrokeKind::Inside,
    );
    let inner = box_rect.shrink(PAD);
    painter.text(
        pos2(inner.left(), inner.top() + 14.0),
        Align2::LEFT_CENTER,
        "Keyboard shortcuts",
        FontId::proportional(18.0),
        Color32::WHITE,
    );
    let close = Rect::from_center_size(
        pos2(inner.right() - 12.0, inner.top() + 14.0),
        vec2(28.0, 28.0),
    );
    if icon_button(ui, close, Icon::X, "Close").clicked() {
        ui.ctx().data_mut(|d| d.insert_temp(help_id, false));
    }
    let column_width = if two {
        (inner.width() - GAP) / 2.0
    } else {
        inner.width()
    };
    for (index, groups) in [left, right].into_iter().enumerate() {
        #[expect(clippy::cast_precision_loss, reason = "column 0 or 1")]
        let x = (column_width + GAP).mul_add(index as f32, inner.left());
        let column = Rect::from_min_size(
            pos2(x, inner.top() + HEADER),
            vec2(column_width, inner.height() - HEADER),
        );
        shortcut_column(&painter, column, groups, GROUP, ROW);
    }
}

/// One column of the shortcuts sheet: group titles, then each action with its keys.
fn shortcut_column(
    painter: &egui::Painter,
    column: Rect,
    groups: &[(&str, &[(&str, &[&str])])],
    group_height: f32,
    row: f32,
) {
    let mut y = column.top();
    for &(group, rows) in groups {
        y += group_height / 2.0 + 4.0;
        painter.text(
            pos2(column.left(), y),
            Align2::LEFT_CENTER,
            group.to_uppercase(),
            FontId::proportional(11.0),
            ACCENT,
        );
        y += group_height / 2.0 - 4.0;
        for (what, keys) in rows {
            let mid = y + row / 2.0;
            let what = if *what == JUMP_ROW {
                format!("Back or forward {} seconds", jump_secs(painter.ctx()))
            } else {
                (*what).to_owned()
            };
            painter.text(
                pos2(column.left(), mid),
                Align2::LEFT_CENTER,
                what,
                FontId::proportional(13.5),
                Color32::from_gray(225),
            );
            player_menu::keycaps(
                painter,
                column.right(),
                mid,
                keys,
                Color32::from_white_alpha(16),
            );
            y += row;
        }
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "a 0–1 fraction for drawing"
)]
fn fraction(part: f64, whole: f64) -> f32 {
    if whole > 0.0 {
        (part / whole).clamp(0.0, 1.0) as f32
    } else {
        0.0
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "window sizes in pixels fit in i32"
)]
fn px(value: f32) -> i32 {
    value.round().clamp(1.0, 8192.0) as i32
}

/// A slim volume bar: white fill on a faint track, with a knob that grows on hover.
/// Click or drag to set; muted shows as empty.
fn volume_slider(ui: &Ui, rect: Rect, mpv: &Mpv, status: &Status) {
    let response = ui
        .interact(rect, ui.scope_id().with("volume"), Sense::click_and_drag())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let track = Rect::from_center_size(rect.center(), vec2(rect.width() - 12.0, 4.0));
    let mut volume = status.volume.clamp(0.0, 100.0);
    if let Some(pointer) = response
        .interact_pointer_pos()
        .filter(|_| response.is_pointer_button_down_on() || response.clicked())
    {
        volume =
            f64::from(((pointer.x - track.left()) / track.width()).clamp(0.0, 1.0) * 100.0).round();
        let _ignored = mpv.set_property("volume", volume);
        if status.muted {
            let _ignored = mpv.set_property("mute", false);
        }
    }

    let shown = if status.muted { 0.0 } else { volume };
    #[expect(clippy::cast_possible_truncation, reason = "a 0..=1 fraction")]
    let fraction = (shown / 100.0) as f32;
    let active = ui.ctx().animate_bool_with_time(
        response.id,
        response.hovered() || response.dragged(),
        theme::HOVER_SECS,
    );
    let painter = ui.painter();
    painter.rect_filled(track, 2.0, Color32::from_white_alpha(50));
    let filled = Rect::from_min_max(
        track.min,
        pos2(track.width().mul_add(fraction, track.left()), track.max.y),
    );
    painter.rect_filled(
        filled,
        2.0,
        if active > 0.0 {
            Color32::WHITE.lerp_to_gamma(ACCENT, active)
        } else {
            Color32::WHITE
        },
    );
    let knob = pos2(filled.right(), track.center().y);
    painter.circle_filled(knob, 2.5f32.mul_add(active, 4.5), Color32::WHITE);
    if response.hovered() || response.dragged() {
        response.on_hover_text(format!("Volume {shown:.0}%"));
    }
}

/// Side of [`back_button`], the same as the close button.
const BACK_SIDE: f32 = 38.0;

/// The show's name, and the episode under it, between `x` at height `center_y`;
/// cut short with an ellipsis when the window is narrow.
fn player_heading(
    ui: &Ui,
    x: std::ops::RangeInclusive<f32>,
    center_y: f32,
    heading: &PlayerHeading,
) {
    let width = x.end() - x.start();
    if heading.title.is_empty() || width < 80.0 {
        return;
    }
    let line = |text: &str, size: f32, color: Color32| {
        let mut job = egui::text::LayoutJob::single_section(
            text.to_owned(),
            egui::TextFormat {
                font_id: FontId::proportional(size),
                color,
                ..Default::default()
            },
        );
        job.wrap = egui::text::TextWrapping::truncate_at_width(width);
        ui.fonts_mut(|f| f.layout_job(job))
    };
    let title = line(&heading.title, 16.0, Color32::WHITE);
    let episode = heading
        .episode
        .as_deref()
        .map(|e| line(e, 13.0, Color32::from_white_alpha(190)));
    let height = title.size().y + episode.as_ref().map_or(0.0, |e| e.size().y + 1.0);
    let mut y = center_y - height / 2.0;
    let painter = ui.painter();
    let title_height = title.size().y;
    painter.galley(pos2(*x.start(), y), title, Color32::WHITE);
    y += title_height + 1.0;
    if let Some(episode) = episode {
        painter.galley(pos2(*x.start(), y), episode, Color32::WHITE);
    }
}

/// Seconds the play or pause symbol takes to swell and fade after a toggle.
const PAUSE_PULSE_SECS: f64 = 0.6;

/// A round play or pause symbol in the middle of the video. It swells and
/// fades each time playback pauses or resumes, however that happened (a
/// click, Space, a headset button). While paused, a quiet play button stays.
#[expect(clippy::cast_possible_truncation, reason = "animation fractions")]
fn pause_indicator(ui: &Ui, rect: Rect, status: &Status) {
    let id = egui::Id::NULL.with("sajilo-pause-pulse");
    let now = ui.input(|i| i.time);
    // The last paused state seen, and when it last changed.
    let (was_paused, changed_at) = ui
        .ctx()
        .data(|d| d.get_temp::<(Option<bool>, f64)>(id))
        .unwrap_or((None, f64::NEG_INFINITY));
    let changed_at = match was_paused {
        Some(was) if was != status.paused && !status.waiting => now,
        _ => changed_at,
    };
    ui.ctx()
        .data_mut(|d| d.insert_temp(id, (Some(status.paused), changed_at)));
    if status.waiting {
        return;
    }
    let since = now - changed_at;
    let pulse = (since < PAUSE_PULSE_SECS).then(|| (since / PAUSE_PULSE_SECS) as f32);
    let resting = ui
        .ctx()
        .animate_bool_with_time(id.with("resting"), status.paused, 0.25);
    if pulse.is_none() && resting <= 0.0 {
        return;
    }
    if pulse.is_some() {
        ui.ctx().request_repaint();
    }
    let painter = ui.painter_at(rect);
    let center = rect.center();
    let base = 36.0;
    // The pulse: a disc that grows and fades, showing what just happened.
    if let Some(t) = pulse {
        let ease = 1.0 - (1.0 - t).powi(3);
        let fade = 1.0 - t;
        let radius = base * 0.4f32.mul_add(ease, 1.0);
        painter.circle_filled(
            center,
            radius,
            Color32::from_black_alpha(alpha(140.0 * fade)),
        );
        if status.paused {
            painter.text(
                center,
                Align2::CENTER_CENTER,
                icons::icon(Icon::Pause),
                FontId::proportional(radius * 0.8),
                Color32::WHITE.gamma_multiply(fade),
            );
        } else {
            play_triangle(
                &painter,
                center,
                radius * 0.7,
                Color32::WHITE.gamma_multiply(fade),
            );
        }
    }
    // While paused, a quiet play button stays once the pulse is over.
    let settle = pulse.unwrap_or(1.0);
    let shown = resting * settle;
    if status.paused && shown > 0.0 {
        let radius = base * 0.1f32.mul_add(shown, 0.9);
        painter.circle_filled(
            center,
            radius,
            Color32::from_black_alpha(alpha(110.0 * shown)),
        );
        painter.circle_stroke(
            center,
            radius,
            Stroke::new(1.5, Color32::from_white_alpha(alpha(60.0 * shown))),
        );
        play_triangle(
            &painter,
            center,
            radius * 0.7,
            Color32::WHITE.gamma_multiply(shown),
        );
    }
}

/// A play triangle `height` tall whose centre of weight sits on `center`, so it
/// looks centred in a circle at any size (a font glyph's box doesn't).
fn play_triangle(painter: &egui::Painter, center: egui::Pos2, height: f32, color: Color32) {
    let width = height * 0.88;
    let left = center.x - width / 3.0;
    let half = height / 2.0;
    let points = vec![
        pos2(left, center.y - half),
        pos2(left + width, center.y),
        pos2(left, center.y + half),
    ];
    // A stroke in the same colour rounds the corners a little.
    painter.add(egui::Shape::convex_polygon(
        points,
        color,
        Stroke::new(height * 0.1, color),
    ));
}

/// A round button at `min`: a back arrow, or the shrink icon in full screen.
/// It matches the close button in the other corner.
fn back_button(ui: &Ui, min: egui::Pos2, fullscreen: bool) -> egui::Response {
    let (icon, label) = if fullscreen {
        (Icon::Minimize2, "Exit full screen")
    } else {
        (Icon::ArrowLeft, "Back")
    };
    round_button(
        ui,
        Rect::from_min_size(min, vec2(BACK_SIDE, BACK_SIDE)),
        icon,
        label,
    )
}

/// Bottom margin for subtitles while the controls are hidden, in mpv's 720-line
/// script units (mpv's own default of 22 left a visible gap).
const SUB_MARGIN: f32 = 12.0;

/// Raises subtitles by `lift` points above the bottom while the control bar
/// shows, so they never sit under the seek bar.
fn lift_subtitles(ui: &Ui, mpv: &Mpv, rect: Rect, lift: f32) {
    let lift = lift / rect.height().max(1.0) * 720.0;
    let margin = (SUB_MARGIN + lift).round();
    let id = egui::Id::NULL.with("sajilo-sub-margin");
    let last = ui.ctx().data(|d| d.get_temp::<f32>(id));
    if last != Some(margin) {
        ui.ctx().data_mut(|d| d.insert_temp(id, margin));
        #[expect(
            clippy::cast_possible_truncation,
            reason = "a margin of a few hundred units"
        )]
        let _ignored = mpv.set_property("sub-margin-y", margin as i64);
    }
}

/// The local clock time `remaining` seconds of video at `speed` finish, like
/// `9:42 PM`; `None` when the length isn't known yet.
fn ends_at(remaining: f64, speed: f64) -> Option<String> {
    if !(remaining.is_finite() && remaining > 0.0) {
        return None;
    }
    let speed = if speed > 0.0 { speed } else { 1.0 };
    let span = jiff::SignedDuration::try_from_secs_f64(remaining / speed).ok()?;
    let end = jiff::ZonedDateTime::now().checked_add(span).ok()?;
    Some(end.strftime("%-I:%M %p").to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_episode_list_opens_on_the_season_playing() {
        let in_season = |file_id, season, playing| DrawerEpisode {
            season,
            ..episode(file_id, playing, false, 0.0)
        };
        let eps = [
            in_season(0, Some(1), false),
            in_season(1, Some(2), false),
            in_season(2, Some(2), true),
            in_season(3, Some(3), false),
        ];
        assert_eq!(episode_seasons(&eps), [Some(1), Some(2), Some(3)]);
        assert_eq!(default_season(&eps), Some(2));
        // Nothing playing: the first season.
        assert_eq!(default_season(&eps[3..]), Some(3));
        // No seasons at all: one unnamed group.
        let loose = [in_season(0, None, false), in_season(1, None, true)];
        assert_eq!(episode_seasons(&loose), [None]);
        assert_eq!(default_season(&loose), None);
    }

    #[test]
    fn counts_down_from_the_credits_and_runs_out_once() {
        assert_eq!(countdown_left(100.0, 120.0, 10), None);
        assert_eq!(countdown_left(120.0, 120.0, 10), Some(10));
        assert_eq!(countdown_left(120.2, 120.0, 10), Some(10));
        assert_eq!(countdown_left(122.5, 120.0, 10), Some(8));
        assert_eq!(countdown_left(129.9, 120.0, 10), Some(1));
        assert_eq!(countdown_left(130.0, 120.0, 10), Some(0));
        assert_eq!(countdown_left(500.0, 120.0, 10), Some(0));
        assert_eq!(countdown_left(125.0, 120.0, 0), None);
    }

    #[test]
    fn skips_by_itself_only_when_entering_an_intro_or_recap() {
        let marks = torrent::player::Marks {
            intro: Some((60.0, 120.0)),
            recap: Some((0.0, 30.0)),
            credits: None,
        };
        assert_eq!(auto_skip_target(marks, 0.2), Some(30.0));
        assert_eq!(auto_skip_target(marks, 60.5), Some(120.0));
        // Resumed or sought into the middle: the button is left to the viewer.
        assert_eq!(auto_skip_target(marks, 90.0), None);
        assert_eq!(auto_skip_target(marks, 45.0), None);
        assert_eq!(
            auto_skip_target(torrent::player::Marks::default(), 1.0),
            None
        );
    }

    fn track(lang: &str, title: &str, external: bool) -> Track {
        Track {
            id: 3,
            title: title.into(),
            lang: lang.into(),
            codec: "subrip".into(),
            external,
            selected: false,
        }
    }

    fn episode(file_id: usize, playing: bool, ready: bool, downloaded: f32) -> DrawerEpisode {
        DrawerEpisode {
            file_id,
            label: format!("S01E0{file_id}"),
            title: None,
            watched: false,
            playing,
            ready,
            season: Some(1),
            episode: u32::try_from(file_id).ok(),
            progress: 0.0,
            downloaded,
            deleted: false,
            duration: 0.0,
        }
    }

    #[test]
    fn folds_the_bar_before_anything_overlaps() {
        // Time forms: with the end time, elapsed / total, elapsed.
        let times = [260.0, 130.0, 70.0];
        let wide = fit_bar(1600.0, 10.0, 6.0, &times);
        assert_eq!(
            wide,
            BarFit {
                fold: false,
                slider: true,
                time: Some(0)
            }
        );
        // A laptop-width window folds the extra buttons but keeps the full time.
        let laptop = fit_bar(820.0, 10.0, 6.0, &times);
        assert!(laptop.fold && laptop.slider);
        assert_eq!(laptop.time, Some(0));
        // Narrower still: the end time goes, then the slider, then the total.
        assert_eq!(fit_bar(600.0, 10.0, 6.0, &times).time, Some(1));
        let small = fit_bar(500.0, 10.0, 6.0, &times);
        assert!(!small.slider);
        assert_eq!(fit_bar(420.0, 10.0, 6.0, &times).time, Some(2));
        assert_eq!(fit_bar(200.0, 10.0, 6.0, &times).time, None);
        // Whatever is chosen fits.
        for free in (200..1800).step_by(20) {
            #[expect(clippy::cast_precision_loss, reason = "test widths are small")]
            let free = free as f32;
            let fit = fit_bar(free, 10.0, 6.0, &times);
            let slots: f32 = if fit.fold { 6.0 } else { 10.0 };
            let volume = if fit.slider { VOLUME_WIDTH } else { 48.0 };
            let time = fit.time.and_then(|i| times.get(i)).map_or(0.0, |w| w + 8.0);
            let need = slots.mul_add(SLOT, volume + 8.0 + time + 16.0);
            assert!(fit.time.is_none() || need <= free, "{free}: {fit:?}");
        }
    }

    #[test]
    fn tells_how_ready_the_next_episode_is() {
        let list = [
            episode(1, false, true, 1.0),
            episode(2, true, false, 0.4),
            episode(3, false, false, 0.62),
            episode(4, false, false, 0.0),
        ];
        let next = up_next(&list).map(|e| e.file_id);
        assert_eq!(next, Some(3));
        assert_eq!(readiness(&list[2]), Readiness::Downloading(0.62));
        assert_eq!(episode_status(&list[2], true), "Up next  ·  62% downloaded");
        assert_eq!(readiness(&list[0]), Readiness::Ready);
        assert_eq!(readiness(&list[3]), Readiness::Streams);
        // The last episode has nothing after it.
        let finale = [episode(1, false, true, 1.0), episode(2, true, true, 1.0)];
        assert!(up_next(&finale).is_none());
        // A removed episode streams again, whatever was on disk before.
        let mut gone = episode(5, false, false, 0.5);
        gone.deleted = true;
        assert_eq!(readiness(&gone), Readiness::Streams);
    }

    #[test]
    fn s_skips_whichever_part_is_playing() {
        let marks = torrent::player::Marks {
            recap: Some((0.0, 40.0)),
            intro: Some((40.0, 100.0)),
            credits: None,
        };
        assert_eq!(skip_target(marks, 10.0), Some(40.0));
        assert_eq!(skip_target(marks, 60.0), Some(100.0));
        assert_eq!(skip_target(marks, 99.5), None);
        assert_eq!(skip_target(marks, 500.0), None);
    }

    #[test]
    fn steps_through_the_speeds() {
        assert!((step_speed(1.0, true) - 1.25).abs() < 1e-9);
        assert!((step_speed(1.0, false) - 0.75).abs() < 1e-9);
        // Between steps (after [ or ]): to the nearest step that way.
        assert!((step_speed(1.1, true) - 1.25).abs() < 1e-9);
        assert!((step_speed(1.1, false) - 1.0).abs() < 1e-9);
        // The ends stay put.
        assert!((step_speed(2.0, true) - 2.0).abs() < 1e-9);
        assert!((step_speed(0.5, false) - 0.5).abs() < 1e-9);
        assert!((step_speed(3.0, false) - 2.0).abs() < 1e-9);
    }

    #[test]
    fn scrubbing_follows_with_cheap_seeks_and_lands_exactly() {
        assert_eq!(scrub_seek(true, false, true, 0.0), Some(ScrubSeek::Exact));
        assert_eq!(scrub_seek(false, true, false, 0.2), Some(ScrubSeek::Fast));
        // Too soon, or the last one hasn't landed: wait.
        assert_eq!(scrub_seek(false, true, false, 0.05), None);
        assert_eq!(scrub_seek(false, true, true, 1.0), None);
        // Just hovering never seeks.
        assert_eq!(scrub_seek(false, false, false, 9.0), None);
    }

    #[test]
    fn says_loading_only_for_slow_seeks() {
        assert!(!seek_is_slow(None, 10.0));
        assert!(!seek_is_slow(Some(10.0), 10.2));
        assert!(seek_is_slow(Some(10.0), 10.5));
    }

    #[test]
    fn jump_length_follows_the_setting() {
        assert!((jump_length(30) - 30.0).abs() < f64::EPSILON);
        assert!((jump_length(5) - 5.0).abs() < f64::EPSILON);
        assert!((jump_length(0) - 10.0).abs() < f64::EPSILON);
        assert!((jump_length(7) - 10.0).abs() < f64::EPSILON);
    }

    #[test]
    fn number_keys_jump_to_tenths() {
        assert_eq!(percent_target(0, 3000.0), Some(0.0));
        assert_eq!(percent_target(5, 3000.0), Some(1500.0));
        assert_eq!(percent_target(9, 3000.0), Some(2700.0));
        assert_eq!(percent_target(3, 0.0), None);
        assert_eq!(percent_target(10, 3000.0), None);
    }

    #[test]
    fn scrolling_changes_the_volume_within_bounds() {
        // A mouse wheel notch (about 50 points) is about 5%.
        assert_eq!(wheel_step(50.0, 50.0), Some(55.0));
        assert_eq!(wheel_step(50.0, -50.0), Some(45.0));
        assert_eq!(wheel_step(98.0, 50.0), Some(100.0));
        assert_eq!(wheel_step(100.0, 50.0), None);
        assert_eq!(wheel_step(0.0, -50.0), None);
        // Tiny trackpad jitter does nothing.
        assert_eq!(wheel_step(50.0, 0.2), None);
    }

    #[test]
    fn hides_clock_like_chapter_titles() {
        assert!(!meaningful_chapter("00:13:35.231"));
        assert!(!meaningful_chapter("Chapter 03"));
        assert!(!meaningful_chapter(""));
        assert!(meaningful_chapter("Opening Credits"));
    }

    #[test]
    fn labels_tracks_readably() {
        let text = |t: &Track| track_text(t);
        assert_eq!(
            text(&track("eng", "", false)),
            ("English".into(), "Text".into())
        );
        assert_eq!(
            text(&track("eng", "SDH", false)),
            ("English".into(), "SDH · Text".into())
        );
        assert_eq!(
            text(&track("fr", "Forced", true)),
            ("French".into(), "Forced · Text · From file".into())
        );
        assert_eq!(
            text(&track("", "sub", true)),
            ("Loaded subtitles".into(), "Text · From file".into())
        );
        assert_eq!(
            text(&track("", "", false)),
            ("Track 3".into(), "Text".into())
        );
        assert_eq!(text(&track("xx", "", false)), ("xx".into(), "Text".into()));
    }
}
