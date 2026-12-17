//! The Sajilo window: a top bar, then either the home screen or a title page.

mod access;
mod addon_link;
mod calendar;
mod carousel;
mod charts;
mod detail;
mod discover;
mod downloads;
mod episode_tile;
mod error_fix;
mod following;
mod genre;
mod home;
pub mod icons;
mod launch;
mod library;
mod player_menu;
mod player_view;
mod posters;
mod profiles;
mod scroll_lock;
mod search;
mod settings;
mod settings_index;
mod sleep;
mod stats;
mod stream_picker;
pub mod theme;
mod title_page;
mod together;
mod tv;
mod watch_view;
mod welcome;
mod widgets;

use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, Align2, CentralPanel, Color32, Frame, Key, Layout, Rect, RichText, ScrollArea,
    TextEdit, ViewportCommand, Window, vec2,
};

use crate::video::VideoSurface;
use access::Named as _;
use icons::Icon;
use libmpv2::Mpv;
use player_view::{PlayerAction, VideoFrame};
use tokio::sync::{mpsc, watch};
use torrent::controller::{Command, Snapshot};
use torrent::library::Settings;
use torrent::subtitles::SubtitleQuery;

use theme::{ACCENT, MARGIN};

/// Set by View → Search to focus the search field.
const FOCUS_SEARCH: &str = "menu-focus-search";
/// Where Help → Report a Problem goes.
const REPORT_URL: &str = "https://github.com/SurajAdhikari01/sajilo-player/issues/new";

#[cfg(target_os = "macos")]
const fn shortcut_search_chip() -> &'static str {
    "⌘K"
}

#[cfg(not(target_os = "macos"))]
const fn shortcut_search_chip() -> &'static str {
    "Ctrl K"
}

#[cfg(target_os = "macos")]
const fn shortcut_paste_hint() -> &'static str {
    "Paste with ⌘V, then press Enter."
}

#[cfg(not(target_os = "macos"))]
const fn shortcut_paste_hint() -> &'static str {
    "Paste with Ctrl+V, then press Enter."
}

/// Something the viewer did this frame, applied after drawing.
#[expect(
    dead_code,
    reason = "some variants kept for direct show/lookahead actions"
)]
pub enum Action {
    /// Send a command to the controller as it is.
    Send(Command),
    /// Start the video that failed to load again (it resumes where it left off).
    RetryLaunch,
    /// Open a title's page.
    OpenTitle(Box<torrent::discovery::TitleCard>),
    /// Open a genre's page.
    OpenGenre(String),
    QuickPlay(Box<torrent::discovery::TitleCard>),
    /// Search titles or an actor's filmography.
    SearchTitles(String),
    /// Open Settings, searching for this.
    OpenSettings(String),
    /// Play a stream from the picker.
    PlayStream {
        request: Box<torrent::controller::StreamRequest>,
        candidate: Box<torrent::streams::Candidate>,
    },
    Home,
    Open(String),
    /// Open a library title: its download's page, else its title page.
    OpenLibraryTitle(String),
    /// Open a library title on one episode (its season, with it picked).
    OpenEpisode {
        title: String,
        key: String,
    },
    /// Resume or continue a library title from Home.
    ResumeTitle(String),
    /// Go to another screen.
    Go(Screen),
    /// Play a random episode of a library title and keep shuffling.
    Shuffle(String),
    /// Play one of the viewer's own files: title id and video key.
    PlayFile {
        title: String,
        key: String,
    },
    /// Open the title page and start playing its next episode.
    OpenAndPlay(String),
    Video(PlayerAction),
    Play {
        show: String,
        file_id: usize,
    },
    SetWatched {
        show: String,
        file_id: usize,
        watched: bool,
    },
    DeleteEpisode {
        show: String,
        file_id: usize,
    },
    ConfirmRemove(String),
    /// Per-show download-ahead count (`None` follows Settings).
    SetShowLookahead {
        show: String,
        lookahead: Option<usize>,
    },
    UpdateSettings(Settings),
    /// Switch between the dark and light looks.
    ToggleAppearance,
    /// Refresh the list of local network interfaces for VPN Guard.
    RefreshNetworkInterfaces,
    /// Run an opt-in IP leak check against `api.ipify.org`.
    CheckIpLeak,
    /// Clear the in-player loading overlay (after fade-out or choosing another stream).
    ClearLaunch,
}

/// Where the video is shown.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum VideoMode {
    /// At the top of its title page.
    Page,
    /// In the corner while browsing elsewhere.
    Mini,
    Full,
}

/// Seconds a move between places takes.
const MOVE_SECS: f64 = 0.42;

/// Animates the video between places: opening, page ↔ mini player ↔ full screen,
/// and closing.
#[derive(Default)]
struct Motion {
    mode: Option<VideoMode>,
    /// The mode before the current move, to fade the full-screen backdrop out.
    previous: Option<VideoMode>,
    /// Where the move started; `None` grows it in from its target (opening).
    from: Option<Rect>,
    start: f64,
    /// Where the video was drawn last frame.
    drawn: Option<Rect>,
    /// The spot a closed video fades out from, and when it closed.
    closed: Option<(Rect, f64)>,
}

impl Motion {
    fn update(&mut self, mode: Option<VideoMode>, now: f64) {
        if mode == self.mode {
            return;
        }
        if mode.is_none() {
            self.closed = self.drawn.take().map(|r| (r, now));
        } else {
            self.from = if self.mode.is_none() {
                None
            } else {
                self.drawn
            };
            self.start = now;
            self.closed = None;
        }
        self.previous = self.mode;
        self.mode = mode;
    }

    #[expect(clippy::cast_possible_truncation, reason = "a fraction in 0..=1")]
    fn progress(&self, now: f64) -> f32 {
        ((now - self.start) / MOVE_SECS).clamp(0.0, 1.0) as f32
    }

    fn moving(&self, now: f64) -> bool {
        self.mode.is_some() && self.progress(now) < 1.0
    }

    /// Whether the app draws the video on top instead of the page laying it out.
    fn floating(&self, now: f64) -> bool {
        self.mode != Some(VideoMode::Page) || self.moving(now)
    }

    /// The rect to draw at this frame on the way to `target`, and the opacity.
    fn place(&mut self, target: Rect, now: f64) -> (Rect, f32) {
        let t = ease(self.progress(now));
        let (from, opacity) = self.from.map_or_else(
            || {
                (
                    Rect::from_center_size(target.center(), target.size() * 0.92),
                    t,
                )
            },
            |from| (from, 1.0),
        );
        let rect = from.lerp_towards(&target, t);
        self.drawn = Some(rect);
        (rect, opacity)
    }

    /// How dark the full-screen backdrop behind the video is (0–1): it fades in on
    /// the way into full screen and out on the way back.
    fn backdrop(&self, now: f64) -> f32 {
        let t = ease(self.progress(now));
        match (self.previous, self.mode) {
            (_, Some(VideoMode::Full)) => t,
            (Some(VideoMode::Full), _) => 1.0 - t,
            _ => 0.0,
        }
    }

    /// The closed video's last spot and how far its fade-out is (0–1), while it lasts.
    #[expect(clippy::cast_possible_truncation, reason = "a fraction in 0..=1")]
    fn closing(&self, now: f64) -> Option<(Rect, f32)> {
        let (rect, at) = self.closed?;
        let t = (now - at) / 0.25;
        (t < 1.0).then_some((rect, t.max(0.0) as f32))
    }
}

/// Cubic ease-in-out: starts and lands gently, so big moves (into full screen) do
/// not jump on their first frame.
/// How long a page takes to fade in after switching to it.
const PAGE_FADE_SECS: f32 = 0.18;

fn ease(t: f32) -> f32 {
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0f32).mul_add(t, 2.0).powi(3) / 2.0
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Screen {
    Home,
    Series,
    Movies,
    Downloads,
    Watchlist,
    Favorites,
    Following,
    Calendar,
    Title(String),
    /// A title found through search or an add-on, by id.
    Detail(String),
    Tv,
    Search,
    Library,
    Settings,
    /// A genre's page, by name.
    Genre(String),
    /// Watch parties and the phones that are on.
    Together,
}

impl Screen {
    /// The page's scroll id: one per page, and per title for title pages.
    fn scroll_key(&self) -> String {
        match self {
            Self::Home => "home".to_owned(),
            Self::Series => "series".to_owned(),
            Self::Movies => "movies".to_owned(),
            Self::Downloads => "downloads".to_owned(),
            Self::Watchlist => "watchlist".to_owned(),
            Self::Favorites => "favorites".to_owned(),
            Self::Following => "following".to_owned(),
            Self::Calendar => "calendar".to_owned(),
            Self::Title(id) => format!("title:{id}"),
            Self::Detail(id) => format!("detail:{id}"),
            Self::Tv => "tv".to_owned(),
            Self::Search => "search".to_owned(),
            Self::Library => "library".to_owned(),
            Self::Settings => "settings".to_owned(),
            Self::Genre(name) => format!("genre:{name}"),
            Self::Together => "together".to_owned(),
        }
    }
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "independent window flags, each set by its own control"
)]
pub struct SajiloApp {
    /// One direction per scroll gesture (see `scroll_lock`).
    scroll_lock: scroll_lock::ScrollLock,
    /// When loaded images were last measured against their memory budget.
    images_checked: Instant,
    /// The screen loaded images were last dropped on. They aren't dropped
    /// twice on one screen, which could need more than the budget by itself.
    images_dropped_on: Option<Screen>,
    commands: mpsc::Sender<Command>,
    snapshot: watch::Receiver<std::sync::Arc<Snapshot>>,
    screen: Screen,
    /// The screen drawn last and when it replaced the one before, for the
    /// fade between pages.
    shown_screen: (Screen, Option<Instant>),
    season: Option<u32>,
    /// Text in the Search page's field.
    title_search: search::State,
    /// When a search result was sent to play: its title page opens when it starts.
    awaiting_play: Option<Instant>,
    quick_play: Option<String>,
    /// The last command that started a video, for Retry.
    last_launch: Option<Command>,
    /// The volume and mute last saved, and a change waiting to be saved with when
    /// it was first seen.
    volume: VolumeSaver,
    /// Links and files from later launches of the app.
    inbox: Option<crate::single_instance::Inbox>,
    /// Media keys and the system's now-playing controls.
    media: Option<crate::media_controls::MediaKeys>,
    /// What is being started, shown full screen until its video plays.
    launching: Option<launch::Launch>,
    /// The Who's watching screen.
    profiles: profiles::Picker,
    /// When the viewer cancelled a start: a video that starts anyway soon
    /// after is stopped.
    cancelled_launch: Option<Instant>,
    /// A title page to open on a given video (title id, video key).
    detail_focus: Option<(String, String)>,
    /// Resume pressed for a title whose page had to load first: play this
    /// `(title, video key)` once it has.
    resume_pending: Option<(String, String)>,
    /// The UI scale and density last applied.
    look: Option<(f32, bool, bool)>,
    /// The app icon, for the top bar.
    logo: Option<egui::TextureHandle>,
    /// The picture fit last given to mpv.
    applied_fit: Option<torrent::library::VideoFit>,
    add_open: bool,
    link: String,
    settings_draft: Option<Settings>,
    confirm_remove: Option<String>,
    toast: Option<(String, Instant)>,
    /// The controller's notice shown last, and since when.
    notice_seen: Option<(u64, Instant)>,
    notice_dismissed: Option<u64>,
    mpv_warning_dismissed: bool,
    last_error_seen: Option<String>,
    mpv: Option<&'static Mpv>,
    player_state: Option<watch::Receiver<torrent::player::PlayerState>>,
    video: Option<VideoSurface>,
    /// Pixel size the video was drawn at last frame; mpv renders at this size.
    render_px: [i32; 2],
    fullscreen: bool,
    last_playing: Option<(String, usize)>,
    /// Archive card under the pointer and since when, for hover preloading.
    /// Open subtitle search panel and its query.
    subtitle_query: Option<SubtitleQuery>,
    thumbnails: crate::thumbnails::Thumbnailer,
    /// Ticked videos in the "Choose videos" window, for the torrent it shows.
    picking: Option<(String, std::collections::BTreeSet<usize>, String)>,
    motion: Motion,
    /// Video full screen put the window into full screen, so leaving it should undo that.
    window_made_fullscreen: bool,
    /// The window floats small on top of others, showing only the video.
    popped: Option<PopOut>,
    /// Float on top was asked for in full screen: waiting for the window to leave it.
    pop_out_pending: Option<Instant>,
    /// A `sajilo://watch` link waiting for its title to load, then to play.
    link_watch: Option<LinkWatch>,
    /// Add-ons a `sajilo://addons` link offers, waiting for a yes.
    addon_offer: Option<Vec<String>>,
    sleep: sleep::SleepTimer,
    still_there: sleep::StillThere,
    /// "Continue from phone?": whether the player was paused last frame, and
    /// the offer on screen (the phone's position, when it was offered).
    handoff_was_paused: bool,
    handoff_offer: Option<(f64, Instant)>,
    /// The phone position the viewer chose to stay away from: not offered again.
    handoff_declined: Option<f64>,
    /// Join requests put off with "Later": they wait in Settings instead.
    knocks_later: std::collections::HashSet<String>,
    /// The join request the window last asked for attention about.
    knock_alerted: Option<String>,
    /// Where the window was before full screen moved it to the main screen,
    /// and whether it is waiting to go back there.
    fullscreen_return: Option<(egui::Pos2, bool)>,
    /// Muted player for card hover previews.
    preview: Option<crate::preview::Preview>,
    updater: crate::updater::Updater,
    welcome: welcome::WelcomeState,
    back_stack: Vec<Screen>,
    forward_stack: Vec<Screen>,
    stats_for_nerds: bool,
    /// Pending window close while macOS exits native full screen first.
    closing: Option<Instant>,
}

impl SajiloApp {
    pub fn new(
        commands: mpsc::Sender<Command>,
        snapshot: watch::Receiver<std::sync::Arc<Snapshot>>,
        mpv: Option<&'static Mpv>,
        player_state: Option<watch::Receiver<torrent::player::PlayerState>>,
        video: Option<VideoSurface>,
        preview: Option<crate::preview::Preview>,
        inbox: Option<crate::single_instance::Inbox>,
        media: Option<crate::media_controls::MediaKeys>,
    ) -> Self {
        // Home opens first; start fetching its browse rows.
        let _full_queue_is_retried_on_next_visit = commands.try_send(Command::LoadDiscover);
        Self {
            scroll_lock: scroll_lock::ScrollLock::default(),
            preview,
            updater: crate::updater::Updater::new(),
            commands,
            snapshot,
            images_checked: Instant::now(),
            images_dropped_on: None,
            screen: Screen::Home,
            shown_screen: (Screen::Home, None),
            season: None,
            title_search: search::State::default(),
            awaiting_play: None,
            quick_play: None,
            last_launch: None,
            volume: VolumeSaver::default(),
            inbox,
            media,
            launching: None,
            profiles: profiles::Picker::default(),
            cancelled_launch: None,
            detail_focus: None,
            resume_pending: None,
            look: None,
            logo: None,
            applied_fit: None,
            add_open: false,
            link: String::new(),
            settings_draft: None,
            confirm_remove: None,
            toast: None,
            notice_seen: None,
            notice_dismissed: None,
            mpv_warning_dismissed: false,
            last_error_seen: None,
            mpv,
            player_state,
            video,
            render_px: [1280, 720],
            fullscreen: false,
            last_playing: None,
            subtitle_query: None,
            thumbnails: crate::thumbnails::Thumbnailer::new(),
            picking: None,
            motion: Motion::default(),
            window_made_fullscreen: false,
            popped: None,
            pop_out_pending: None,
            link_watch: None,
            addon_offer: None,
            sleep: sleep::SleepTimer::Off,
            still_there: sleep::StillThere::default(),
            handoff_was_paused: true,
            handoff_offer: None,
            handoff_declined: None,
            knocks_later: std::collections::HashSet::new(),
            knock_alerted: None,
            fullscreen_return: None,
            welcome: welcome::WelcomeState::default(),
            back_stack: Vec::new(),
            forward_stack: Vec::new(),
            stats_for_nerds: false,
            closing: None,
        }
    }

    fn cancel_launch(&mut self) {
        self.quick_play = None;
        self.launching = None;
        self.awaiting_play = None;
        self.cancelled_launch = Some(Instant::now());
        if let Some(video) = &mut self.video {
            video.clear();
        }
        self.send(Command::ChooseStream);
        self.send(Command::StopPlayback);
    }

    /// Video full screen. The window itself only changes state when it was not
    /// already full screen, so leaving video full screen never takes the app out of
    /// a full-screen window the viewer chose.
    fn set_fullscreen(&mut self, ctx: &egui::Context, on: bool) {
        if self.fullscreen == on {
            return;
        }
        self.fullscreen = on;
        if on {
            // macOS does not always report native full screen, so a window that is
            // maximized or already covers its monitor counts too.
            let window_full = ctx.input(|i| {
                let v = i.viewport();
                let covers_monitor = match (v.outer_rect, v.monitor_size) {
                    (Some(rect), Some(monitor)) => {
                        rect.width() >= monitor.x - 2.0 && rect.height() >= monitor.y - 2.0
                    }
                    _ => false,
                };
                v.fullscreen.unwrap_or(false) || v.maximized.unwrap_or(false) || covers_monitor
            });
            tracing::debug!(window_full, "entering video full screen");
            self.window_made_fullscreen = !window_full;
            if !window_full {
                self.end_pop_out(ctx);
                let main_screen = self.snapshot.borrow().settings.fullscreen_screen
                    == torrent::library::FullscreenScreen::Main;
                if main_screen && let Some(rect) = ctx.input(|i| i.viewport().outer_rect) {
                    // The main screen's top left is the desktop's origin on every
                    // system; step in so the menu bar or taskbar can't catch it.
                    self.fullscreen_return = Some((rect.min, false));
                    ctx.send_viewport_cmd(ViewportCommand::OuterPosition(egui::pos2(48.0, 48.0)));
                }
                ctx.send_viewport_cmd(ViewportCommand::Fullscreen(true));
            }
        } else if std::mem::take(&mut self.window_made_fullscreen) {
            ctx.send_viewport_cmd(ViewportCommand::Fullscreen(false));
            if let Some((_, waiting)) = &mut self.fullscreen_return {
                *waiting = true;
            }
        }
    }

    /// Puts a window that full screen moved to the main screen back where it
    /// was, once it has left full screen (moving it before is ignored).
    fn return_from_main_screen(&mut self, ctx: &egui::Context) {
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
    fn toggle_pop_out(&mut self, ctx: &egui::Context) {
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
            ctx.send_viewport_cmd(ViewportCommand::Fullscreen(false));
            self.window_made_fullscreen = false;
            self.pop_out_pending = Some(Instant::now());
            return;
        }
        self.start_pop_out(ctx);
    }

    /// Floats the window once it has left full screen (or after a moment, if the
    /// system never says so).
    fn finish_pending_pop_out(&mut self, ctx: &egui::Context) {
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

    fn start_pop_out(&mut self, ctx: &egui::Context) {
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

    fn end_pop_out(&mut self, ctx: &egui::Context) {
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

    fn toggle_mini_player(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        self.set_fullscreen(ctx, false);
        let on_playing_page = match (&self.screen, &snap.now_playing) {
            (Screen::Title(id), Some((show, _))) => id == show,
            (Screen::Tv, _) => snap.now_playing_live.is_some(),
            _ => false,
        };
        if on_playing_page {
            if self.back_stack.is_empty() {
                self.go(Screen::Home);
            } else {
                self.go_back();
            }
        } else if snap.now_playing_live.is_some() {
            self.go(Screen::Tv);
        } else if let Some((show, _)) = &snap.now_playing {
            self.go(Screen::Title(show.clone()));
        }
    }

    /// Does what a menu bar item asks.
    fn menu_command(
        &mut self,
        ctx: &egui::Context,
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
                ctx.data_mut(|d| d.insert_temp(egui::Id::NULL.with(FOCUS_SEARCH), true));
            }
            M::FullScreen => {
                let full = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
                ctx.send_viewport_cmd(ViewportCommand::Fullscreen(!full));
            }
            M::Appearance => actions.push(Action::ToggleAppearance),
            M::Shortcuts => player_view::toggle_shortcuts(ctx),
            M::ReportProblem => ctx.open_url(egui::OpenUrl::new_tab(REPORT_URL)),
            M::Quit => ctx.send_viewport_cmd(ViewportCommand::Close),
            M::PlayPause | M::NextEpisode | M::Back10 | M::Forward10 => {
                let Some(mpv) = self.mpv.filter(|_| active) else {
                    return;
                };
                match command {
                    M::PlayPause => {
                        let _ignored = mpv.command("cycle", &["pause"]);
                    }
                    M::NextEpisode => actions.push(Action::Video(PlayerAction::NextEpisode)),
                    M::Back10 => player_view::seek_relative(mpv, -10.0),
                    _ => player_view::seek_relative(mpv, 10.0),
                }
            }
        }
    }

    /// Links from later launches, media keys, and what the system's
    /// now-playing controls show.
    fn desktop_hooks(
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
            self.menu_command(ctx, active, command, &mut actions);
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
                Remote::Play => {
                    let _ignored = mpv.set_property("pause", false);
                }
                Remote::Pause => {
                    let _ignored = mpv.set_property("pause", true);
                }
                Remote::Toggle => {
                    let _ignored = mpv.command("cycle", &["pause"]);
                }
                Remote::Next => {
                    if let Some((show, file_id)) = next_episode(snap) {
                        self.send(Command::Play { show, file_id });
                    }
                }
                Remote::Restart => {
                    let _ignored = mpv.command("seek", &["0", "absolute"]);
                }
                Remote::Stop => actions.push(Action::Video(PlayerAction::Close)),
                Remote::SeekBy(secs) => player_view::seek_relative(mpv, secs),
                Remote::SeekTo(secs) => {
                    let _ignored = mpv.command("seek", &[&format!("{secs:.1}"), "absolute"]);
                }
                Remote::Volume(volume) => {
                    let _ignored = mpv.set_property("volume", volume);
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
    fn sleep_and_still_there(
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
            let _ignored = mpv.set_property("pause", true);
        }
        let position = player_state.position;
        let duration = player_state.duration;
        let end = snap.marks.credits.unwrap_or(duration);
        match self.sleep.tick(now, position, end) {
            sleep::SleepTick::Nothing => {}
            sleep::SleepTick::Pause => {
                let _ignored = mpv.set_property("pause", true);
                self.sleep = sleep::SleepTimer::Off;
                self.toast = Some(("Sleep timer paused the video".to_owned(), now));
            }
            sleep::SleepTick::Warn(left) => {
                dim_picture(ctx, sleep::dim_amount(left));
                let text = format!(
                    "Pausing in {}",
                    theme::format_time(left.as_secs_f64().ceil())
                );
                match timer_card(ctx, "sleep-card", Icon::Moon, &text, "+10 min", "Turn off") {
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
            let text = format!("Still watching {show}?");
            match timer_card(ctx, "still-card", Icon::Tv, &text, "Continue", "Stop") {
                Some(true) => {
                    self.still_there.answered();
                    let _ignored = mpv.set_property("pause", false);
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
    fn knock_prompt(&mut self, ctx: &egui::Context) {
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
    fn phone_handoff(
        &mut self,
        ctx: &egui::Context,
        snap: &Snapshot,
        mpv: &libmpv2::Mpv,
        player_state: &torrent::player::PlayerState,
        now: Instant,
    ) {
        use torrent::cast::handoff::{Resume, resume_choice};
        const OFFER_FOR: Duration = Duration::from_secs(15);
        let started = self.handoff_was_paused && !player_state.paused;
        self.handoff_was_paused = player_state.paused;
        if started && snap.cast.active_device.is_none() {
            let remote = (snap.cast.phone_video.is_some()
                && snap.cast.phone_video == snap.now_playing)
                .then_some(snap.cast.position_secs);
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
        let text = format!("Your phone got to {}", theme::format_time(remote_secs));
        match timer_card(
            ctx,
            "handoff-card",
            Icon::Smartphone,
            &text,
            "Continue from there",
            "Stay here",
        ) {
            Some(true) => {
                let _ignored = mpv.command("seek", &[&format!("{remote_secs:.3}"), "absolute"]);
                self.handoff_offer = None;
            }
            Some(false) => {
                self.handoff_offer = None;
                self.handoff_declined = Some(remote_secs);
            }
            None => ctx.request_repaint_after(Duration::from_millis(500)),
        }
    }

    /// A link or file handed over by a later launch, or a `sajilo://` link.
    fn open_argument(&mut self, arg: String) {
        use torrent::deeplink::DeepLink;
        match torrent::deeplink::parse(&arg) {
            Some(DeepLink::Title { id, kind }) => self.open_link_title(&id, kind),
            Some(DeepLink::Watch {
                title,
                kind,
                video,
                at,
            }) => {
                self.open_link_title(&title, kind);
                self.link_watch = Some(LinkWatch {
                    title,
                    video,
                    at,
                    since: Instant::now(),
                    started: false,
                });
            }
            Some(DeepLink::Addons(urls)) => {
                let urls = addon_link::offered_urls(urls);
                if urls.is_empty() {
                    self.toast = Some((
                        "That link has no add-ons Sajilo can add.".to_owned(),
                        Instant::now(),
                    ));
                } else {
                    self.addon_offer = Some(urls);
                }
            }
            Some(DeepLink::Party(_)) => {
                self.toast = Some((
                    "Watch parties aren't in this version of Sajilo yet.".to_owned(),
                    Instant::now(),
                ));
            }
            None => self.send(Command::Add(arg)),
        }
    }

    /// Opens the page of a title a link names.
    fn open_link_title(&mut self, id: &str, kind: Option<torrent::library::TitleKind>) {
        let known = self
            .snapshot
            .borrow()
            .titles
            .iter()
            .find(|t| t.id == id)
            .map(library::card_of);
        let card = known.unwrap_or_else(|| torrent::discovery::TitleCard {
            id: id.to_owned(),
            kind: kind.unwrap_or_else(|| link_kind_guess(id)),
            name: String::new(),
            year: None,
            poster: None,
            overview: String::new(),
            source: "a link".to_owned(),
            rating: None,
        });
        self.go(Screen::Detail(id.to_owned()));
        self.send(Command::OpenTitle(Box::new(card)));
    }

    /// Moves a `sajilo://watch` link along: plays its video once the title
    /// has loaded, then jumps to its moment once the video runs.
    fn follow_link_watch(&mut self, snap: &Snapshot, player_state: &torrent::player::PlayerState) {
        let Some(watch) = self.link_watch.as_mut() else {
            return;
        };
        if watch.since.elapsed() > LINK_WATCH_TIMEOUT {
            self.link_watch = None;
            return;
        }
        if !watch.started {
            let detail = &snap.detail;
            let Some(title) = detail
                .title
                .as_ref()
                .filter(|_| detail.id == watch.title && !detail.loading)
            else {
                return;
            };
            let series = title.kind == torrent::library::TitleKind::Series;
            let key = watch.video.clone().unwrap_or_else(|| {
                snap.titles
                    .iter()
                    .find(|t| t.id == title.id)
                    .and_then(|t| t.up_next.as_ref())
                    .map_or_else(
                        || {
                            if series {
                                torrent::library::episode_key(1, 1)
                            } else {
                                torrent::library::MOVIE_KEY.to_owned()
                            }
                        },
                        |n| n.key.clone(),
                    )
            });
            watch.started = true;
            let title = title.clone();
            if watch.at.is_none() {
                self.link_watch = None;
            }
            if let Some(video) = &mut self.video {
                video.clear();
            }
            self.launching = Some(launch::Launch::new(&title, &key, snap));
            self.go(Screen::Title(title.id.clone()));
            self.awaiting_play = Some(Instant::now());
            self.send(Command::FindStreams(Box::new(
                torrent::controller::StreamRequest {
                    title,
                    video_key: key,
                    auto_play: true,
                },
            )));
            return;
        }
        let playing = playing_title_id(snap).is_some_and(|t| t == watch.title);
        let Some(mpv) = self.mpv.filter(|_| playing) else {
            return;
        };
        if player_state.duration > 0.0 {
            if let Some(at) = watch.at {
                let _ignored = mpv.set_property("time-pos", at);
            }
            self.link_watch = None;
        }
    }

    fn send(&mut self, command: Command) {
        let starts_video = match &command {
            Command::FindStreams(request) => request.auto_play,
            Command::PlayStream { .. } | Command::Play { .. } | Command::PlayFile { .. } => true,
            _ => false,
        };
        if starts_video {
            self.last_launch = Some(command.clone());
        }
        if let Err(e) = self.commands.try_send(command) {
            self.toast = Some((format!("Sajilo is busy, try again ({e})"), Instant::now()));
        }
    }

    /// Starts the last video again after it failed: reloads its download first if
    /// that is what failed, then asks for it as before. The controller resumes
    /// from the saved position.
    fn retry_launch(&mut self, snap: &Snapshot) {
        let Some(command) = self.last_launch.clone() else {
            return;
        };
        if let Command::Play { show, .. } = &command
            && snap
                .shows
                .iter()
                .any(|s| &s.id == show && s.load_error.is_some())
        {
            self.send(Command::RetryLoad(show.clone()));
        }
        if let Some(launch) = &mut self.launching {
            launch.restart(snap);
        }
        if let Some(video) = &mut self.video {
            video.clear();
        }
        self.awaiting_play = Some(Instant::now());
        self.send(command);
    }

    fn apply(&mut self, ctx: &egui::Context, snap: &Snapshot, action: Action) {
        match action {
            Action::Home => self.go(Screen::Home),
            Action::Open(id) => self.open_show(snap, &id),
            Action::OpenAndPlay(id) => {
                if let Some(video) = &mut self.video {
                    video.clear();
                }
                let episode = snap.shows.iter().find(|s| s.id == id).and_then(|s| {
                    theme::next_episode(s)
                        .or_else(|| s.episodes.first())
                        .map(|e| e.file_id)
                });
                if let Some(l) = launch_for_show(snap, &id, episode) {
                    self.launching = Some(l);
                }
                if let Some(file_id) = episode {
                    self.send(Command::Play {
                        show: id.clone(),
                        file_id,
                    });
                }
                self.screen = Screen::Title(id);
                self.season = None;
            }
            Action::Video(PlayerAction::Close) => {
                if let Some(video) = &mut self.video {
                    video.clear();
                }
                self.launching = None;
                self.quick_play = None;
                self.awaiting_play = None;
                self.set_fullscreen(ctx, false);
                self.send(Command::ChooseStream);
                self.send(Command::StopPlayback);
            }
            Action::Video(PlayerAction::TogglePip) => {
                self.toggle_mini_player(ctx, snap);
            }
            // Full screen steps back to the page; the page steps back home and the
            // video carries on in the mini player.
            Action::Video(PlayerAction::Back) => {
                if self.popped.is_some() {
                    self.end_pop_out(ctx);
                } else if self.fullscreen {
                    self.set_fullscreen(ctx, false);
                } else if self.launching.is_some() {
                    self.cancel_launch();
                    if self.back_stack.is_empty() {
                        self.go(Screen::Home);
                    } else {
                        self.go_back();
                    }
                } else {
                    self.go(Screen::Home);
                }
            }
            Action::Video(PlayerAction::ToggleFullscreen) => {
                self.set_fullscreen(ctx, !self.fullscreen);
            }
            Action::Video(PlayerAction::TogglePopOut) => self.toggle_pop_out(ctx),
            Action::Video(PlayerAction::SetSleepTimer(choice)) => {
                self.sleep = match choice {
                    player_view::SleepChoice::Off => sleep::SleepTimer::Off,
                    player_view::SleepChoice::Minutes(m) => {
                        sleep::SleepTimer::minutes(m, Instant::now())
                    }
                    player_view::SleepChoice::EndOfVideo => sleep::SleepTimer::EndOfVideo,
                };
            }
            Action::Video(PlayerAction::SetIntroMarker(intro)) => {
                if let Some(title) = playing_title_id(snap) {
                    self.send(Command::SetIntroMarker { title, intro });
                }
            }
            Action::Video(PlayerAction::SearchSubtitles) => {
                let query = subtitle_query_for(snap);
                self.send(Command::SearchSubtitles(query.clone()));
                self.subtitle_query = Some(query);
            }
            Action::Video(PlayerAction::SyncSubtitles) => {
                self.send(Command::SyncSubtitles);
            }
            Action::Video(PlayerAction::MakeSubtitles(output)) => {
                self.send(Command::MakeSubtitles(output));
            }
            Action::Video(PlayerAction::FindEpisode { season, episode }) => {
                let title = snap.detail.title.as_ref().filter(|t| {
                    snap.now_playing.as_ref().is_some_and(|(show, _)| {
                        snap.shows
                            .iter()
                            .any(|s| &s.id == show && s.title_id.as_ref() == Some(&t.id))
                    })
                });
                if let Some(title) = title {
                    self.send(Command::FindStreams(Box::new(
                        torrent::controller::StreamRequest {
                            title: title.clone(),
                            video_key: torrent::library::episode_key(season, episode),
                            auto_play: true,
                        },
                    )));
                }
            }
            Action::Video(PlayerAction::PlayEpisode(file_id)) => {
                if let Some((show, _)) = &snap.now_playing {
                    self.send(Command::Play {
                        show: show.clone(),
                        file_id,
                    });
                }
            }
            Action::Video(PlayerAction::SetLook { look, own }) => {
                let title = if own { playing_title_id(snap) } else { None };
                if own && title.is_none() {
                    return;
                }
                self.send(Command::SetLook { title, look });
            }
            Action::Video(PlayerAction::SetSubtitleStyle { style, own }) => {
                let title = if own { playing_title_id(snap) } else { None };
                if own && title.is_none() {
                    return;
                }
                self.send(Command::SetSubtitleStyle { title, style });
            }
            Action::Video(PlayerAction::NextEpisode) => {
                if let Some(title) = &snap.shuffling {
                    self.send(Command::Shuffle(title.clone()));
                } else if let Some((show, file_id)) = next_episode(snap) {
                    self.send(Command::Play { show, file_id });
                }
            }
            Action::Video(PlayerAction::Expand) => {
                if let Some((show, _)) = &snap.now_playing {
                    self.screen = Screen::Title(show.clone());
                } else if let Some((title, _)) = &snap.now_playing_direct {
                    self.screen = Screen::Detail(title.clone());
                } else if snap.now_playing_live.is_some() {
                    self.go(Screen::Tv);
                }
            }
            Action::Video(PlayerAction::PlayChannel(id)) => {
                if let Some(video) = &mut self.video {
                    video.clear();
                }
                self.send(Command::PlayChannel(id));
            }
            Action::Video(PlayerAction::OpenPhone) => self.send(Command::OpenPhoneLibrary),
            Action::Video(PlayerAction::DiscoverCastDevices) => {
                self.send(Command::DiscoverCastDevices);
            }
            Action::Video(PlayerAction::CastToDevice(udn)) => {
                self.send(Command::CastToDevice(udn));
            }
            Action::Video(PlayerAction::CastControl(action)) => {
                self.send(Command::CastControl(action));
            }
            Action::Video(PlayerAction::StopCast) => {
                self.send(Command::StopCast);
            }
            // The watch page opens its own episode panel; nothing reaches here.
            Action::Video(PlayerAction::ToggleEpisodePanel) => {}
            Action::Video(PlayerAction::SwitchSource) => {
                if let Screen::Title(id) = &self.screen {
                    let open_id = egui::Id::NULL.with(("watch-drawer-open", id));
                    let tab_id = egui::Id::NULL.with(("watch-drawer-tab", id));
                    ctx.data_mut(|d| {
                        d.insert_temp(open_id, true);
                        d.insert_temp(tab_id, watch_view::DrawerTab::Streams);
                    });
                }
            }
            Action::Play { show, file_id } => {
                if let Some(video) = &mut self.video {
                    video.clear();
                }
                if let Some(l) = launch_for_show(snap, &show, Some(file_id)) {
                    self.launching = Some(l);
                }
                // The page with the player opens once it starts.
                self.awaiting_play = Some(Instant::now());
                self.send(Command::Play { show, file_id });
            }
            Action::SetWatched {
                show,
                file_id,
                watched,
            } => self.send(Command::SetWatched {
                show,
                file_id,
                watched,
            }),
            Action::DeleteEpisode { show, file_id } => {
                self.send(Command::DeleteEpisode { show, file_id });
            }
            Action::ConfirmRemove(id) => self.confirm_remove = Some(id),
            Action::SetShowLookahead { show, lookahead } => {
                self.send(Command::SetShowLookahead { show, lookahead });
            }
            Action::Send(command) => {
                // A click that plays the best stream opens the video's page
                // once it starts, like picking one from the list does.
                if let Command::FindStreams(r) = &command
                    && r.auto_play
                {
                    if let Some(video) = &mut self.video {
                        video.clear();
                    }
                    self.awaiting_play = Some(Instant::now());
                    self.launching = Some(launch::Launch::new(&r.title, &r.video_key, snap));
                    self.go(Screen::Title(r.title.id.clone()));
                } else if matches!(command, Command::PlayChannel(_) | Command::StopPlayback)
                    && let Some(video) = &mut self.video
                {
                    video.clear();
                }
                self.send(command);
            }
            Action::OpenLibraryTitle(id) => self.open_library_title(snap, &id, None),
            Action::OpenEpisode { title, key } => {
                self.open_library_title(snap, &title, Some(key));
            }
            Action::PlayFile { title, key } => {
                if let Some(video) = &mut self.video {
                    video.clear();
                }
                self.awaiting_play = Some(Instant::now());
                self.go(Screen::Title(title.clone()));
                self.send(Command::PlayFile { title, key });
            }
            Action::Shuffle(id) => {
                if let Some(video) = &mut self.video {
                    video.clear();
                }
                self.send(Command::Shuffle(id.clone()));
                if let Some(download) = snap
                    .titles
                    .iter()
                    .find(|t| t.id == id)
                    .and_then(|t| t.download.clone())
                {
                    self.screen = Screen::Title(download);
                    self.season = None;
                }
            }
            Action::ResumeTitle(id) => {
                let Some(view) = snap.titles.iter().find(|t| t.id == id) else {
                    return;
                };
                let key = view.up_next.as_ref().map(|n| n.key.clone());
                if let Some(key) = key.clone().filter(|k| view.file_keys.contains(k)) {
                    self.apply(ctx, snap, Action::PlayFile { title: id, key });
                    return;
                }
                let local = key.as_deref().and_then(|key| {
                    let show = snap
                        .shows
                        .iter()
                        .find(|s| Some(&s.id) == view.download.as_ref())?;
                    show.episodes
                        .iter()
                        .find(|e| local_key_matches(e, key, show.episodes.len()))
                        .filter(|e| !e.deleted)
                        .map(|e| (show.id.clone(), e.file_id))
                });
                if let Some((show, file_id)) = local {
                    if let Some(video) = &mut self.video {
                        video.clear();
                    }
                    if let Some(l) = launch_for_show(snap, &show, Some(file_id)) {
                        self.launching = Some(l);
                    }
                    self.send(Command::Play {
                        show: show.clone(),
                        file_id,
                    });
                    self.screen = Screen::Title(show);
                    self.season = None;
                } else if let Some(key) = key {
                    // Straight to the player: the title's details load behind
                    // the launch screen, then it plays from disk if a copy is
                    // there and streams otherwise (see `take_pending_resume`).
                    let card = library::card_of(view);
                    let title = card.to_title();
                    if let Some(video) = &mut self.video {
                        video.clear();
                    }
                    self.launching = Some(launch::Launch::new(&title, &key, snap));
                    self.resume_pending = Some((id.clone(), key));
                    self.go(Screen::Title(id));
                    self.awaiting_play = Some(Instant::now());
                    self.send(Command::OpenTitle(Box::new(card)));
                } else {
                    self.open_library_title(snap, &id, None);
                }
            }
            Action::QuickPlay(card) => {
                if let Some(video) = &mut self.video {
                    video.clear();
                }
                let title = card.to_title();
                let series = title.kind == torrent::library::TitleKind::Series;
                let known_next = snap
                    .titles
                    .iter()
                    .find(|t| t.id == title.id)
                    .and_then(|t| t.up_next.as_ref())
                    .map(|n| n.key.clone());
                let key = known_next.clone().unwrap_or_else(|| {
                    if series {
                        torrent::library::episode_key(1, 1)
                    } else {
                        torrent::library::MOVIE_KEY.to_owned()
                    }
                });
                self.launching = Some(launch::Launch::new(&title, &key, snap));
                self.go(Screen::Title(title.id.clone()));
                // Look for streams now, while the details load alongside: a new
                // series almost always starts at S01E01, and is checked (and
                // corrected) once its episode list arrives.
                if series && known_next.is_none() {
                    self.quick_play = Some(card.id.clone());
                }
                self.send(Command::OpenTitle(card));
                self.awaiting_play = Some(Instant::now());
                self.send(Command::FindStreams(Box::new(
                    torrent::controller::StreamRequest {
                        title,
                        video_key: key,
                        auto_play: true,
                    },
                )));
            }
            Action::OpenSettings(query) => {
                settings::search_for(ctx, &query);
                self.go(Screen::Settings);
            }
            Action::OpenGenre(name) => {
                self.go(Screen::Genre(name.clone()));
                self.send(Command::OpenGenre(name));
            }
            Action::OpenTitle(card) => {
                self.screen = Screen::Detail(card.id.clone());
                self.send(Command::PrewarmTitle(card.clone()));
                self.send(Command::OpenTitle(card));
            }
            Action::SearchTitles(query) => {
                self.title_search.query.clone_from(&query);
                self.go(Screen::Search);
                self.send(Command::SearchTitles(query));
            }
            Action::PlayStream { request, candidate } => {
                if let Some(video) = &mut self.video {
                    video.clear();
                }
                self.awaiting_play = Some(Instant::now());
                self.launching = Some(launch::Launch::new(
                    &request.title,
                    &request.video_key,
                    snap,
                ));
                self.go(Screen::Title(request.title.id.clone()));
                self.send(Command::PlayStream { request, candidate });
            }
            Action::UpdateSettings(settings) => self.send(Command::UpdateSettings(settings)),
            Action::ToggleAppearance => self.toggle_appearance(snap),
            Action::Go(screen) => self.go(screen),
            Action::RefreshNetworkInterfaces => self.send(Command::RefreshNetworkInterfaces),
            Action::CheckIpLeak => self.send(Command::CheckIpLeak),
            Action::RetryLaunch => self.retry_launch(snap),
            Action::ClearLaunch => {
                self.launching = None;
                self.quick_play = None;
            }
        }
    }

    /// Opens a library title on its download's page when that is loaded, else on
    /// its title page (where streams are found), focused on `key` when given.
    /// Once the page of a title Resume was pressed for has loaded, how to play
    /// it: from disk when a torrent or file holds it, else the best stream.
    fn take_pending_resume(&mut self, snap: &Snapshot) -> Option<Action> {
        let (id, key) = self.resume_pending.as_ref()?;
        if !matches!(&self.screen, Screen::Title(open) | Screen::Detail(open) if open == id) {
            // The viewer went elsewhere meanwhile: don't start anything.
            self.resume_pending = None;
            return None;
        }
        let detail = &snap.detail;
        if detail.id != *id || detail.loading {
            return None;
        }
        let action = if let Some(video) = detail.local.iter().find(|v| &v.key == key) {
            if video.file {
                Action::PlayFile {
                    title: id.clone(),
                    key: key.clone(),
                }
            } else {
                Action::Play {
                    show: video.show.clone(),
                    file_id: video.file_id,
                }
            }
        } else {
            let title = detail.title.clone()?;
            Action::Send(Command::FindStreams(Box::new(
                torrent::controller::StreamRequest {
                    title,
                    video_key: key.clone(),
                    auto_play: true,
                },
            )))
        };
        self.resume_pending = None;
        Some(action)
    }

    fn open_library_title(&mut self, snap: &Snapshot, id: &str, key: Option<String>) {
        let Some(view) = snap.titles.iter().find(|t| t.id == id) else {
            return;
        };
        self.detail_focus = key.map(|k| (id.to_owned(), k));
        self.screen = Screen::Detail(id.to_owned());
        self.send(Command::OpenTitle(Box::new(library::card_of(view))));
    }

    /// Opens a download: on its title's page, like every title, unless it is
    /// playing (its page holds the player) or matches no title.
    fn open_show(&mut self, snap: &Snapshot, id: &str) {
        let playing = snap
            .now_playing
            .as_ref()
            .is_some_and(|(show, _)| show == id);
        let title = snap
            .shows
            .iter()
            .find(|s| s.id == id)
            .and_then(|s| s.title_id.as_deref())
            .filter(|t| snap.titles.iter().any(|v| &v.id == t));
        match title {
            Some(title) if !playing => {
                let title = title.to_owned();
                self.open_library_title(snap, &title, None);
            }
            _ => {
                self.screen = Screen::Title(id.to_owned());
                self.season = None;
            }
        }
    }

    fn add_link(&mut self, link: &str) {
        let link = link.trim().to_owned();
        if !link.is_empty() {
            self.send(Command::Add(link));
            self.add_open = false;
            self.screen = Screen::Home;
        }
    }

    fn add_dropped_files(&mut self, ctx: &egui::Context) {
        for file in ctx.input(|i| i.raw.dropped_files.clone()) {
            let path = file.path();
            if path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("torrent"))
            {
                self.add_link(&path.to_string_lossy());
            } else {
                self.toast = Some((
                    format!("{} is not a .torrent file", path.display()),
                    Instant::now(),
                ));
            }
        }
    }

    fn go(&mut self, screen: Screen) {
        if self.screen == Screen::Search
            && !matches!(
                screen,
                Screen::Search | Screen::Detail(_) | Screen::Title(_)
            )
        {
            self.send(Command::ClearPrewarms);
        }
        if self.screen != screen {
            self.back_stack.push(self.screen.clone());
            if self.back_stack.len() > 32 {
                self.back_stack.remove(0);
            }
            self.forward_stack.clear();
        }
        self.enter_screen(screen);
    }

    fn go_back(&mut self) {
        if let Some(prev) = self.back_stack.pop() {
            self.forward_stack.push(self.screen.clone());
            self.enter_screen(prev);
        }
    }

    fn go_forward(&mut self) {
        if let Some(next) = self.forward_stack.pop() {
            self.back_stack.push(self.screen.clone());
            self.enter_screen(next);
        }
    }

    fn enter_screen(&mut self, screen: Screen) {
        if matches!(screen, Screen::Home | Screen::Series | Screen::Movies) {
            // Home's browse rows; loaded once, so this is cheap when they are.
            self.send(Command::LoadDiscover);
        } else if screen == Screen::Tv {
            self.send(Command::LoadIptv { refresh: false });
        }
        // Settings edits a copy that is sent on every change, and dropped on leaving.
        self.settings_draft =
            (screen == Screen::Settings).then(|| (*self.snapshot.borrow().settings).clone());
        self.screen = screen;
    }

    fn sidebar(
        &mut self,
        ui: &mut egui::Ui,
        snap: &Snapshot,
        show_mini_dock: bool,
        mini_dock: &mut Option<Rect>,
    ) {
        ui.vertical(|ui| {
            ui.add_space(4.0);
            // Brand row
            ui.horizontal(|ui| {
                let logo = self.logo.get_or_insert_with(|| {
                    ui.ctx().load_texture(
                        "sajilo-logo",
                        egui::ColorImage::from_rgba_unmultiplied(
                            [96, 96],
                            &crate::app_icon::rgba(96, 0.0),
                        ),
                        egui::TextureOptions::LINEAR,
                    )
                });
                let (tile, tile_response) =
                    ui.allocate_exact_size(vec2(28.0, 28.0), egui::Sense::click());
                egui::Image::new((logo.id(), tile.size())).paint_at(ui, tile);
                ui.add_space(6.0);
                let word = ui.add(
                    egui::Label::new(
                        RichText::new("Sajilo")
                            .size(20.0)
                            .strong()
                            .color(theme::text()),
                    )
                    .sense(egui::Sense::click()),
                );
                if tile_response
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                    || word
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                {
                    self.go(Screen::Home);
                }
            });

            ui.add_space(16.0);

            // Sidebar Search Input (⌘K or /)
            let search_id = ui.make_persistent_id("title-search");
            let typing = ui.ctx().memory(|m| m.focused().is_some());
            let from_menu = ui.ctx().data_mut(|d| {
                d.remove_temp::<bool>(egui::Id::NULL.with(FOCUS_SEARCH))
                    .unwrap_or(false)
            });
            let cmd_k = from_menu || ui.input(|i| i.modifiers.command && i.key_pressed(Key::K));
            if cmd_k || (!typing && ui.input(|i| i.key_pressed(Key::Slash))) {
                ui.ctx().memory_mut(|m| m.request_focus(search_id));
            }
            let focused = ui.ctx().memory(|m| m.has_focus(search_id));
            let stroke = if focused {
                egui::Stroke::new(1.0, ACCENT)
            } else {
                egui::Stroke::new(1.0, theme::border())
            };
            egui::Frame::new()
                .fill(theme::surface())
                .stroke(stroke)
                .corner_radius(8)
                .inner_margin(vec2(10.0, 4.0))
                .show(ui, |ui| {
                    ui.set_height(26.0);
                    ui.horizontal_centered(|ui| {
                        ui.label(RichText::new(icons::icon(Icon::Search)).size(13.5).color(
                            if focused {
                                theme::text()
                            } else {
                                theme::muted()
                            },
                        ));
                        let search = ui.add(
                            TextEdit::singleline(&mut self.title_search.query)
                                .id(search_id)
                                .frame(Frame::NONE)
                                .align(Align2::LEFT_CENTER)
                                .hint_text(RichText::new("Search").size(13.0).color(theme::muted()))
                                .font(egui::FontId::proportional(13.0))
                                .desired_width(
                                    (ui.available_width()
                                        - if cfg!(target_os = "macos") {
                                            34.0
                                        } else {
                                            48.0
                                        })
                                    .max(60.0),
                                ),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if self.title_search.query.is_empty() {
                                egui::Frame::new()
                                    .fill(theme::surface_highest())
                                    .corner_radius(4)
                                    .inner_margin(vec2(5.0, 2.0))
                                    .show(ui, |ui| {
                                        ui.label(
                                            RichText::new(shortcut_search_chip())
                                                .size(10.5)
                                                .monospace()
                                                .color(theme::muted()),
                                        );
                                    });
                            } else if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(icons::icon(Icon::X))
                                            .size(12.0)
                                            .color(theme::muted()),
                                    )
                                    .frame(false),
                                )
                                .on_hover_text("Clear search (Esc)")
                                .pipe_name("Clear search (Esc)")
                                .clicked()
                            {
                                self.title_search.query.clear();
                            }
                        });
                        if search.changed() {
                            self.title_search.typed();
                            if !self.title_search.query.trim().is_empty() {
                                self.screen = Screen::Search;
                            }
                        }
                        let entered =
                            search.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        if entered && !self.title_search.query.trim().is_empty() {
                            self.screen = Screen::Search;
                        }
                        if let Some(query) = self.title_search.due(entered) {
                            self.send(Command::SearchTitles(query));
                        } else if self.title_search.waiting() {
                            ui.ctx()
                                .request_repaint_after(std::time::Duration::from_millis(100));
                        }
                        if search.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                            self.title_search.query.clear();
                            search.surrender_focus();
                        }
                    });
                });

            ui.add_space(16.0);

            // Main Nav Links
            for (icon, label, screen) in [
                (Icon::House, "Home", Screen::Home),
                (Icon::Tv, "Series", Screen::Series),
                (Icon::Film, "Movies", Screen::Movies),
                (Icon::Radio, "Live TV", Screen::Tv),
                (Icon::Library, "Library", Screen::Library),
                (Icon::Download, "Downloads", Screen::Downloads),
            ] {
                let active = self.screen == screen
                    || (screen == Screen::Home && matches!(self.screen, Screen::Title(_)));
                if sidebar_nav_item(ui, icon, label, None, active).clicked() {
                    self.go(screen);
                }
            }

            ui.add_space(14.0);
            ui.separator();
            ui.add_space(10.0);

            ui.label(
                RichText::new("COLLECTIONS")
                    .size(11.0)
                    .strong()
                    .color(theme::muted()),
            );
            ui.add_space(6.0);
            let watchlist_count = snap.titles.iter().filter(|t| t.watchlist).count();
            let fav_count = snap.titles.iter().filter(|t| t.favorite).count();
            let follow_count = snap.titles.iter().filter(|t| t.follow).count();
            let upcoming_count = snap.upcoming.iter().filter(|u| !u.watched).count();
            for (icon, label, count, screen) in [
                (Icon::Star, "Watchlist", watchlist_count, Screen::Watchlist),
                (Icon::Heart, "Favorites", fav_count, Screen::Favorites),
                (Icon::Bell, "Following", follow_count, Screen::Following),
                (Icon::Calendar, "Calendar", upcoming_count, Screen::Calendar),
                (
                    Icon::Users,
                    "Watch together",
                    snap.home.connected(),
                    Screen::Together,
                ),
            ] {
                let active = self.screen == screen;
                if sidebar_nav_item(ui, icon, label, Some(count), active).clicked() {
                    self.go(screen);
                }
            }

            // Bottom area: optional Mini-Player Dock + Profile Switcher + Settings
            ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let active_profile = snap.active_profile.clone();
                    if profiles::top_button(ui, &active_profile, snap.private_session).clicked() {
                        self.profiles.open();
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        // ⌘, (Ctrl , elsewhere) opens Settings, as in most apps.
                        let shortcut =
                            ui.input(|i| i.modifiers.command && i.key_pressed(Key::Comma));
                        if self.settings_button(ui).clicked() || shortcut {
                            self.go(Screen::Settings);
                        }
                        ui.add_space(4.0);
                        self.phone_button(ui, snap);
                    });
                });
                ui.add_space(8.0);
                ui.separator();
                if show_mini_dock {
                    ui.add_space(8.0);
                    let w = ui.available_width();
                    let h = w * 9.0 / 16.0;
                    let (rect, _) = ui.allocate_exact_size(vec2(w, h), egui::Sense::hover());
                    *mini_dock = Some(rect);
                }
            });
        });
    }

    /// Sun/moon button at the top right: flips between the dark and light looks.
    fn appearance_toggle(&mut self, ui: &mut egui::Ui, snap: &Snapshot) {
        let light = snap.settings.light_theme;
        let (icon, tip) = if light {
            (Icon::Moon, "Switch to dark")
        } else {
            (Icon::Sun, "Switch to light")
        };
        let clicked = ui
            .add(
                egui::Button::new(
                    RichText::new(icons::icon(icon))
                        .size(16.0)
                        .color(theme::text()),
                )
                .fill(theme::surface())
                .stroke(egui::Stroke::new(1.0, theme::border()))
                .corner_radius(8)
                .min_size(vec2(32.0, 32.0)),
            )
            .on_hover_text(tip)
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked();
        if clicked {
            self.toggle_appearance(snap);
        }
    }

    /// Saves the other look; the theme follows on the next frame.
    fn toggle_appearance(&mut self, snap: &Snapshot) {
        let mut settings = Settings::clone(&snap.settings);
        settings.light_theme = !settings.light_theme;
        if let Some(draft) = &mut self.settings_draft {
            draft.light_theme = settings.light_theme;
        }
        self.send(Command::UpdateSettings(settings));
    }

    fn toolbar(&mut self, ui: &mut egui::Ui, snap: &Snapshot, player_page: bool) {
        ui.horizontal_centered(|ui| {
            ui.add_space(16.0);
            let can_back = !self.back_stack.is_empty();
            let can_fwd = !self.forward_stack.is_empty();
            ui.spacing_mut().item_spacing.x = 4.0;
            if nav_button(ui, Icon::ChevronLeft, can_back, "Back") {
                self.go_back();
            }
            if nav_button(ui, Icon::ChevronRight, can_fwd, "Forward") {
                self.go_forward();
            }
            // The player page hides the sidebar: give it a way home.
            if player_page && nav_button(ui, Icon::House, true, "Home") {
                self.go(Screen::Home);
            }
            ui.spacing_mut().item_spacing.x = 8.0;
            // Pages with their own big heading don't repeat it up here.
            let own_heading = matches!(
                self.screen,
                Screen::Library
                    | Screen::Watchlist
                    | Screen::Favorites
                    | Screen::Following
                    | Screen::Calendar
                    | Screen::Search
            );
            if !own_heading {
                ui.add_space(6.0);
                let (bar, _) = ui.allocate_exact_size(vec2(1.0, 18.0), egui::Sense::hover());
                ui.painter().rect_filled(bar, 0, theme::border());
                ui.add_space(6.0);
            }
            match &self.screen {
                Screen::Detail(_) => {
                    if let Some(t) = snap.detail.title.as_ref() {
                        let (kind_label, kind_screen) = match t.kind {
                            torrent::library::TitleKind::Series => ("Series", Screen::Series),
                            torrent::library::TitleKind::Movie => ("Movies", Screen::Movies),
                        };
                        if Self::breadcrumb_link(ui, kind_label).clicked() {
                            self.go(kind_screen);
                        }
                        ui.label(RichText::new("/").size(15.0).color(theme::muted()));
                        ui.label(
                            RichText::new(&t.name)
                                .size(16.0)
                                .strong()
                                .color(theme::text()),
                        );
                    } else {
                        ui.label(
                            RichText::new("Title")
                                .size(18.0)
                                .strong()
                                .color(theme::text()),
                        );
                    }
                }
                Screen::Title(id) => {
                    let temp_show =
                        snap.shows
                            .iter()
                            .find(|s| &s.id == id)
                            .cloned()
                            .or_else(|| {
                                self.launching
                                    .as_ref()
                                    .map(|l| launching_show_view(l, snap))
                            });
                    if let Some(s) = temp_show.as_ref() {
                        let (kind_label, kind_screen) = if s.is_series {
                            ("Series", Screen::Series)
                        } else {
                            ("Movies", Screen::Movies)
                        };
                        if Self::breadcrumb_link(ui, kind_label).clicked() {
                            self.go(kind_screen);
                        }
                        ui.label(RichText::new("/").size(15.0).color(theme::muted()));
                        let playing_ep = s.episodes.iter().find(|e| e.playing);
                        let title_target = s.title_id.clone();
                        let title_card = title_target.as_deref().and_then(|tid| {
                            snap.titles
                                .iter()
                                .find(|t| t.id == tid)
                                .map(library::card_of)
                        });
                        if s.is_series
                            && let Some(ep) = playing_ep
                        {
                            if let Some(tid) = title_target {
                                if Self::breadcrumb_link(ui, &s.title).clicked() {
                                    if let Some(card) = title_card {
                                        self.send(Command::OpenTitle(Box::new(card)));
                                    }
                                    self.go(Screen::Detail(tid));
                                }
                            } else {
                                ui.label(RichText::new(&s.title).size(15.0).color(theme::muted()));
                            }
                            ui.label(RichText::new("/").size(15.0).color(theme::muted()));
                            let ep_name = ep.title.as_deref().unwrap_or(&ep.file_name);
                            ui.label(
                                RichText::new(format!("{} · {ep_name}", ep.label))
                                    .size(16.0)
                                    .strong()
                                    .color(theme::text()),
                            );
                        } else {
                            ui.label(
                                RichText::new(&s.title)
                                    .size(16.0)
                                    .strong()
                                    .color(theme::text()),
                            );
                        }
                    } else {
                        ui.label(
                            RichText::new("Playing")
                                .size(18.0)
                                .strong()
                                .color(theme::text()),
                        );
                    }
                }
                other => {
                    let label = match other {
                        Screen::Home => "Home",
                        Screen::Series => "Series",
                        Screen::Movies => "Movies",
                        Screen::Downloads => "Downloads",
                        Screen::Watchlist => "Watchlist",
                        Screen::Favorites => "Favorites",
                        Screen::Following => "Following",
                        Screen::Calendar => "Calendar",
                        Screen::Tv => "Live TV",
                        Screen::Library => "Library",
                        Screen::Search => "Search",
                        Screen::Settings => "Settings",
                        Screen::Genre(_) => "Genre",
                        Screen::Together => "Watch together",
                        Screen::Detail(_) | Screen::Title(_) => "",
                    };
                    if !own_heading {
                        ui.label(
                            RichText::new(label)
                                .size(16.0)
                                .family(theme::semibold())
                                .color(theme::text()),
                        );
                    }
                }
            }
            // The page's own numbers, leaving the right-hand buttons their room.
            theme::bar_stats(ui, 380.0);
            if self.screen == Screen::Tv && !snap.tv.channels.is_empty() {
                ui.add_space(10.0);
                let total = snap.tv.channels.len();
                let shown: usize = ui
                    .data_mut(|d| d.get_temp(egui::Id::NULL.with("tv-filtered-count")))
                    .unwrap_or(total);
                let count_text = if shown == total {
                    format!("{total} channels")
                } else {
                    format!("{shown} of {total} channels")
                };
                ui.label(RichText::new(count_text).size(13.0).color(theme::muted()));
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(MARGIN);
                if !player_page {
                    self.appearance_toggle(ui, snap);
                }
                if player_page
                    && let Screen::Title(id) = &self.screen
                    && let Some(show) =
                        snap.shows
                            .iter()
                            .find(|s| &s.id == id)
                            .cloned()
                            .or_else(|| {
                                self.launching
                                    .as_ref()
                                    .map(|l| launching_show_view(l, snap))
                            })
                {
                    let open_id = egui::Id::NULL.with(("watch-drawer-open", &show.id));
                    let tab_id = egui::Id::NULL.with(("watch-drawer-tab", &show.id));
                    let open: bool = ui
                        .data_mut(|d| d.get_temp(open_id))
                        .unwrap_or(show.is_series);
                    let tab: watch_view::DrawerTab =
                        ui.data_mut(|d| d.get_temp(tab_id)).unwrap_or_default();
                    let top_bar_btn = |label: String, active: bool| {
                        egui::Button::new(RichText::new(label).size(13.0).color(if active {
                            theme::text()
                        } else {
                            theme::muted()
                        }))
                        .fill(if active {
                            theme::surface_highest()
                        } else {
                            theme::surface()
                        })
                        .stroke(egui::Stroke::new(
                            1.0,
                            if active {
                                theme::text().gamma_multiply(0.18)
                            } else {
                                theme::border()
                            },
                        ))
                        .corner_radius(8)
                        .min_size(vec2(0.0, 30.0))
                    };
                    if show.is_series {
                        let ep_active = open && tab == watch_view::DrawerTab::Episodes;
                        let btn =
                            top_bar_btn(icons::with_label(Icon::PanelRight, "Episodes"), ep_active);
                        if ui
                            .add(btn)
                            .on_hover_text("Toggle episode drawer")
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            ui.data_mut(|d| {
                                if ep_active {
                                    d.insert_temp(open_id, false);
                                } else {
                                    d.insert_temp(open_id, true);
                                    d.insert_temp(tab_id, watch_view::DrawerTab::Episodes);
                                }
                            });
                        }
                        ui.add_space(8.0);
                    }
                    if let Some(q) = show.quality.as_deref() {
                        let streams_active = open && tab == watch_view::DrawerTab::Streams;
                        let q_btn = top_bar_btn(q.to_owned(), streams_active);
                        let resp = ui
                            .add(q_btn)
                            .on_hover_text("Click to switch stream or quality")
                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                        if resp.clicked() && show.title_id.is_some() {
                            ui.data_mut(|d| {
                                if streams_active {
                                    if show.is_series {
                                        d.insert_temp(tab_id, watch_view::DrawerTab::Episodes);
                                    } else {
                                        d.insert_temp(open_id, false);
                                    }
                                } else {
                                    d.insert_temp(open_id, true);
                                    d.insert_temp(tab_id, watch_view::DrawerTab::Streams);
                                }
                            });
                        }
                    }
                    return;
                }
                if theme::Btn::new(
                    &icons::with_label(Icon::Plus, "Add Media"),
                    theme::Kind::Primary,
                )
                .size(theme::Size::Small)
                .show(ui)
                .on_hover_text("Add a magnet link, torrent URL or .torrent file")
                .clicked()
                {
                    self.add_open = true;
                }
                ui.add_space(8.0);
                let offline_on = snap.settings.offline_mode;
                if theme::pill(
                    ui,
                    &icons::with_label(Icon::HardDrive, "Offline"),
                    offline_on,
                )
                .on_hover_text("Travel / Offline Mode: show only titles ready on this device.")
                .clicked()
                {
                    self.send(Command::SetOfflineMode(!offline_on));
                }
            });
        });
    }

    fn breadcrumb_link(ui: &mut egui::Ui, text: &str) -> egui::Response {
        let id = ui.scope_id().with(("breadcrumb", text));
        let prev_hover: bool = ui.data(|d| d.get_temp(id)).unwrap_or(false);
        let resp = ui
            .add(
                egui::Label::new(RichText::new(text).size(15.0).color(if prev_hover {
                    theme::text()
                } else {
                    theme::muted()
                }))
                .sense(egui::Sense::click()),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        ui.data_mut(|d| d.insert_temp(id, resp.hovered()));
        resp
    }

    fn status_bar(
        ui: &mut egui::Ui,
        snap: &Snapshot,
        player_show: Option<&torrent::controller::ShowView>,
    ) {
        ui.horizontal_centered(|ui| {
            ui.add_space(20.0);
            if let Some(ls) = snap.loading_state.as_ref().filter(|s| {
                !matches!(s.phase, torrent::controller::LoadingPhase::Ready)
                    || player_show.is_none()
            }) {
                let left = format!(
                    "Streaming · {} peers · {:.1} MiB/s",
                    ls.peers, ls.speed_mbps
                );
                ui.label(RichText::new(left).size(12.0).color(theme::muted()));

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add_space(20.0);
                    let right = format!("Buffer: {:.0}% · {:.0}s", ls.buffer_pct, ls.elapsed_secs);
                    ui.label(RichText::new(right).size(12.0).color(theme::muted()));
                });
                return;
            }
            if let Some(show) = player_show {
                let ep = show.episodes.iter().find(|e| e.playing);
                let ready = ep.is_some_and(|e| e.size > 0 && e.downloaded >= e.size);
                let left = if ready {
                    "Direct Play · Local Cache".to_owned()
                } else {
                    format!(
                        "Streaming · {} peers · {:.1} MiB/s",
                        show.peers, show.down_mibps
                    )
                };
                ui.label(RichText::new(left).size(12.0).color(theme::muted()));

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add_space(20.0);
                    let pct = ep.map_or(100.0, |e| {
                        if e.size == 0 {
                            100.0
                        } else {
                            #[expect(clippy::cast_precision_loss, reason = "percentage display")]
                            let p = (e.downloaded as f64 / e.size as f64 * 100.0).clamp(0.0, 100.0);
                            p
                        }
                    });
                    let right = format!("Buffer: {pct:.0}% · {} seeders", show.seeders);
                    ui.label(RichText::new(right).size(12.0).color(theme::muted()));
                });
                return;
            }
            let total_bytes: u64 = snap.titles.iter().map(|t| t.bytes_on_disk).sum();
            let left = format!(
                "Library: {} titles · {} cached locally",
                snap.titles.len(),
                theme::format_bytes(total_bytes)
            );
            ui.label(RichText::new(left).size(12.0).color(theme::muted()));

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(20.0);
                let right = if snap.settings.offline_mode || snap.auto_offline {
                    "Offline Mode · Local Files"
                } else if torrent::metadata::tmdb_key(&snap.settings.tmdb_api_key).is_some() {
                    "TMDB Synced · Direct Play Ready"
                } else {
                    "Add-on Metadata · Direct Play Ready"
                };
                ui.label(RichText::new(right).size(12.0).color(theme::muted()));
            });
        });
    }

    /// The phone button: a QR code that opens the whole library on any phone
    /// on this Wi-Fi.
    fn phone_button(&mut self, ui: &mut egui::Ui, snap: &Snapshot) {
        let (rect, response) = ui.allocate_exact_size(vec2(34.0, 34.0), egui::Sense::click());
        let hover =
            ui.ctx()
                .animate_bool_with_time(response.id, response.hovered(), theme::HOVER_SECS);
        ui.painter().rect_filled(
            rect,
            8,
            theme::surface().lerp_to_gamma(theme::border(), hover),
        );
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            icons::icon(Icon::Smartphone),
            egui::FontId::proportional(17.0),
            theme::text(),
        );
        let home = &snap.home;
        let on_now = home.connected();
        let knocking = home.knocks.len();
        if on_now > 0 || knocking > 0 {
            // How many devices are on now, as a badge in the corner.
            let badge =
                egui::Rect::from_center_size(rect.right_top() + vec2(-3.0, 3.0), vec2(15.0, 15.0));
            ui.painter()
                .circle_filled(badge.center(), 7.5, theme::ACCENT);
            ui.painter().text(
                badge.center(),
                Align2::CENTER_CENTER,
                if knocking > 0 {
                    "!".to_owned()
                } else {
                    on_now.min(9).to_string()
                },
                egui::FontId::proportional(10.0),
                egui::Color32::WHITE,
            );
        }
        let hover_text = match (home.watching(), on_now) {
            _ if knocking > 0 => "A device is asking to join".to_owned(),
            _ if !home.enabled => "Watch on phones and TVs (off)".to_owned(),
            (0, 0) => "Watch on phones and TVs".to_owned(),
            (0, n) => format!("{n} on now"),
            (w, n) => format!("{w} watching · {n} on now"),
        };
        let response = response
            .on_hover_text(hover_text)
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if response.clicked() && home.enabled {
            self.send(Command::OpenPhoneLibrary);
        }
        let mut open_settings = false;
        let mut sends = Vec::new();
        egui::Popup::menu(&response)
            .align(egui::RectAlign::TOP_START)
            .gap(8.0)
            .width(340.0)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                ui.set_width(340.0);
                open_settings = home_sharing_card(ui, snap, &mut sends);
            });
        for command in sends {
            self.send(command);
        }
        if open_settings {
            self.go(Screen::Together);
        }
    }

    /// A round gear button, lit while the Settings page is open.
    fn settings_button(&self, ui: &mut egui::Ui) -> egui::Response {
        let (rect, response) = ui.allocate_exact_size(vec2(34.0, 34.0), egui::Sense::click());
        let active = self.screen == Screen::Settings;
        let hover =
            ui.ctx()
                .animate_bool_with_time(response.id, response.hovered(), theme::HOVER_SECS);
        let fill = if active {
            ACCENT.gamma_multiply(0.22)
        } else {
            theme::surface().lerp_to_gamma(theme::border(), hover)
        };
        ui.painter().rect_filled(rect, 8, fill);
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            icons::icon(Icon::Settings),
            egui::FontId::proportional(17.0),
            if active { ACCENT } else { theme::text() },
        );
        response
            .on_hover_text("Settings")
            .on_hover_cursor(egui::CursorIcon::PointingHand)
    }

    fn empty_state(&mut self, ui: &mut egui::Ui, snap: &Snapshot) {
        ui.add_space((ui.available_height() * 0.25).max(40.0));
        ui.vertical_centered(|ui| {
            if !snap.ready {
                ui.spinner();
                ui.label(RichText::new("Starting…").color(theme::muted()));
                return;
            }
            ui.label(icons::sized(Icon::Clapperboard, 64.0).color(ACCENT));
            ui.add_space(8.0);
            ui.label(RichText::new("Your library is empty").size(28.0).strong());
            ui.label(
                RichText::new(
                    "Add a magnet link or a .torrent file, or drop one onto this window.",
                )
                .size(15.0)
                .color(theme::muted()),
            );
            ui.add_space(16.0);
            for name in &snap.adding {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(format!("Adding {name}…"));
                });
            }
            ui.horizontal(|ui| {
                ui.add_space((ui.available_width() - 330.0).max(0.0) / 2.0);
                if theme::primary_button(ui, &icons::with_label(Icon::Plus, "Add a title"))
                    .clicked()
                {
                    self.add_open = true;
                }
                if theme::secondary_button(ui, "Search titles").clicked() {
                    self.go(Screen::Search);
                }
            });
        });
    }

    fn add_dialog(&mut self, ctx: &egui::Context) {
        if !self.add_open {
            return;
        }
        let mut close = false;
        let mut submit = None;
        let frame = Frame::new()
            .fill(theme::surface())
            .corner_radius(20)
            .stroke(egui::Stroke::new(1.0, theme::wash(14)))
            .inner_margin(28.0)
            .shadow(egui::Shadow {
                offset: [0, 18],
                blur: 48,
                spread: 0,
                color: Color32::from_black_alpha(140),
            });
        let modal = egui::Modal::new(egui::Id::NULL.with("sajilo-add"))
            .frame(frame)
            .backdrop_color(Color32::from_black_alpha(170))
            .show(ctx, |ui| {
                ui.set_width(500.0);
                // Header: icon, title and subtitle, close button.
                ui.horizontal(|ui| {
                    let (badge, _) = ui.allocate_exact_size(vec2(44.0, 44.0), egui::Sense::hover());
                    ui.painter()
                        .rect_filled(badge, 12, ACCENT.gamma_multiply(0.16));
                    ui.painter().text(
                        badge.center(),
                        Align2::CENTER_CENTER,
                        icons::icon(Icon::Link),
                        egui::FontId::proportional(20.0),
                        ACCENT,
                    );
                    ui.add_space(4.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(RichText::new("Add a title").size(19.0).strong());
                        ui.label(
                            RichText::new("From a magnet link, a torrent URL or a .torrent file")
                                .size(13.0)
                                .color(theme::muted()),
                        );
                    });
                    ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                        if ui
                            .add(
                                egui::Button::new(
                                    icons::sized(Icon::X, 16.0).color(theme::muted()),
                                )
                                .frame(false),
                            )
                            .on_hover_text("Close (Esc)")
                            .pipe_name("Close")
                            .clicked()
                        {
                            close = true;
                        }
                    });
                });
                ui.add_space(22.0);

                // Link field with an icon, highlighted while focused.
                let link = self.link.trim().to_owned();
                let looks_valid = link.is_empty()
                    || link.starts_with("magnet:")
                    || link.starts_with("http://")
                    || link.starts_with("https://")
                    || link.to_ascii_lowercase().ends_with(".torrent");
                let field_id = egui::Id::NULL.with("sajilo-add-field");
                let focused = ui.memory(|m| m.has_focus(field_id));
                let border = if !looks_valid {
                    theme::error()
                } else if focused {
                    ACCENT.gamma_multiply(0.8)
                } else {
                    theme::wash(18)
                };
                let mut entered = false;
                Frame::new()
                    .fill(theme::sunken())
                    .corner_radius(12)
                    .stroke(egui::Stroke::new(1.0, border))
                    .inner_margin(egui::Margin::symmetric(14, 0))
                    .show(ui, |ui| {
                        ui.allocate_ui_with_layout(
                            vec2(ui.available_width(), 48.0),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.label(icons::sized(Icon::Link2, 16.0).color(theme::muted()));
                                let field = ui.add(
                                    TextEdit::singleline(&mut self.link)
                                        .id(field_id)
                                        .hint_text("magnet:?xt=urn:btih:…")
                                        .frame(Frame::NONE)
                                        .font(egui::FontId::proportional(15.0))
                                        .desired_width(f32::INFINITY)
                                        // The field fills the row's height; keep the
                                        // text in its middle, level with the icon.
                                        .min_size(vec2(0.0, 48.0))
                                        .align(egui::Align2::LEFT_CENTER)
                                        .margin(vec2(6.0, 0.0)),
                                );
                                field.request_focus();
                                entered =
                                    field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                            },
                        );
                    });
                ui.add_space(6.0);
                let hint = if looks_valid {
                    RichText::new(shortcut_paste_hint())
                        .size(12.0)
                        .color(theme::muted())
                } else {
                    RichText::new("That doesn't look like a magnet link or a torrent URL.")
                        .size(12.0)
                        .color(theme::error())
                };
                ui.label(hint);
                ui.add_space(18.0);

                // "or" divider.
                ui.horizontal(|ui| {
                    let rule = |ui: &mut egui::Ui| {
                        let (rect, _) = ui.allocate_exact_size(
                            vec2((ui.available_width() - 30.0).max(0.0) / 2.0, 12.0),
                            egui::Sense::hover(),
                        );
                        ui.painter().hline(
                            rect.x_range(),
                            rect.center().y,
                            egui::Stroke::new(1.0, theme::wash(16)),
                        );
                    };
                    rule(ui);
                    ui.label(RichText::new("or").size(12.0).color(theme::muted()));
                    rule(ui);
                });
                ui.add_space(14.0);

                // File drop zone: click to choose, or drop anywhere on the window.
                let (zone, response) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 92.0), egui::Sense::click());
                let hovering_file = ctx.input(|i| !i.raw.hovered_files.is_empty());
                let hot = ui.ctx().animate_bool_with_time(
                    response.id,
                    response.hovered() || hovering_file,
                    theme::HOVER_SECS,
                );
                ui.painter().rect_filled(
                    zone,
                    14,
                    ACCENT.gamma_multiply(0.08f32.mul_add(hot, 0.04)),
                );
                let stroke = egui::Stroke::new(1.2, theme::wash(30).lerp_to_gamma(ACCENT, hot));
                let corners = zone.shrink(1.0);
                let outline = [
                    corners.left_top(),
                    corners.right_top(),
                    corners.right_bottom(),
                    corners.left_bottom(),
                    corners.left_top(),
                ];
                {
                    ui.painter()
                        .extend(egui::Shape::dashed_line(&outline, stroke, 6.0, 5.0));
                }
                ui.painter().text(
                    zone.center() - vec2(0.0, 14.0),
                    Align2::CENTER_CENTER,
                    icons::icon(Icon::FileUp),
                    egui::FontId::proportional(22.0),
                    theme::muted().lerp_to_gamma(ACCENT, hot),
                );
                ui.painter().text(
                    zone.center() + vec2(0.0, 16.0),
                    Align2::CENTER_CENTER,
                    "Choose a .torrent file, or drop one here",
                    egui::FontId::proportional(13.0),
                    theme::text(),
                );
                if response
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                    && let Some(path) = rfd::FileDialog::new()
                        .add_filter("Torrent", &["torrent"])
                        .pick_file()
                {
                    submit = Some(path.to_string_lossy().into_owned());
                }
                ui.add_space(22.0);

                // Footer: tip on the left, actions on the right.
                ui.horizontal(|ui| {
                    ui.label(icons::sized(Icon::Info, 13.0).color(theme::muted()));
                    ui.label(
                        RichText::new("Season packs work best (S01E02 names)")
                            .size(12.0)
                            .color(theme::muted()),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let can_add = !link.is_empty() && looks_valid;
                        let add = theme::Btn::new("Add title", theme::Kind::Primary)
                            .enabled(can_add)
                            .min_width(108.0)
                            .show(ui);
                        if add.clicked() || (entered && can_add) {
                            submit = Some(std::mem::take(&mut self.link));
                        }
                        let cancel = theme::Btn::new("Cancel", theme::Kind::Quiet)
                            .min_width(72.0)
                            .show(ui);
                        if cancel.clicked() {
                            close = true;
                        }
                    });
                });
            });
        if let Some(link) = submit {
            self.add_link(&link);
        }
        if close || modal.should_close() {
            self.add_open = false;
        }
    }

    /// Lets the viewer pick which videos of a multi-video torrent to add.
    fn file_picker(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        let Some(choice) = snap.choosing.first() else {
            self.picking = None;
            return;
        };
        if self
            .picking
            .as_ref()
            .is_none_or(|(source, ..)| source != &choice.source)
        {
            self.picking = Some((
                choice.source.clone(),
                choice.preselected.iter().copied().collect(),
                String::new(),
            ));
        }
        let Some((_, picked, filter)) = self.picking.as_mut() else {
            return;
        };
        let mut open = true;
        let mut decision = None;
        Window::new("Choose videos")
            .id(egui::Id::NULL.with("sajilo-file-picker"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_TOP, [0.0, 90.0])
            .fixed_size([620.0, 0.0])
            .show(ctx, |ui| {
                ui.label(RichText::new(&choice.name).size(16.0).strong());
                let total: u64 = choice.files.iter().map(|f| f.len).sum();
                ui.label(
                    RichText::new(format!(
                        "{} videos · {}. Only the ones you tick are added and downloaded.",
                        choice.files.len(),
                        theme::format_bytes(total)
                    ))
                    .color(theme::muted()),
                );
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.add(
                        TextEdit::singleline(filter)
                            .hint_text("Filter by name or episode…")
                            .align(Align2::LEFT_CENTER)
                            .desired_width(300.0)
                            .margin(vec2(8.0, 6.0)),
                    );
                    let needle = filter.to_lowercase();
                    let visible: Vec<usize> = choice
                        .files
                        .iter()
                        .filter(|f| {
                            needle.is_empty()
                                || f.path.to_lowercase().contains(&needle)
                                || f.episode
                                    .as_ref()
                                    .is_some_and(|e| e.to_lowercase().contains(&needle))
                        })
                        .map(|f| f.file_id)
                        .collect();
                    if theme::Btn::new("Select all", theme::Kind::Quiet)
                        .size(theme::Size::Small)
                        .show(ui)
                        .clicked()
                    {
                        picked.extend(visible.iter().copied());
                    }
                    if theme::Btn::new("Select none", theme::Kind::Quiet)
                        .size(theme::Size::Small)
                        .show(ui)
                        .clicked()
                    {
                        for id in &visible {
                            picked.remove(id);
                        }
                    }
                });
                ui.add_space(6.0);
                let needle = filter.to_lowercase();
                ScrollArea::vertical()
                    .max_height(380.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        for file in &choice.files {
                            let name = file.path.rsplit('/').next().unwrap_or(&file.path);
                            let matches = needle.is_empty()
                                || file.path.to_lowercase().contains(&needle)
                                || file
                                    .episode
                                    .as_ref()
                                    .is_some_and(|e| e.to_lowercase().contains(&needle));
                            if !matches {
                                continue;
                            }
                            ui.horizontal(|ui| {
                                let mut on = picked.contains(&file.file_id);
                                let mut text = RichText::new(name);
                                if !on {
                                    text = text.color(theme::muted());
                                }
                                if ui
                                    .checkbox(&mut on, text)
                                    .on_hover_text(&file.path)
                                    .changed()
                                {
                                    if on {
                                        picked.insert(file.file_id);
                                    } else {
                                        picked.remove(&file.file_id);
                                    }
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(
                                        RichText::new(theme::format_bytes(file.len))
                                            .color(theme::muted()),
                                    );
                                    if let Some(episode) = &file.episode {
                                        ui.label(RichText::new(episode).strong().color(ACCENT));
                                    }
                                });
                            });
                        }
                    });
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    let size: u64 = choice
                        .files
                        .iter()
                        .filter(|f| picked.contains(&f.file_id))
                        .map(|f| f.len)
                        .sum();
                    let label = match picked.len() {
                        0 => "Pick at least one".to_owned(),
                        1 => format!("Add 1 video · {}", theme::format_bytes(size)),
                        n => format!("Add {n} videos · {}", theme::format_bytes(size)),
                    };
                    if ui
                        .add_enabled_ui(!picked.is_empty(), |ui| theme::primary_button(ui, &label))
                        .inner
                        .clicked()
                    {
                        decision = Some(true);
                    }
                    if theme::secondary_button(ui, "Cancel").clicked() {
                        decision = Some(false);
                    }
                });
            });
        if !open || ctx.input(|i| i.key_pressed(Key::Escape)) {
            decision = Some(false);
        }
        let source = choice.source.clone();
        match decision {
            Some(true) => {
                let files = picked.iter().copied().collect();
                self.picking = None;
                self.send(Command::ConfirmAdd { source, files });
            }
            Some(false) => {
                self.picking = None;
                self.send(Command::CancelAdd(source));
            }
            None => {}
        }
    }

    /// Floating panel to search OpenSubtitles while the video keeps playing.
    fn subtitle_window(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        let Some(query) = self.subtitle_query.as_mut() else {
            return;
        };
        let search = &snap.subtitle_search;
        let mut open = true;
        let mut send = None;
        Window::new(icons::with_label(Icon::Captions, "Find subtitles"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(520.0)
            .anchor(Align2::RIGHT_TOP, [-24.0, 90.0])
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let field = ui.add(
                        TextEdit::singleline(&mut query.text)
                            .hint_text("Title or release name")
                            .align(Align2::LEFT_CENTER)
                            .desired_width(250.0),
                    );
                    ui.add(
                        TextEdit::singleline(&mut query.languages)
                            .hint_text("en,es")
                            .align(Align2::LEFT_CENTER)
                            .desired_width(70.0),
                    );
                    let entered = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    if ui
                        .button(icons::with_label(Icon::Search, "Search"))
                        .clicked()
                        || entered
                    {
                        send = Some(Command::SearchSubtitles(query.clone()));
                    }
                    if search.loading {
                        ui.spinner();
                    }
                });
                ui.horizontal(|ui| {
                    let mut has_episode = query.season.is_some();
                    if ui.checkbox(&mut has_episode, "Episode").changed() {
                        query.season = has_episode.then_some(1);
                        query.episode = has_episode.then_some(1);
                    }
                    if let (Some(season), Some(episode)) =
                        (query.season.as_mut(), query.episode.as_mut())
                    {
                        ui.add(egui::DragValue::new(season).range(1..=99).prefix("S"));
                        ui.add(egui::DragValue::new(episode).range(1..=999).prefix("E"));
                    }
                });
                if let Some(error) = &search.error {
                    ui.colored_label(theme::error(), error);
                    if snap.settings.opensubtitles_api_key.trim().is_empty() {
                        ui.hyperlink_to(
                            "Get a free key at opensubtitles.com",
                            "https://www.opensubtitles.com/en/consumers",
                        );
                    }
                }
                ui.separator();
                ScrollArea::vertical().max_height(380.0).show(ui, |ui| {
                    for hit in &search.results {
                        ui.horizontal(|ui| {
                            let tag = egui::RichText::new(hit.language.to_uppercase())
                                .strong()
                                .color(theme::text())
                                .background_color(theme::surface_hover());
                            ui.label(tag);
                            ui.vertical(|ui| {
                                ui.set_width(340.0);
                                let name = if hit.release.is_empty() {
                                    &hit.file_name
                                } else {
                                    &hit.release
                                };
                                ui.add(egui::Label::new(name).truncate());
                                let mut details = if hit.url.is_some() {
                                    format!("from {}", hit.source)
                                } else {
                                    format!("{} downloads · OpenSubtitles", hit.downloads)
                                };
                                if hit.hearing_impaired {
                                    details.push_str(" · hearing impaired");
                                }
                                ui.label(
                                    egui::RichText::new(details)
                                        .size(11.5)
                                        .color(theme::muted()),
                                );
                            });
                            if search.added == Some(hit.file_id) {
                                ui.label(
                                    egui::RichText::new(icons::with_label(Icon::Check, "Added"))
                                        .color(theme::good()),
                                );
                            } else if ui
                                .add_enabled(!search.loading, egui::Button::new("Use"))
                                .clicked()
                            {
                                send = Some(Command::DownloadSubtitle(hit.clone()));
                            }
                        });
                        ui.add_space(4.0);
                    }
                });
                ui.separator();
                ui.horizontal(|ui| {
                    if ui
                        .button(icons::with_label(Icon::FolderOpen, "Use my own file…"))
                        .clicked()
                        && let (Some(mpv), Some(path)) = (
                            self.mpv,
                            rfd::FileDialog::new()
                                .add_filter("Subtitles", &["srt", "vtt", "ass", "ssa", "sub"])
                                .pick_file(),
                        )
                    {
                        let _ignored = mpv.command("sub-add", &[&path.to_string_lossy(), "select"]);
                    }
                    ui.label(
                        egui::RichText::new("The video keeps playing while subtitles load.")
                            .size(11.5)
                            .color(theme::muted()),
                    );
                });
            });
        if let Some(command) = send {
            self.send(command);
        }
        if !open {
            self.subtitle_query = None;
        }
    }

    fn remove_dialog(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        let Some(id) = self.confirm_remove.clone() else {
            return;
        };
        let title = snap
            .shows
            .iter()
            .find(|s| s.id == id)
            .map_or("this title", |s| s.title.as_str());
        let mut choice = None;
        Window::new("Remove from library?")
            .resizable(false)
            .collapsible(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label(format!("Remove “{title}”?"));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if theme::Btn::new("Remove and delete files", theme::Kind::Danger)
                        .show(ui)
                        .clicked()
                    {
                        choice = Some(Some(true));
                    }
                    if theme::Btn::new("Remove, keep files", theme::Kind::Secondary)
                        .show(ui)
                        .clicked()
                    {
                        choice = Some(Some(false));
                    }
                    if theme::Btn::new("Cancel", theme::Kind::Quiet)
                        .show(ui)
                        .clicked()
                    {
                        choice = Some(None);
                    }
                });
            });
        match choice {
            Some(Some(delete_files)) => {
                self.send(Command::RemoveShow {
                    show: id,
                    delete_files,
                });
                self.confirm_remove = None;
                self.screen = Screen::Home;
            }
            Some(None) => self.confirm_remove = None,
            None => {}
        }
    }

    /// Checks for a new version once on start, offers it in a card at the bottom
    /// left, and closes the app once it is installed so the new version can start.
    fn update_banner(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        use crate::updater::{State, Updater, VERSION};
        if !self.updater.auto_checked && snap.ready {
            self.updater.auto_checked = true;
            if snap.settings.check_updates && Updater::auto_check_allowed() {
                self.updater.check(ctx);
            }
        }
        let state = self.updater.state();
        if state == State::Ready {
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        let shown = match &state {
            State::Available(_) => !self.updater.dismissed,
            State::Installing(_) => true,
            State::Failed { page_url, .. } => page_url.is_some() && !self.updater.dismissed,
            _ => false,
        };
        if !shown {
            return;
        }
        let mut install = None;
        egui::Area::new(egui::Id::NULL.with("sajilo-update"))
            .anchor(Align2::LEFT_BOTTOM, [20.0, -20.0])
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                Frame::new()
                    .fill(theme::surface())
                    .corner_radius(16)
                    .inner_margin(18)
                    .stroke((1.0, theme::wash(18)))
                    .shadow(egui::Shadow {
                        offset: [0, 8],
                        blur: 28,
                        spread: 0,
                        color: Color32::from_black_alpha(120),
                    })
                    .show(ui, |ui| {
                        ui.set_width(340.0);
                        ui.horizontal(|ui| {
                            ui.label(icons::sized(Icon::Sparkles, 20.0).color(ACCENT));
                            ui.vertical(|ui| match &state {
                                State::Available(release) => {
                                    ui.label(
                                        RichText::new(format!("Sajilo {} is available", release.version))
                                            .size(15.5)
                                            .strong(),
                                    );
                                    let note = release.manual.map_or_else(
                                        || format!("You have {VERSION}. Updating takes a minute and restarts the app."),
                                        |how| format!("You have {VERSION}. {how}"),
                                    );
                                    ui.add(egui::Label::new(RichText::new(note).size(12.5).color(theme::muted())).wrap());
                                    ui.add_space(10.0);
                                    ui.horizontal(|ui| {
                                        if release.manual.is_some() {
                                            if theme::Btn::new("Open release page", theme::Kind::Primary)
                                                .size(theme::Size::Small)
                                                .show(ui)
                                                .clicked()
                                            {
                                                ui.ctx().open_url(egui::OpenUrl::new_tab(&release.page_url));
                                            }
                                        } else if theme::Btn::new("Update & restart", theme::Kind::Primary)
                                            .size(theme::Size::Small)
                                            .show(ui)
                                            .clicked()
                                        {
                                            install = Some(release.clone());
                                        }
                                        let later = theme::Btn::new("Later", theme::Kind::Quiet)
                                            .size(theme::Size::Small)
                                            .show(ui);
                                        if later.clicked() {
                                            self.updater.dismissed = true;
                                        }
                                        ui.hyperlink_to(RichText::new("What's new").size(13.0), &release.page_url);
                                    });
                                }
                                State::Installing(release) => {
                                    ui.horizontal(|ui| {
                                        ui.spinner();
                                        ui.label(
                                            RichText::new(format!("Installing Sajilo {}…", release.version))
                                                .size(15.0)
                                                .strong(),
                                        );
                                    });
                                    ui.label(
                                        RichText::new("Sajilo will restart when it's ready.")
                                            .size(12.5)
                                            .color(theme::muted()),
                                    );
                                }
                                State::Failed { message, page_url } => {
                                    ui.label(RichText::new("Update failed").size(15.0).strong());
                                    ui.add(
                                        egui::Label::new(RichText::new(message).size(12.5).color(theme::muted()))
                                            .wrap(),
                                    );
                                    ui.add_space(8.0);
                                    ui.horizontal(|ui| {
                                        if let Some(url) = page_url {
                                            ui.hyperlink_to("Download it yourself", url);
                                        }
                                        if theme::Btn::new("Close", theme::Kind::Quiet).size(theme::Size::Small).show(ui).clicked() {
                                            self.updater.dismissed = true;
                                        }
                                    });
                                }
                                _ => {}
                            });
                        });
                    });
            });
        if let Some(release) = install {
            self.updater.install(ctx, release);
        }
    }

    /// What the controller did for the viewer (failing over from a stalled
    /// stream), with Undo; it goes away after a while.
    fn vpn_banner(&self, ctx: &egui::Context, snap: &Snapshot) {
        if !snap.vpn_paused {
            return;
        }
        let top_y = if self.fullscreen { 20.0 } else { 68.0 };
        egui::Area::new(egui::Id::NULL.with("sajilo-vpn-banner"))
            .anchor(Align2::CENTER_TOP, [0.0, top_y])
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                Frame::new()
                    .fill(theme::surface())
                    .corner_radius(12)
                    .inner_margin(egui::Margin::symmetric(14, 9))
                    .stroke((1.0, theme::error().linear_multiply(0.55)))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            ui.label(icons::sized(Icon::Shield, 15.0).color(theme::error()));
                            ui.label(
                                RichText::new("VPN is off: downloads paused")
                                    .size(13.0)
                                    .color(theme::text()),
                            );
                        });
                    });
            });
    }

    fn notice(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        let Some(notice) = &snap.notice else {
            return;
        };
        if self.notice_dismissed == Some(notice.id) {
            return;
        }
        if self.notice_seen.is_none_or(|(id, _)| id != notice.id) {
            self.notice_seen = Some((notice.id, Instant::now()));
        }
        if self
            .notice_seen
            .is_some_and(|(_, at)| at.elapsed() >= Duration::from_secs(20))
        {
            return;
        }
        let mut command = None;
        let top_y = if self.fullscreen { 20.0 } else { 68.0 };
        let age = self
            .notice_seen
            .map_or(0.0, |(_, at)| at.elapsed().as_secs_f32());
        let slide = ease((age / 0.2).clamp(0.0, 1.0));
        let remaining = (1.0 - age / 20.0).clamp(0.0, 1.0);
        let offset_x = (1.0 - slide).mul_add(28.0, -20.0);
        egui::Area::new(egui::Id::NULL.with("sajilo-notice"))
            .anchor(Align2::RIGHT_TOP, [offset_x, top_y])
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                ui.multiply_opacity(slide);
                let resp = Frame::new()
                    .fill(theme::surface_highest())
                    .corner_radius(12)
                    .inner_margin(vec2(14.0, 11.0))
                    .stroke((1.0, theme::border().lerp_to_gamma(theme::warn(), 0.28)))
                    .shadow(egui::Shadow {
                        offset: [0, 6],
                        blur: 18,
                        spread: 0,
                        color: Color32::from_black_alpha(110),
                    })
                    .show(ui, |ui| {
                        ui.set_max_width(400.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 10.0;
                            let (badge, _) =
                                ui.allocate_exact_size(vec2(28.0, 28.0), egui::Sense::hover());
                            ui.painter()
                                .rect_filled(badge, 8, theme::warn().gamma_multiply(0.16));
                            ui.painter().text(
                                badge.center(),
                                Align2::CENTER_CENTER,
                                icons::icon(Icon::RefreshCw),
                                egui::FontId::proportional(14.0),
                                theme::warn(),
                            );
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&notice.text).size(13.0).color(theme::text()),
                                )
                                .wrap(),
                            );
                            if let Some((title, key)) = &notice.undo_block
                                && theme::pill(ui, &icons::with_label(Icon::Undo2, "Undo"), false)
                                    .on_hover_text("Unblock the stalled release.")
                                    .clicked()
                            {
                                command = Some(Command::Unblock {
                                    title: title.clone(),
                                    key: key.clone(),
                                });
                            }
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(icons::icon(Icon::X))
                                            .size(13.0)
                                            .color(theme::muted()),
                                    )
                                    .frame(false),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                self.notice_dismissed = Some(notice.id);
                                command = Some(Command::DismissNotice);
                            }
                        });
                    })
                    .response;
                let bar_w = (resp.rect.width() - 24.0).max(0.0) * remaining;
                if bar_w > 1.0 {
                    let bar = egui::Rect::from_min_size(
                        egui::pos2(resp.rect.left() + 12.0, resp.rect.bottom() - 2.0),
                        vec2(bar_w, 2.0),
                    );
                    ui.painter()
                        .rect_filled(bar, 1.0, theme::warn().gamma_multiply(0.7));
                }
            });
        if let Some(command) = command {
            self.send(command);
        }
    }

    fn toasts(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        if snap.last_error != self.last_error_seen {
            self.last_error_seen.clone_from(&snap.last_error);
            if let Some(error) = &snap.last_error {
                self.toast = Some((error.clone(), Instant::now()));
            }
        }
        let mpv_warning = (snap.ready
            && !snap.player_ready
            && snap.last_error.is_none()
            && !self.mpv_warning_dismissed)
            .then_some(
                "The video player didn't start: run `brew install mpv`, then restart Sajilo.",
            );
        let toast = self
            .toast
            .as_ref()
            .filter(|(_, at)| at.elapsed() < Duration::from_secs(8))
            .map(|(t, _)| t.as_str());
        let Some(message) = toast.or(mpv_warning) else {
            return;
        };
        let mut dismiss = false;
        let mut fix_clicked = None;
        let top_y = if self.fullscreen {
            if snap.notice.is_some() { 78.0 } else { 20.0 }
        } else if snap.notice.is_some() {
            126.0
        } else {
            68.0
        };
        let age = self
            .toast
            .as_ref()
            .map_or(1.0, |(_, at)| at.elapsed().as_secs_f32());
        let slide = ease((age / 0.2).clamp(0.0, 1.0));
        let remaining = (1.0 - age / 8.0).clamp(0.0, 1.0);
        let offset_x = (1.0 - slide).mul_add(28.0, -20.0);
        let is_error = snap.last_error.as_deref() == Some(message) || mpv_warning == Some(message);
        let accent = if is_error { theme::error() } else { ACCENT };
        let icon = if is_error {
            Icon::CircleAlert
        } else {
            Icon::Info
        };
        egui::Area::new(egui::Id::NULL.with("sajilo-toast"))
            .anchor(Align2::RIGHT_TOP, [offset_x, top_y])
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                ui.multiply_opacity(slide);
                let resp = Frame::new()
                    .fill(theme::surface_highest())
                    .corner_radius(12)
                    .inner_margin(vec2(14.0, 11.0))
                    .stroke((1.0, theme::border().lerp_to_gamma(accent, 0.30)))
                    .shadow(egui::Shadow {
                        offset: [0, 6],
                        blur: 18,
                        spread: 0,
                        color: Color32::from_black_alpha(110),
                    })
                    .show(ui, |ui| {
                        ui.set_max_width(380.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 10.0;
                            let (badge, _) =
                                ui.allocate_exact_size(vec2(28.0, 28.0), egui::Sense::hover());
                            ui.painter()
                                .rect_filled(badge, 8, accent.gamma_multiply(0.16));
                            ui.painter().text(
                                badge.center(),
                                Align2::CENTER_CENTER,
                                icons::icon(icon),
                                egui::FontId::proportional(14.0),
                                accent,
                            );
                            ui.add(
                                egui::Label::new(
                                    RichText::new(message).size(13.0).color(theme::text()),
                                )
                                .wrap(),
                            );
                            if is_error && let Some((label, fix)) = error_fix::for_message(message)
                            {
                                ui.add_space(4.0);
                                if theme::Btn::new(label, theme::Kind::Secondary)
                                    .size(theme::Size::Chip)
                                    .show(ui)
                                    .clicked()
                                {
                                    fix_clicked = Some(fix);
                                }
                            }
                            ui.add_space(4.0);
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(icons::icon(Icon::X))
                                            .size(13.0)
                                            .color(theme::muted()),
                                    )
                                    .frame(false),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                dismiss = true;
                            }
                        });
                    })
                    .response;
                if toast.is_some() {
                    let bar_w = (resp.rect.width() - 24.0).max(0.0) * remaining;
                    if bar_w > 1.0 {
                        let bar = egui::Rect::from_min_size(
                            egui::pos2(resp.rect.left() + 12.0, resp.rect.bottom() - 2.0),
                            vec2(bar_w, 2.0),
                        );
                        ui.painter()
                            .rect_filled(bar, 1.0, accent.gamma_multiply(0.7));
                    }
                }
            });
        if dismiss || fix_clicked.is_some() {
            if toast.is_none() && mpv_warning.is_some() {
                self.mpv_warning_dismissed = true;
            }
            self.toast = None;
        }
        match fix_clicked {
            Some(error_fix::Fix::Settings(query)) => {
                self.apply(ctx, snap, Action::OpenSettings(query.to_owned()));
            }
            Some(error_fix::Fix::Go(screen)) => self.apply(ctx, snap, Action::Go(screen)),
            None => {}
        }
    }
}

/// How often loaded images are measured against their memory budget.
const IMAGE_CHECK_EVERY: Duration = Duration::from_secs(2);

/// A frame slower than this freezes the window noticeably, so it is logged.
const SLOW_FRAME: Duration = Duration::from_millis(250);

impl eframe::App for SajiloApp {
    /// Only the window's size, position and maximized state are kept between
    /// launches (eframe's `persist_window`); egui's own memory is not.
    fn persist_egui_memory(&self) -> bool {
        false
    }

    /// Locks each scroll gesture to one direction before egui sees it.
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        self.scroll_lock.apply(raw_input);
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let started = Instant::now();
        self.draw(ui, frame);
        self.knock_prompt(ui.ctx());
        if started.duration_since(self.images_checked) >= IMAGE_CHECK_EVERY {
            self.images_checked = started;
            let held = crate::artwork::loaded_bytes(ui.ctx());
            if held > crate::artwork::LOADED_BUDGET
                && self.images_dropped_on.as_ref() != Some(&self.screen)
            {
                self.images_dropped_on = Some(self.screen.clone());
                tracing::info!(mib = held / (1024 * 1024), "dropping loaded images");
                ui.ctx().forget_all_images();
            }
        }
        let took = started.elapsed();
        if took > SLOW_FRAME {
            tracing::warn!(
                ms = took.as_millis(),
                screen = ?self.screen,
                frame = ui.ctx().cumulative_frame_nr(),
                "slow frame"
            );
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // Stop playback and drop mpv GL render contexts while eframe's GL context is still alive.
        self.launching = None;
        let _ignored = self.commands.try_send(Command::ChooseStream);
        let _ignored = self.commands.try_send(Command::StopPlayback);
        self.video = None;
        self.preview = None;
    }
}

impl SajiloApp {
    fn draw(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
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
                ctx.send_viewport_cmd(ViewportCommand::Fullscreen(false));
                ctx.request_repaint();
            }
        }
        ctx.request_repaint_after(Duration::from_millis(500));
        // Shared, not copied: the controller already left out what this profile
        // may not see.
        let snap = std::sync::Arc::clone(&self.snapshot.borrow());
        // The window comes back as it was left, but never in full screen: that is
        // tied to a video, and the app starts on Home.
        if ctx.cumulative_frame_nr() < 2
            && !self.fullscreen
            && ctx.input(|i| i.viewport().fullscreen.unwrap_or(false))
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
        }
        // A poster the pointer rested on last frame: warm its stream up now.
        if let Some(card) = posters::take_warm(&ctx) {
            self.send(Command::PrewarmTitle(Box::new(card)));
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
        let look = (
            snap.settings.ui_scale.clamp(0.75, 1.75),
            snap.settings.compact,
            snap.settings.light_theme,
        );
        if snap.ready && self.look != Some(look) {
            self.look = Some(look);
            theme::apply(&ctx, look.1, look.2);
            ctx.set_zoom_factor(look.0);
        }
        if let Some(preview) = &mut self.preview {
            preview.begin_frame(&ctx, frame);
        }
        self.add_dropped_files(&ctx);
        if let Screen::Title(id) = &self.screen
            && !snap.shows.iter().any(|s| &s.id == id)
            && self.launching.as_ref().is_none_or(|l| &l.title_id != id)
            && snap.loading_state.is_none()
        {
            self.screen = Screen::Home;
        }

        // Leave full screen when the video stops (unless failing over to another source).
        if snap.now_playing != self.last_playing {
            if snap.now_playing.is_none() && snap.loading_state.is_none() {
                self.set_fullscreen(&ctx, false);
                // The video closed: its page without the player is the title's.
                if let Screen::Title(id) = &self.screen {
                    let id = id.clone();
                    self.open_show(&snap, &id);
                }
            }
            // A result played from Search or failover: show it on its title page.
            if let Some((show, _)) = &snap.now_playing
                && (self
                    .awaiting_play
                    .take()
                    .is_some_and(|sent| sent.elapsed() < Duration::from_secs(600))
                    || matches!(self.screen, Screen::Title(_))
                    || self.fullscreen)
            {
                self.screen = Screen::Title(show.clone());
                self.season = None;
            }
            if snap.now_playing.is_some() {
                // Cancelled, but the torrent was already on its way: stop it.
                if self
                    .cancelled_launch
                    .take()
                    .is_some_and(|at| at.elapsed() < Duration::from_secs(120))
                    && self.awaiting_play.is_none()
                {
                    self.send(Command::StopPlayback);
                }
            }
            self.last_playing.clone_from(&snap.now_playing);
        }
        // Until the new video plays, any frame is the old video's last ones,
        // drawn before the controller stopped it.
        let nothing_playing = snap.now_playing.is_none()
            && snap.now_playing_direct.is_none()
            && snap.now_playing_live.is_none();
        if self.launching.is_some()
            && nothing_playing
            && let Some(video) = &mut self.video
            && video.has_fresh_frame()
        {
            video.clear();
        }
        // The video being started is playing and has drawn its first frame:
        // the player takes over. Without a frame the player would show black or
        // a frame left from the video before.
        let has_frame = self
            .video
            .as_ref()
            .is_none_or(VideoSurface::has_fresh_frame);
        let started = has_frame
            && self.launching.as_ref().is_some_and(|l| {
                snap.now_playing_direct
                    .as_ref()
                    .is_some_and(|(t, k)| *t == l.title_id && *k == l.video_key)
            });
        if started {
            self.launching = None;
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
        .then_some(());
        // mpv can request its first frame before the controller publishes playback.
        let render_active = active.is_some() || self.launching.is_some();
        let video_fresh_frame = self
            .video
            .as_ref()
            .is_some_and(VideoSurface::has_fresh_frame);
        let texture = match (&mut self.video, render_active) {
            (Some(video), true) => video.texture(frame, self.render_px),
            _ => None,
        };
        let player_state = self
            .player_state
            .as_ref()
            .map(|rx| rx.borrow().clone())
            .unwrap_or_default();
        if let (Some(mpv), Some(())) = (self.mpv, &active) {
            player_view::set_jump_secs(&ctx, snap.settings.jump_secs);
            let keys = player_view::handle_keys(&ctx, mpv, &player_state);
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
        if ctx.input(|i| i.key_pressed(Key::Escape)) && !self.add_open {
            if self.popped.is_some() {
                self.end_pop_out(&ctx);
            } else if self.fullscreen {
                self.set_fullscreen(&ctx, false);
            } else if self.launching.is_some() {
                self.cancel_launch();
                if self.back_stack.is_empty() {
                    self.go(Screen::Home);
                } else {
                    self.go_back();
                }
            } else {
                self.screen = Screen::Home;
            }
        }

        // Where the video lives now; a change animates it from its last spot.
        let playing_here = |screen: &Screen| matches!((screen, &playing), (Screen::Title(id), Some((show, _))) if id == show);
        let on_playing_page = playing_here(&self.screen)
            || (self.screen == Screen::Tv && snap.now_playing_live.is_some());
        let mode = match (&active, self.mpv) {
            (Some(()), Some(_)) if self.fullscreen || self.popped.is_some() => {
                Some(VideoMode::Full)
            }
            (Some(()), Some(_)) if on_playing_page => Some(VideoMode::Page),
            (Some(()), Some(_)) => Some(VideoMode::Mini),
            _ => None,
        };
        let now = ctx.input(|i| i.time);
        self.motion.update(mode, now);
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
        let mut actions = self.desktop_hooks(&ctx, &snap, active.is_some(), &player_state);
        access::paint_focus_ring(&ctx);
        actions.extend(self.sleep_and_still_there(&ctx, &snap, active.is_some(), &player_state));
        if mode == Some(VideoMode::Full) && !moving {
            CentralPanel::no_frame()
                .frame(Frame::new().fill(Color32::BLACK))
                .show(ui, |_| {});
        } else {
            let player_page = matches!(self.screen, Screen::Title(_))
                && (mode == Some(VideoMode::Page) || self.launching.is_some());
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
                    .exact_size(248.0)
                    .frame(
                        Frame::new()
                            .fill(theme::sidebar_bg())
                            .stroke(egui::Stroke::new(1.0, theme::border()))
                            .inner_margin(vec2(14.0, 14.0)),
                    )
                    .show(ui, |ui| {
                        self.sidebar(ui, &snap, mode == Some(VideoMode::Mini), &mut mini_dock);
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
                .show(ui, |ui| Self::status_bar(ui, &snap, player_show));

            CentralPanel::no_frame()
                .frame(Frame::new().fill(theme::bg()))
                .show(ui, |ui| {
                    ui.set_clip_rect(ui.max_rect());
                    let startup_fade = ctx.animate_bool_with_time(
                        egui::Id::NULL.with("app-startup-fade"),
                        true,
                        0.24,
                    );
                    if startup_fade < 1.0 {
                        ui.multiply_opacity(ease(startup_fade));
                    }
                    if self.shown_screen.0 != self.screen {
                        self.shown_screen = (self.screen.clone(), Some(Instant::now()));
                    }
                    // Pages fade in when switched to; the player has its own launch fades.
                    let page_in = self.shown_screen.1.map_or(1.0, |since| {
                        (since.elapsed().as_secs_f32() / PAGE_FADE_SECS).min(1.0)
                    });
                    if page_in < 1.0 && !player_page {
                        ui.multiply_opacity(ease(page_in));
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
                    let settings_draft = &mut self.settings_draft;
                    let updater = &mut self.updater;
                    let detail_focus = &mut self.detail_focus;
                    let launching = &mut self.launching;
                    let stats_for_nerds = self.stats_for_nerds;
                    // Dedicated theater player fills CentralPanel edge-to-edge.
                    if player_page && let Screen::Title(id) = &self.screen {
                        let show_view = snap
                            .shows
                            .iter()
                            .find(|s| &s.id == id)
                            .cloned()
                            .or_else(|| launching.as_ref().map(|l| launching_show_view(l, &snap)));
                        if let Some(show) = show_view.as_ref() {
                            let mut video = mpv.filter(|_| on_playing_page).map(|mpv| VideoFrame {
                                mpv,
                                state: &player_state,
                                texture,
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
                                subsync_status: snap.subsync_status.as_deref(),
                                whisper: &snap.whisper,
                                heading: &heading,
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
                            subsync_status: snap.subsync_status.as_deref(),
                            whisper: &snap.whisper,
                            heading: &heading,
                        });
                        tv::show(ui, &snap, video.as_mut(), &mut actions);
                        return;
                    }
                    // Each page keeps its own scroll position, so going back lands
                    // where you were.
                    ScrollArea::vertical()
                        .id_salt(self.screen.scroll_key())
                        .auto_shrink([false, false])
                        .show(ui, |ui| match &self.screen {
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
                                if let Some(show) = snap.shows.iter().find(|s| &s.id == id) {
                                    let mut video =
                                        mpv.filter(|_| on_playing_page).map(|mpv| VideoFrame {
                                            mpv,
                                            state: &player_state,
                                            texture,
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
                                            subsync_status: snap.subsync_status.as_deref(),
                                            whisper: &snap.whisper,
                                            heading: &heading,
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
                        });
                });
        }
        if mode == Some(VideoMode::Page) && !floating {
            self.motion.drawn = slot.get();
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
            let backdrop = self.motion.backdrop(now);
            let unused = std::cell::Cell::new(None);
            let mut video = VideoFrame {
                mpv,
                state: &player_state,
                texture,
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
                subsync_status: snap.subsync_status.as_deref(),
                whisper: &snap.whisper,
                heading: &heading,
            };
            let place = match mode {
                _ if self.popped.is_some() => player_view::Place::Floating,
                VideoMode::Full => player_view::Place::Full,
                VideoMode::Mini => player_view::Place::Mini,
                VideoMode::Page => player_view::Place::Page,
            };
            let shown = egui::Area::new(egui::Id::NULL.with("sajilo-video"))
                .fixed_pos(rect.min)
                .constrain(false)
                .order(egui::Order::Middle)
                .show(&ctx, |ui| {
                    if backdrop > 0.0 && backdrop < 1.0 {
                        ui.painter().with_clip_rect(screen).rect_filled(
                            screen,
                            0,
                            Color32::BLACK.gamma_multiply(backdrop),
                        );
                    }
                    ui.multiply_opacity(opacity);
                    player_view::show(ui, &mut video, rect.size(), place)
                });
            actions.extend(shown.inner.into_iter().map(Action::Video));
        }
        // A closed video shrinks and fades out from where it was.
        if let (Some((rect, t)), Some(texture)) = (
            self.motion.closing(now),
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
fn dim_picture(ctx: &egui::Context, amount: f32) {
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

fn timer_card(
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
                .corner_radius(16)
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
fn now_playing_info(
    snap: &Snapshot,
    duration_secs: f64,
) -> Option<crate::media_controls::NowPlaying> {
    use crate::media_controls::NowPlaying;
    if let Some(channel) = &snap.now_playing_live {
        return Some(NowPlaying {
            title: channel.name.clone(),
            show: Some("Live TV".to_owned()),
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

/// The library title of what is playing, downloaded or streamed.
/// How long a `sajilo://watch` link waits for its title and video.
const LINK_WATCH_TIMEOUT: Duration = Duration::from_secs(120);

/// A `sajilo://watch` link on its way to playing.
struct LinkWatch {
    title: String,
    video: Option<String>,
    at: Option<f64>,
    since: Instant,
    /// Its streams were asked for.
    started: bool,
}

/// Film or series, from an id that says (`tmdb:tv:1`); films otherwise.
fn link_kind_guess(id: &str) -> torrent::library::TitleKind {
    if id.contains(":tv:") || id.contains(":series:") {
        torrent::library::TitleKind::Series
    } else {
        torrent::library::TitleKind::Movie
    }
}

fn playing_title_id(snap: &Snapshot) -> Option<String> {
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

/// The playing series' episodes, for the player's episode list. A stream
/// torrent may hold one season or one episode, so the title's other episodes
/// are listed too; choosing one of those finds streams for it.
fn drawer_episodes(snap: &Snapshot) -> Vec<player_view::DrawerEpisode> {
    let Some((show_id, file_id)) = &snap.now_playing else {
        return Vec::new();
    };
    let Some(show) = snap.shows.iter().find(|s| &s.id == show_id) else {
        return Vec::new();
    };
    let mut episodes: Vec<player_view::DrawerEpisode> = show
        .episodes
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
        .collect();
    let metadata = snap
        .detail
        .title
        .as_ref()
        .filter(|t| show.title_id.as_ref() == Some(&t.id))
        .and_then(|t| t.metadata.as_ref());
    if let Some(meta) = metadata
        && !episodes.is_empty()
    {
        for episode in &meta.episodes {
            let held = episodes
                .iter()
                .any(|e| e.season == Some(episode.season) && e.episode == Some(episode.episode));
            if held {
                continue;
            }
            episodes.push(player_view::DrawerEpisode {
                file_id: player_view::NOT_HELD,
                label: format!("S{:02}E{:02}", episode.season, episode.episode),
                title: Some(episode.name.clone()),
                watched: false,
                playing: false,
                ready: false,
                season: Some(episode.season),
                episode: Some(episode.episode),
                progress: 0.0,
                downloaded: 0.0,
                deleted: false,
                duration: 0.0,
            });
        }
        episodes.sort_by_key(|e| (e.season, e.episode));
    }
    episodes
}

/// The show (or film, or channel) playing, and the episode, for the top of
/// the player.
fn player_heading(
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

/// The window's smallest size normally, as `main.rs` sets it.
const WINDOW_MIN: egui::Vec2 = egui::Vec2::new(900.0, 560.0);
/// The floating window: a 16:9 video.
const POP_OUT_SIZE: egui::Vec2 = egui::Vec2::new(480.0, 270.0);
const POP_OUT_MIN: egui::Vec2 = egui::Vec2::new(320.0, 180.0);

/// How the window was before it floated on top.
struct PopOut {
    position: Option<egui::Pos2>,
    size: Option<egui::Vec2>,
    maximized: bool,
}

/// The floating window's spot: tucked into the bottom right of where the
/// window was, so it stays on the same screen.
fn pop_out_position(window: Rect, size: egui::Vec2) -> egui::Pos2 {
    const MARGIN: f32 = 24.0;
    let x = (window.right() - size.x - MARGIN).max(window.left());
    let y = (window.bottom() - size.y - MARGIN).max(window.top());
    egui::pos2(x, y)
}

/// Saves the player's volume once it has stopped moving, so dragging the slider
/// or holding an arrow key writes the library once, not every frame.
#[derive(Default)]
struct VolumeSaver {
    /// A volume and mute that differ from the saved ones, and when they were first
    /// seen like that.
    pending: Option<((f64, bool), Instant)>,
}

impl VolumeSaver {
    /// How long the volume must stay put before it is saved.
    const SETTLE: Duration = Duration::from_millis(800);

    /// Looks at the player's volume this frame; returns it when it should be saved.
    fn observe(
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
fn fraction(part: f64, whole: f64) -> f32 {
    if whole > 0.0 {
        (part / whole).clamp(0.0, 1.0) as f32
    } else {
        0.0
    }
}

/// The episode after the one playing, in watch order.
fn next_episode(snap: &Snapshot) -> Option<(String, usize)> {
    let (show_id, file_id) = snap.now_playing.as_ref()?;
    let show = snap.shows.iter().find(|s| &s.id == show_id)?;
    let index = show.episodes.iter().position(|e| e.file_id == *file_id)?;
    show.episodes
        .get(index + 1)
        .map(|e| (show_id.clone(), e.file_id))
}

/// Starting query for what is playing: the show's title, its season and episode, and
/// the preferred two-letter subtitle languages.
fn subtitle_query_for(snap: &Snapshot) -> SubtitleQuery {
    let playing = snap.now_playing.as_ref().and_then(|(show_id, file_id)| {
        let show = snap.shows.iter().find(|s| &s.id == show_id)?;
        Some((show, show.episodes.iter().find(|e| e.file_id == *file_id)?))
    });
    let languages: Vec<&str> = snap
        .settings
        .subtitle_languages
        .split(',')
        .map(str::trim)
        .filter(|l| l.len() == 2)
        .collect();
    SubtitleQuery {
        text: playing
            .map(|(show, _)| show.title.clone())
            .unwrap_or_default(),
        languages: if languages.is_empty() {
            "en".to_owned()
        } else {
            languages.join(",")
        },
        season: playing.and_then(|(show, ep)| ep.season.filter(|_| show.is_series)),
        episode: playing.and_then(|(show, ep)| ep.episode.filter(|_| show.is_series)),
        imdb_id: None,
    }
}

/// Whether a downloaded episode is the video with library `key`.
fn local_key_matches(episode: &torrent::controller::EpisodeView, key: &str, videos: usize) -> bool {
    if let Some((season, number)) = torrent::library::parse_episode_key(key) {
        episode.season == Some(season) && episode.episode == Some(number)
    } else if key == torrent::library::MOVIE_KEY {
        videos == 1
    } else {
        key.strip_prefix('f').and_then(|n| n.parse::<usize>().ok()) == Some(episode.file_id)
    }
}

/// A top-bar link: muted text, with a soft pill behind the page you are on.
fn sidebar_nav_item(
    ui: &mut egui::Ui,
    icon: Icon,
    label: &str,
    count: Option<usize>,
    active: bool,
) -> egui::Response {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(vec2(width, 34.0), egui::Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let hover = ui
        .ctx()
        .animate_bool_with_time(response.id, response.hovered(), theme::HOVER_SECS);
    if active {
        ui.painter().rect_filled(rect, 8, theme::surface_highest());
    } else if hover > 0.0 {
        ui.painter()
            .rect_filled(rect, 8, theme::surface().gamma_multiply(hover));
    }
    let color = if active {
        theme::text()
    } else {
        theme::text_soft().lerp_to_gamma(theme::text(), hover)
    };
    let icon_color = if active && label == "Watchlist" {
        theme::warn()
    } else {
        color
    };
    ui.painter().text(
        egui::pos2(rect.left() + 10.0, rect.center().y),
        Align2::LEFT_CENTER,
        icons::icon(icon),
        egui::FontId::proportional(15.0),
        icon_color,
    );
    ui.painter().text(
        egui::pos2(rect.left() + 34.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(13.5),
        color,
    );
    if let Some(count) = count {
        ui.painter().text(
            egui::pos2(rect.right() - 10.0, rect.center().y),
            Align2::RIGHT_CENTER,
            count.to_string(),
            egui::FontId::monospace(11.5),
            theme::muted(),
        );
    }
    response
}

fn launch_for_show(
    snap: &Snapshot,
    show_id: &str,
    file_id: Option<usize>,
) -> Option<launch::Launch> {
    let show = snap.shows.iter().find(|s| s.id == show_id)?;
    let ep = file_id
        .and_then(|fid| show.episodes.iter().find(|e| e.file_id == fid))
        .or_else(|| show.episodes.iter().find(|e| e.playing))
        .or_else(|| show.episodes.first());
    let video_key = ep.and_then(|e| e.season.zip(e.episode)).map_or_else(
        || torrent::library::MOVIE_KEY.to_owned(),
        |(s, e)| torrent::library::episode_key(s, e),
    );
    let title = torrent::library::Title {
        id: show.title_id.clone().unwrap_or_else(|| show.id.clone()),
        kind: if show.is_series {
            torrent::library::TitleKind::Series
        } else {
            torrent::library::TitleKind::Movie
        },
        name: show.title.clone(),
        imdb_id: None,
        metadata: Some(torrent::metadata::Metadata {
            title: show.title.clone(),
            year: show.year,
            overview: show.overview.clone(),
            poster_url: show.poster_url.clone(),
            backdrop_url: show.backdrop_url.clone(),
            ..torrent::metadata::Metadata::default()
        }),
        ..torrent::library::Title::default()
    };
    Some(launch::Launch::new(&title, &video_key, snap))
}

fn launching_show_view(launch: &launch::Launch, snap: &Snapshot) -> torrent::controller::ShowView {
    let ep = torrent::library::parse_episode_key(&launch.video_key);
    let title_meta = snap
        .detail
        .title
        .as_ref()
        .filter(|t| t.id == launch.title_id)
        .and_then(|t| t.metadata.as_ref());
    let overview = title_meta.map(|m| m.overview.clone()).unwrap_or_default();
    let poster_url = title_meta.and_then(|m| m.poster_url.clone());
    let backdrop_url = title_meta.and_then(|m| m.backdrop_url.clone());
    let episodes = ep.map_or_else(Vec::new, |(s, e)| {
        let this = title_meta.and_then(|m| {
            m.episodes
                .iter()
                .find(|mep| mep.season == s && mep.episode == e)
        });
        title_meta.filter(|m| !m.episodes.is_empty()).map_or_else(
            || {
                vec![torrent::controller::EpisodeView {
                    file_id: usize::MAX,
                    label: format!("S{s:02}E{e:02}"),
                    file_name: launch.detail.clone(),
                    season: Some(s),
                    episode: Some(e),
                    title: this.map(|ep| ep.name.clone()),
                    overview: this.map(|ep| ep.overview.clone()).filter(|o| !o.is_empty()),
                    still_url: this.and_then(|ep| ep.still_url.clone()),
                    playing: true,
                    ..torrent::controller::EpisodeView::default()
                }]
            },
            |meta| {
                meta.episodes
                    .iter()
                    .map(|mep| torrent::controller::EpisodeView {
                        file_id: usize::MAX,
                        label: format!("S{:02}E{:02}", mep.season, mep.episode),
                        file_name: mep.name.clone(),
                        season: Some(mep.season),
                        episode: Some(mep.episode),
                        title: (!mep.name.is_empty()).then(|| mep.name.clone()),
                        overview: (!mep.overview.is_empty()).then(|| mep.overview.clone()),
                        still_url: mep.still_url.clone(),
                        playing: mep.season == s && mep.episode == e,
                        ..torrent::controller::EpisodeView::default()
                    })
                    .collect()
            },
        )
    });
    torrent::controller::ShowView {
        id: launch.title_id.clone(),
        title_id: Some(launch.title_id.clone()),
        name: launch.name.clone(),
        title: launch.name.clone(),
        is_series: ep.is_some(),
        overview,
        poster_url,
        backdrop_url,
        loading: true,
        episodes,
        ..torrent::controller::ShowView::default()
    }
}

/// A back, forward or home button in the toolbar: a 32 px square that lights
/// up under the pointer, its icon faint while there is nowhere to go. Returns
/// whether it was clicked while enabled.
fn nav_button(ui: &mut egui::Ui, icon: Icon, enabled: bool, tip: &str) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(32.0, 32.0), egui::Sense::click());
    let response = if enabled {
        response
            .on_hover_text(tip)
            .on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    };
    let hover = ui.ctx().animate_bool_with_time(
        response.id,
        enabled && response.hovered(),
        theme::HOVER_SECS,
    );
    if hover > 0.0 {
        ui.painter()
            .rect_filled(rect, 8, theme::wash(14).gamma_multiply(hover));
    }
    let ink = if enabled {
        theme::text()
    } else {
        theme::muted().gamma_multiply(0.5)
    };
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        icons::icon(icon),
        egui::FontId::proportional(17.0),
        ink,
    );
    access::button(response, tip).clicked() && enabled
}

/// The link a phone scans from the player: home sharing's (which opens this
/// video), else the single-video web player's.
fn phone_link(snap: &Snapshot) -> Option<&str> {
    snap.home
        .continue_url
        .as_deref()
        .or(snap.cast.watch_url.as_deref())
}

/// The phone popup: on or off, devices asking to join, the code, the
/// addresses, and who's on now. True when "Manage" was clicked.
fn home_sharing_card(ui: &mut egui::Ui, snap: &Snapshot, sends: &mut Vec<Command>) -> bool {
    let home = &snap.home;
    let mut manage = false;
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("Watch on phones and TVs")
                .size(16.0)
                .strong()
                .color(theme::text()),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let mut on = home.enabled;
            if theme::switch(ui, &mut on) {
                if on {
                    sends.push(Command::OpenPhoneLibrary);
                } else {
                    sends.push(Command::SetHomeSharing {
                        enabled: false,
                        guest: home.guest,
                        name: home.name.clone(),
                        ask_new_devices: home.ask_new_devices,
                    });
                }
            }
        });
    });
    if !home.enabled {
        ui.add_space(6.0);
        ui.label(
            RichText::new(
                "Turn on to watch this library in any browser on your Wi-Fi: phones, tablets, TVs and other computers. Each person signs in with their profile, or as a guest.",
            )
            .size(12.5)
            .color(theme::muted()),
        );
        ui.add_space(6.0);
        return false;
    }
    for knock in &home.knocks {
        ui.add_space(6.0);
        if let Some(allow) = knock_row(ui, knock) {
            sends.push(Command::AnswerDevice {
                id: knock.id.clone(),
                allow,
            });
        }
    }
    ui.vertical_centered(|ui| {
        ui.add_space(10.0);
        let waiting_id = egui::Id::NULL.with("home-sharing-starting");
        let Some(pair) = home.pair_url.as_deref().filter(|_| home.running) else {
            let now = ui.input(|i| i.time);
            let since = ui.data_mut(|d| *d.get_temp_mut_or_insert_with(waiting_id, || now));
            if now - since < 12.0 && snap.cast.error.is_none() {
                ui.spinner();
                ui.label(RichText::new("Starting…").size(12.5).color(theme::muted()));
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(500));
            } else {
                // Never spin for ever: say what went wrong and offer another go.
                let why = snap.cast.error.as_deref().unwrap_or(
                    "Another app may be using the network port, or the firewall blocked it.",
                );
                ui.label(
                    RichText::new("Couldn't start sharing")
                        .size(13.5)
                        .strong()
                        .color(theme::text()),
                );
                ui.label(RichText::new(why).size(12.0).color(theme::muted()));
                ui.add_space(6.0);
                if theme::primary_button(ui, "Try again").clicked() {
                    ui.data_mut(|d| d.insert_temp(waiting_id, now));
                    sends.push(Command::OpenPhoneLibrary);
                }
            }
            return;
        };
        ui.data_mut(|d| d.remove::<f64>(waiting_id));
        player_view::qr_code(ui, pair, 300.0);
        ui.add_space(10.0);
        ui.label(
            RichText::new(format!(
                "Scan with a phone's camera to watch as {}.",
                snap.active_profile.name
            ))
            .size(12.5)
            .color(theme::muted()),
        );
        ui.add_space(10.0);
    });
    if !home.running {
        return manage;
    }
    ui.label(
        RichText::new("Or open this on any device on your Wi-Fi")
            .size(12.0)
            .color(theme::muted()),
    );
    ui.add_space(2.0);
    for url in [home.local_url.as_deref(), home.ip_url.as_deref()]
        .into_iter()
        .flatten()
    {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(url)
                    .size(13.5)
                    .monospace()
                    .color(theme::text()),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .small_button(icons::icon(Icon::Copy))
                    .on_hover_text("Copy")
                    .clicked()
                {
                    ui.ctx().copy_text(url.to_owned());
                }
            });
        });
    }
    if home.ffmpeg_missing {
        ui.add_space(8.0);
        ui.label(
            RichText::new(if cfg!(target_os = "macos") {
                "Phones need ffmpeg to play most videos. Install it with: brew install ffmpeg"
            } else {
                "Phones need ffmpeg to play most videos. Install it and restart Sajilo."
            })
            .size(12.0)
            .color(theme::warn()),
        );
    }
    ui.add_space(10.0);
    let on_now: Vec<_> = home.devices.iter().filter(|d| d.connected).collect();
    ui.label(
        RichText::new(if on_now.is_empty() {
            "No devices on now".to_owned()
        } else {
            format!("On now · {}", on_now.len())
        })
        .size(12.0)
        .strong()
        .color(theme::muted()),
    );
    for device in on_now.iter().take(6) {
        device_row(ui, device);
    }
    for party in &home.parties {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(icons::icon(Icon::Users))
                    .size(15.0)
                    .color(ACCENT),
            );
            ui.vertical(|ui| {
                ui.label(
                    RichText::new(format!("Watching together · {}", party.label))
                        .size(12.5)
                        .color(theme::text()),
                );
                ui.label(
                    RichText::new(party.members.join(", "))
                        .size(11.5)
                        .color(theme::muted()),
                );
            });
        });
    }
    ui.add_space(6.0);
    let others = home.devices.len() - on_now.len();
    ui.horizontal(|ui| {
        if others > 0 {
            ui.label(
                RichText::new(format!("{others} more signed in"))
                    .size(12.0)
                    .color(theme::muted()),
            );
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if theme::secondary_button(ui, "Manage").clicked() {
                manage = true;
            }
        });
    });
    manage
}

/// A device asking to join, with Allow and Block.
pub fn knock_row(ui: &mut egui::Ui, knock: &torrent::controller::KnockView) -> Option<bool> {
    let mut answer = None;
    Frame::new()
        .fill(ACCENT.gamma_multiply(0.12))
        .corner_radius(theme::RADIUS_MD)
        .inner_margin(vec2(10.0, 8.0))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(icons::icon(Icon::Smartphone))
                        .size(16.0)
                        .color(ACCENT),
                );
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new(format!("{} wants to join", knock.device))
                            .size(13.0)
                            .strong()
                            .color(theme::text()),
                    );
                    ui.label(
                        RichText::new(format!("{} · {}", knock.address, ago(knock.at)))
                            .size(11.5)
                            .color(theme::muted()),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if theme::primary_button(ui, "Allow").clicked() {
                        answer = Some(true);
                    }
                    if theme::secondary_button(ui, "Block").clicked() {
                        answer = Some(false);
                    }
                });
            });
        });
    answer
}

/// How the join popup was answered.
enum KnockAnswer {
    Allow,
    Block,
    Later,
}

/// A device asks to join: a card at the top of the window, over whatever is
/// on screen, video included.
fn knock_card(
    ctx: &egui::Context,
    knock: &torrent::controller::KnockView,
    more: usize,
) -> Option<KnockAnswer> {
    let mut answer = None;
    egui::Area::new(egui::Id::NULL.with("knock-card"))
        .anchor(Align2::CENTER_TOP, vec2(0.0, 28.0))
        .order(egui::Order::Tooltip)
        .show(ctx, |ui| {
            Frame::new()
                .fill(theme::surface())
                .stroke(egui::Stroke::new(1.0, ACCENT.gamma_multiply(0.55)))
                .corner_radius(theme::RADIUS_LG)
                .inner_margin(vec2(20.0, 16.0))
                .shadow(egui::epaint::Shadow {
                    offset: [0, 10],
                    blur: 32,
                    spread: 0,
                    color: Color32::from_black_alpha(140),
                })
                .show(ui, |ui| {
                    ui.set_width(400.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 14.0;
                        Frame::new()
                            .fill(ACCENT.gamma_multiply(0.16))
                            .corner_radius(theme::RADIUS_LG)
                            .inner_margin(vec2(11.0, 9.0))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(icons::icon(Icon::Smartphone))
                                        .size(22.0)
                                        .color(ACCENT),
                                );
                            });
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 3.0;
                            ui.label(
                                RichText::new(format!("{} wants to join", knock.device))
                                    .size(16.0)
                                    .strong()
                                    .color(theme::text()),
                            );
                            ui.label(
                                RichText::new(format!(
                                    "{} · asked {}",
                                    knock.address,
                                    ago(knock.at)
                                ))
                                .size(12.5)
                                .color(theme::muted()),
                            );
                        });
                    });
                    ui.add_space(10.0);
                    ui.label(
                        RichText::new(
                            "Allow it to pick a profile and watch from this computer. Block keeps it out for good; you can unblock it in Settings, Home sharing.",
                        )
                        .size(12.5)
                        .color(theme::muted()),
                    );
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        if theme::primary_button(ui, "Allow").clicked() {
                            answer = Some(KnockAnswer::Allow);
                        }
                        if theme::secondary_button(ui, "Block").clicked() {
                            answer = Some(KnockAnswer::Block);
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if theme::secondary_button(ui, "Later")
                                .on_hover_text("It waits in Settings, Home sharing")
                                .clicked()
                            {
                                answer = Some(KnockAnswer::Later);
                            }
                            if more > 0 {
                                ui.label(
                                    RichText::new(format!("{more} more waiting"))
                                        .size(12.0)
                                        .color(theme::muted()),
                                );
                            }
                        });
                    });
                });
        });
    answer
}

/// An allowed or blocked device, with what can be done to it.
pub fn known_device_row(
    ui: &mut egui::Ui,
    device: &torrent::controller::KnownDeviceView,
) -> Option<torrent::home::gate::Verdict> {
    use torrent::home::gate::Verdict;
    let mut verdict = None;
    ui.horizontal(|ui| {
        let tint = if device.blocked {
            theme::muted()
        } else {
            ACCENT
        };
        ui.label(
            RichText::new(icons::icon(Icon::Smartphone))
                .size(15.0)
                .color(tint),
        );
        ui.vertical(|ui| {
            ui.label(
                RichText::new(&device.device)
                    .size(13.0)
                    .color(theme::text()),
            );
            let what = if device.blocked { "Blocked" } else { "Allowed" };
            ui.label(
                RichText::new(format!("{} · {what} {}", device.address, ago(device.at)))
                    .size(11.5)
                    .color(theme::muted()),
            );
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if theme::secondary_button(ui, "Forget")
                .on_hover_text("It must ask again next time")
                .clicked()
            {
                verdict = Some(Verdict::Forget);
            }
            let (text, then) = if device.blocked {
                ("Unblock", Verdict::Allow)
            } else {
                ("Block", Verdict::Block)
            };
            if theme::secondary_button(ui, text).clicked() {
                verdict = Some(then);
            }
        });
    });
    verdict
}

/// One signed-in device: who, on what, doing what.
pub fn device_row(ui: &mut egui::Ui, device: &torrent::controller::DeviceView) {
    ui.horizontal(|ui| {
        let (dot, _) = ui.allocate_exact_size(vec2(26.0, 26.0), egui::Sense::hover());
        let fill = match (device.guest, device.avatar) {
            (true, _) | (_, None) => theme::border(),
            (false, Some(i)) => profiles::COLORS[usize::from(i) % profiles::COLORS.len()],
        };
        ui.painter().rect_filled(dot, 7.0, fill);
        ui.painter().text(
            dot.center(),
            Align2::CENTER_CENTER,
            device
                .name
                .chars()
                .next()
                .unwrap_or('?')
                .to_uppercase()
                .to_string(),
            egui::FontId::proportional(13.0),
            egui::Color32::WHITE,
        );
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.label(
                RichText::new(format!("{} · {}", device.name, device.device))
                    .size(13.0)
                    .color(theme::text()),
            );
            let doing = match &device.watching {
                Some(what) if device.duration_secs > 0.0 => format!(
                    "{} {what} · {} of {}",
                    if device.paused { "Paused" } else { "Watching" },
                    theme::format_time(device.position_secs),
                    theme::format_time(device.duration_secs),
                ),
                Some(what) => format!("Watching {what}"),
                None if device.connected => "Looking through the library".to_owned(),
                None => format!("Last seen {}", ago(device.last_seen)),
            };
            ui.label(RichText::new(doing).size(11.5).color(theme::muted()));
        });
    });
}

/// "5 minutes ago", for a Unix time.
fn ago(at: u64) -> String {
    let secs = torrent::library::now_secs().saturating_sub(at);
    match secs {
        0..60 => "just now".to_owned(),
        60..3600 => format!("{} min ago", secs / 60),
        3600..86_400 => format!("{} h ago", secs / 3600),
        _ => format!("{} days ago", secs / 86_400),
    }
}

#[cfg(test)]
mod volume_tests {
    use super::*;

    #[test]
    fn floats_in_the_corner_of_the_old_window() {
        let window = Rect::from_min_size(egui::pos2(100.0, 50.0), vec2(1280.0, 800.0));
        assert_eq!(
            pop_out_position(window, POP_OUT_SIZE),
            egui::pos2(100.0 + 1280.0 - 480.0 - 24.0, 50.0 + 800.0 - 270.0 - 24.0)
        );
        // A window smaller than the float keeps its top left.
        let tiny = Rect::from_min_size(egui::pos2(10.0, 10.0), vec2(200.0, 100.0));
        assert_eq!(pop_out_position(tiny, POP_OUT_SIZE), egui::pos2(10.0, 10.0));
    }

    #[test]
    fn saves_the_volume_once_it_settles() {
        let start = Instant::now();
        let mut pending = VolumeSaver::default();
        let stored = (100.0, false);
        // Unchanged: nothing to save.
        assert_eq!(pending.observe(start, stored, stored), None);
        // Dragging: each new value restarts the wait.
        assert_eq!(pending.observe(start, (80.0, false), stored), None);
        let later = start + Duration::from_millis(500);
        assert_eq!(pending.observe(later, (60.0, false), stored), None);
        let settled = later + VolumeSaver::SETTLE;
        assert_eq!(
            pending.observe(settled, (60.0, false), stored),
            Some((60.0, false))
        );
        // Muting counts as a change too.
        let mut pending = VolumeSaver::default();
        assert_eq!(pending.observe(start, (100.0, true), stored), None);
        assert_eq!(
            pending.observe(start + VolumeSaver::SETTLE, (100.0, true), stored),
            Some((100.0, true))
        );
        // Moved back before it settled: nothing to save.
        let mut pending = VolumeSaver::default();
        assert_eq!(pending.observe(start, (70.0, false), stored), None);
        assert_eq!(
            pending.observe(start + VolumeSaver::SETTLE, stored, stored),
            None
        );
    }
}
