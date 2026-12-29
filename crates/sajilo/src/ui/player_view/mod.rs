//! The in-window video player: the video itself plus transport controls.
//!
//! Controls talk to mpv directly (pause, seek, volume, tracks); everything that
//! affects downloading goes through the controller.

use crate::remote::Remote;
use crate::ui::i18n::{t, tf};
use eframe::egui::{self, Align2, Color32, FontId, Rect, Sense, Stroke, Ui, Vec2, pos2, vec2};

use super::access;
use super::icons::{self, Icon};
use super::player_menu;
use super::theme::{self, ACCENT};

mod controls;
use controls::{FLOAT_BAR, compact_controls, float_controls, full_controls};
mod ambient;
mod cast;
pub(super) mod clip;
pub(super) mod outside;
pub(in crate::ui) use cast::*;
mod episodes;
pub(in crate::ui) use episodes::*;
mod menus;
pub(in crate::ui) use menus::*;
mod prompts;

mod pace;
pub(in crate::ui) use pace::pace_card;
use prompts::{
    NextPrompt, auto_skip_target, chapters, next_episode_prompt, skip_prompt, skip_target,
};
mod seek;
pub use seek::meaningful_chapter;
use seek::{SKIP_SECS, catch_up_subtitles, note_skip, seek_bar, seek_flash};
mod keys;
mod learn;
pub use keys::*;
pub(super) use learn::menu as learn_menu;
mod feel;
mod glide;
use feel::{Note, arrow_skip, hold_for_speed, show_note, tell, undo_jump, watch_jumps};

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
    /// Learn a language from the subtitles, or stop.
    SetLearning(torrent::library::Learning),
    /// Show subtitles for a moment after a short jump back, or not.
    SetCatchUp(bool),
    /// Keep the sound delay for the speakers or headphones in use.
    KeepOutputDelay(bool),
    /// Look up a word: the word, its line and the subtitles' language.
    LookUpWord(String, String, String),
    /// Hide the word looked up.
    CloseLookup,
    /// Keep the word looked up.
    KeepWord,
    /// Drop a kept word.
    ForgetWord(String),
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
    /// Play here as well, while the TV goes on.
    WatchHereToo,
    /// Wait for a slow download, or play on.
    Pace(torrent::controller::PaceChoice),
    /// Play the smaller version on offer.
    PlayLighter,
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
    pub mpv: &'static Remote,
    /// Live playback properties from `mpv-events` (never blocks on `mpv`).
    pub state: &'a torrent::player::PlayerState,
    pub texture: Option<egui::TextureId>,
    /// The picture's colours, for the black bars around it.
    pub ambient: Option<crate::video::Ambient>,
    /// The size mpv draws at; the texture is this big until it is changed.
    pub render_px: &'a mut [i32; 2],
    /// How black the box behind the picture is, 0 to 1. Less on the way into and
    /// out of full screen, where the whole page darkens instead.
    pub box_shade: f32,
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
    /// The download can't keep up: what the player offers.
    pub pace: Option<&'a torrent::controller::PaceView>,
    /// Subtitles from speech: models and progress.
    pub whisper: &'a torrent::controller::WhisperView,
    /// What is playing, shown beside Back while the controls are up.
    pub heading: &'a PlayerHeading,
    /// Learning a language from the subtitles.
    pub learn: Learn<'a>,
    /// Subtitles show for a moment after a short jump back.
    pub catch_up: bool,
    /// Where the sound goes, once the system said.
    pub sound_output: Option<&'a torrent::controller::SoundOutput>,
}

impl VideoFrame<'_> {
    /// Seconds of the sound delay that belong to the output, not the video.
    fn output_delay(&self) -> f64 {
        self.sound_output.and_then(|o| o.delay).unwrap_or(0.0)
    }
}

/// Learning a language from the subtitles: the choices, the word looked up and
/// the words kept.
#[derive(Clone, Copy)]
pub struct Learn<'a> {
    pub choice: torrent::library::Learning,
    pub lookup: Option<&'a torrent::words::Lookup>,
    pub words: &'a [torrent::words::SavedWord],
}

impl<'a> Learn<'a> {
    pub fn of(snap: &'a torrent::controller::Snapshot) -> Self {
        Self {
            choice: snap.settings.learning,
            lookup: snap.lookup.as_ref(),
            words: &snap.words,
        }
    }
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
        t("Loading…"),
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
    theme::over_video(ui, |ui| draw(ui, video, size, place))
}

fn draw(ui: &mut Ui, video: &mut VideoFrame<'_>, size: Vec2, place: Place) -> Vec<PlayerAction> {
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
    #[expect(clippy::cast_precision_loss, reason = "a screen's pixels")]
    let made = vec2(video.render_px[0] as f32, video.render_px[1] as f32);
    if !video.moving {
        let ppp = ui.ctx().pixels_per_point();
        *video.render_px = [px(rect.width() * ppp), px(rect.height() * ppp)];
    }

    if video.cast.covers_player {
        if response.double_clicked() {
            actions.push(match place {
                Place::Mini => PlayerAction::Expand,
                Place::Floating => PlayerAction::TogglePopOut,
                Place::Page | Place::Full => PlayerAction::ToggleFullscreen,
            });
        }
        let video: &VideoFrame<'_> = video;
        let mut menu = |ui: &mut Ui, page: egui::Id, actions: &mut Vec<PlayerAction>| {
            player_menu::subtitles_menu(ui, page, video, actions);
        };
        let mut area = ui.new_child(egui::UiBuilder::new().max_rect(rect));
        cast_screen(&mut area, rect, video.cast, place, &mut menu, &mut actions);
        return actions;
    }

    let radius = if compact { 12 } else { 0 };
    let shade = Color32::BLACK.gamma_multiply(video.box_shade);
    ui.painter().rect_filled(rect, radius, shade);
    if let Some(texture) = video.texture {
        let (place, part) = glide::placed(rect, made, video.state.aspect, video.picture.0.fit);
        egui::Image::new((texture, place.size()))
            .uv(part)
            .corner_radius(radius)
            .paint_at(ui, place);
    }
    if let Some(ambient) = &video.ambient
        && video.picture.0.fit == torrent::library::VideoFit::Fit
        && !small
    {
        ambient::paint(ui, rect, ambient, video.state.aspect);
    }

    if !compact {
        seek_flash(ui, rect);
    }
    let mpv = video.mpv;
    let status = Status::from_state(video.state);
    if video.live.is_none() {
        watch_jumps(ui.ctx(), video.state);
    }
    let speeding = hold_for_speed(ui, &response, mpv, &status, !small && video.live.is_none());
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
            let (rebuffer_count, waited) = ui.ctx().data_mut(|d| {
                let (was_waiting, mut times): (bool, Vec<f64>) =
                    d.get_temp(rebuf_id).unwrap_or((false, Vec::new()));
                times.retain(|t| now_secs - *t <= 60.0);
                if !was_waiting {
                    times.push(now_secs);
                }
                let count = times.len();
                // A start older than the minute kept has waited at least that.
                let waited = times.last().map_or(60.0, |t| now_secs - *t);
                d.insert_temp(rebuf_id, (true, times));
                (count, waited)
            });
            #[expect(clippy::cast_possible_truncation, reason = "seconds waited")]
            let line = video.transfer.and_then(|t| {
                let peers = usize::try_from(t.peers).unwrap_or(usize::MAX);
                super::launch::swarm_line(waited as f32, peers, t.down_mibps)
            });
            if let Some(line) = line {
                ui.painter().text(
                    rect.center() + vec2(0.0, 32.0),
                    egui::Align2::CENTER_TOP,
                    line,
                    egui::FontId::proportional(13.0),
                    Color32::WHITE,
                );
            }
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
                tf(format!("Buffering {}%", status.buffering_pct.clamp(0, 100)))
            } else {
                t("Buffering…").to_owned()
            };
            pill_ui.label(egui::RichText::new(label).size(13.0).color(Color32::WHITE));
            if rebuffer_count >= 2 {
                pill_ui.add_space(10.0);
                if theme::pill(&mut pill_ui, t("Switch Source"), false).clicked() {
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
            super::stats::paint(ui, rect, video.mpv.mpv(), video.transfer);
        }
    }

    if response.double_clicked() {
        actions.push(match place {
            Place::Mini => PlayerAction::Expand,
            Place::Floating => PlayerAction::TogglePopOut,
            Place::Page | Place::Full => PlayerAction::ToggleFullscreen,
        });
    } else if response.clicked() && !compact && !speeding {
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
    catch_up_subtitles(ui.ctx(), video);
    if matches!(place, Place::Page | Place::Full) {
        let frame = ui.ctx().cumulative_frame_nr();
        ui.ctx()
            .data_mut(|d| d.insert_temp(player_drawn_id(), frame));
    }
    lift_subtitles(ui, mpv, rect, lift * opacity);
    learn::show(ui, rect, video, lift * opacity, small, &mut actions);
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
        mpv.command("seek", &[&format!("{end:.3}"), "absolute"]);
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
            t("Skip recap"),
            t("Jump past the recap"),
            &status,
            opacity,
        );
        skip_prompt(
            ui,
            rect,
            mpv,
            video.marks.intro,
            t("Skip intro"),
            t("Jump past the opening"),
            &status,
            opacity,
        );
    }
    if !small
        && !video.moving
        && let Some(offer) = video.pace
    {
        pace_card(ui, rect, offer, opacity, &mut actions);
    }
    if !compact && !video.moving {
        show_note(ui, rect, mpv, video.state);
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
        full_controls(&controls, rect, video, &status, fullscreen, &mut actions);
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
fn wheel_volume(ui: &Ui, mpv: &Remote, status: &Status) {
    let delta = ui.input_mut(|i| {
        let delta = i.smooth_scroll_delta.y;
        i.smooth_scroll_delta = Vec2::ZERO;
        delta
    });
    if let Some(volume) = wheel_step(status.volume, delta) {
        mpv.set_property("volume", volume);
        tell(ui.ctx(), Note::Volume);
        if status.muted && volume > 0.0 {
            mpv.set_property("mute", false);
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

/// The last frame the full player drew in.
fn player_drawn_id() -> egui::Id {
    egui::Id::NULL.with("player-drawn-frame")
}

/// The shortcuts sheet over any page but the full player, which draws its own;
/// `?` opens it there too, and Esc closes it. While something plays, `playing`,
/// the player's own keys see to `?`.
pub fn page_shortcuts(ctx: &egui::Context, playing: bool) {
    let help_id = egui::Id::NULL.with("player-shortcuts-open");
    let drawn = ctx.data(|d| d.get_temp::<u64>(player_drawn_id()));
    if drawn.is_some_and(|frame| frame + 1 >= ctx.cumulative_frame_nr()) {
        return;
    }
    let typing = ctx.memory(|m| m.focused().is_some());
    let asked = !typing
        && !playing
        && ctx.input(|i| {
            i.key_pressed(egui::Key::Questionmark)
                || (i.key_pressed(egui::Key::Slash) && i.modifiers.shift)
        });
    if asked {
        toggle_shortcuts(ctx);
    }
    if !ctx.data(|d| d.get_temp::<bool>(help_id).unwrap_or(false)) {
        return;
    }
    if !asked && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        toggle_shortcuts(ctx);
        return;
    }
    let screen = ctx.content_rect();
    egui::Area::new(egui::Id::NULL.with("page-shortcuts"))
        .order(egui::Order::Foreground)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            // Nothing under the sheet can be clicked; a click beside it closes it.
            let behind = ui.allocate_rect(screen, Sense::click());
            theme::over_video(ui, |ui| shortcuts_overlay(ui, screen, help_id));
            if behind.clicked() {
                toggle_shortcuts(ctx);
            }
        });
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
                if menu_row(ui, false, Some(Icon::Flag), t("Intro ends here"), &detail).clicked() {
                    actions.push(PlayerAction::SetIntroMarker(Some((start, position))));
                    ui.ctx().data_mut(|d| d.remove::<f64>(start_id));
                    ui.close();
                }
            }
            _ => {
                if menu_row(ui, false, Some(Icon::Flag), t("Intro starts here"), &now).clicked() {
                    ui.ctx().data_mut(|d| d.insert_temp(start_id, position));
                }
            }
        }
        if let Some((from, to)) = marker
            && menu_row(
                ui,
                false,
                Some(Icon::X),
                t("Forget marked intro"),
                &format!("{} – {}", theme::format_time(from), theme::format_time(to)),
            )
            .clicked()
        {
            actions.push(PlayerAction::SetIntroMarker(None));
            ui.close();
        }
    });
}

/// Saves the current frame (without subtitles) to `~/Pictures/Sajilo`.
pub(super) fn screenshot(mpv: &Remote) {
    let dir = torrent::library::home_dir().join("Pictures").join("Sajilo");
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let path = dir.join(format!("Sajilo-{stamp}.png"));
    mpv.command("screenshot-to-file", &[&path.to_string_lossy(), "video"]);
}

pub(super) fn format_speed(speed: f64) -> String {
    let text = format!("{speed:.2}");
    format!("{}×", text.trim_end_matches('0').trim_end_matches('.'))
}

fn icon_button(ui: &Ui, rect: Rect, icon: Icon, tip: &str) -> egui::Response {
    let response = ui
        .interact(rect, ui.scope_id().with(tip), Sense::click())
        .on_hover_text(tip);
    let response = access::button(response, tip);
    let hover = ui
        .ctx()
        .animate_bool_with_time(response.id, response.hovered(), theme::HOVER_SECS);
    let from = theme::mark(ui);
    if hover > 0.0 {
        ui.painter().circle_filled(
            rect.center(),
            rect.width().min(rect.height()) / 2.0 - 2.0,
            Color32::from_white_alpha(alpha(28.0 * hover)),
        );
    }
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        icons::icon(icon),
        FontId::proportional(22.0),
        Color32::WHITE,
    );
    theme::sink(ui, from, &response);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn round_button(ui: &Ui, rect: Rect, icon: Icon, tip: &str) -> egui::Response {
    let response = ui
        .interact(rect, ui.scope_id().with(("round", tip)), Sense::click())
        .on_hover_text(tip);
    let response = access::button(response, tip);
    let hover = ui
        .ctx()
        .animate_bool_with_time(response.id, response.hovered(), theme::HOVER_SECS);
    let fill = Color32::from_black_alpha(160).lerp_to_gamma(ACCENT, hover);
    let from = theme::mark(ui);
    ui.painter()
        .circle(rect.center(), rect.width() / 2.0, fill, Stroke::NONE);
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        icons::icon(icon),
        FontId::proportional(rect.width() * 0.45),
        Color32::WHITE,
    );
    theme::sink(ui, from, &response);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Gives mpv the picture fit: whole picture, cropped to fill, or stretched.
pub fn apply_fit(mpv: &Remote, fit: torrent::library::VideoFit) {
    use torrent::library::VideoFit;
    let (keep_aspect, panscan) = match fit {
        VideoFit::Fit => ("yes", 0.0),
        VideoFit::Fill => ("yes", 1.0),
        VideoFit::Stretch => ("no", 0.0),
    };
    mpv.set_property("keepaspect", keep_aspect);
    mpv.set_property("panscan", panscan);
}

pub fn toggle_pause(mpv: &Remote, paused: bool) {
    mpv.set_property("pause", !paused);
}

pub fn seek_relative(mpv: &Remote, secs: f64) {
    mpv.command("seek", &[&format!("{secs}"), "relative"]);
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to 0..=255"
)]
pub(super) const fn alpha(value: f32) -> u8 {
    value.clamp(0.0, 255.0) as u8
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
fn volume_slider(ui: &Ui, rect: Rect, mpv: &Remote, status: &Status) {
    let response = ui
        .interact(rect, ui.scope_id().with("volume"), Sense::click_and_drag())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let response = crate::ui::access::slider(response, t("Volume"));
    let track = Rect::from_center_size(rect.center(), vec2(rect.width() - 12.0, 4.0));
    let mut volume = status.volume.clamp(0.0, 100.0);
    if let Some(pointer) = response
        .interact_pointer_pos()
        .filter(|_| response.is_pointer_button_down_on() || response.clicked())
    {
        volume =
            f64::from(((pointer.x - track.left()) / track.width()).clamp(0.0, 1.0) * 100.0).round();
        mpv.set_property("volume", volume);
        if status.muted {
            mpv.set_property("mute", false);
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
        response.on_hover_text(tf(format!("Volume {shown:.0}%")));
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
    let pulse = (since < PAUSE_PULSE_SECS).then_some((since / PAUSE_PULSE_SECS) as f32);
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
        (Icon::Minimize2, t("Exit full screen"))
    } else {
        (Icon::ArrowLeft, t("Back"))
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
fn lift_subtitles(ui: &Ui, mpv: &Remote, rect: Rect, lift: f32) {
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
        mpv.set_property("sub-margin-y", margin as i64);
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
    use super::controls::{BarFit, SLOT, VOLUME_WIDTH, fit_bar};
    use super::prompts::countdown_left;
    use super::seek::{ScrubSeek, meaningful_chapter, scrub_seek};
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
