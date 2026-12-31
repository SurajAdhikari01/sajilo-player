//! The Sajilo window: a top bar, then either the home screen or a title page.

mod access;
mod addon_link;
mod app_menu;
mod big_screen;
mod calendar;
mod carousel;
mod charts;
mod detail;
mod discover;
mod downloads;
mod episode_tile;
mod error_fix;
mod filters;
mod flight;
mod following;
#[cfg(test)]
mod frame_bench;
mod free_films;
mod genre;
mod history;
mod home;
mod i18n;
pub mod icons;
mod launch;
mod library;
mod player_menu;
mod player_view;
mod posters;
mod profiles;
mod queue;
mod review;
mod scroll_lock;
mod search;
mod search_bar;
mod settings;
mod settings_index;
mod sleep;
mod speed_page;
mod splash;
pub mod stats;
mod stream_picker;
pub mod theme;
mod title_page;
mod together;
mod tonight;
mod tv;
mod tv_guide;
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
use player_view::{PlayerAction, VideoFrame};
use tokio::sync::{mpsc, watch};
use torrent::controller::{Command, Snapshot};
use torrent::library::Settings;
use torrent::remote::Remote;
use torrent::subtitles::SubtitleQuery;

use theme::{ACCENT, MARGIN};

mod actions;
mod dialogs;
mod frame;
mod notices;
mod palette;
use frame::{
    VolumeSaver, dim_picture, local_key_matches, now_playing_info, playing_title_id,
    subtitle_query_for, timer_card,
};
use queue::next_episode;
mod window;
use window::PopOut;
mod chrome;
mod devices;
pub use devices::*;

/// Set by View → Search to focus the search field.
const OPEN_PALETTE: &str = "menu-open-palette";
/// Where Help → Report a Problem goes.
/// Where Sajilo lives.
const PROJECT_URL: &str = "https://github.com/SurajAdhikari01/sajilo-player";
const REPORT_URL: &str = "https://github.com/SurajAdhikari01/sajilo-player/issues/new";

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
    /// Show a title's details over the page it was found on.
    Peek(Box<torrent::discovery::TitleCard>),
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
    /// The mode before the current move.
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
        if theme::reduce_motion() {
            return 1.0;
        }
        ((now - self.start) / MOVE_SECS).clamp(0.0, 1.0) as f32
    }

    /// Puts the video where it was going, for a move something else makes.
    const fn land(&mut self) {
        self.start = f64::NEG_INFINITY;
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

    /// Whether the video goes from its page into full screen. The page stays as
    /// it was, and the growing video covers it.
    fn leaves_page(&self) -> bool {
        self.mode == Some(VideoMode::Full) && self.previous == Some(VideoMode::Page)
    }

    /// The closed video's last spot and how far its fade-out is (0–1), while it lasts.
    #[expect(clippy::cast_possible_truncation, reason = "a fraction in 0..=1")]
    fn closing(&self, now: f64) -> Option<(Rect, f32)> {
        let (rect, at) = self.closed.filter(|_| !theme::reduce_motion())?;
        let t = (now - at) / 0.25;
        (t < 1.0).then_some((rect, t.max(0.0) as f32))
    }
}

/// Cubic ease-in-out: starts and lands gently, so big moves (into full screen) do
/// not jump on their first frame.
/// How long a page takes to fade in after switching to it.
const PAGE_FADE_SECS: f32 = 0.18;
/// How far it rises as it does.
const PAGE_RISE: f32 = 12.0;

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
    /// Stats: the last days, a year or everything watched.
    Review,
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
            Self::Review => "review".to_owned(),
        }
    }
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "independent window flags, each set by its own control"
)]
pub struct SajiloApp {
    /// The sidebar is open over the player's page (see `app_menu`).
    app_menu: bool,
    /// Where the toolbar's menu button is: the open menu keeps one there to close it.
    app_menu_at: Rect,
    /// The cursor was in the search box last frame (see `search_bar`).
    search_typing: bool,
    /// The search page was open last frame.
    search_open: bool,
    /// One direction per scroll gesture (see `scroll_lock`).
    scroll_lock: scroll_lock::ScrollLock,
    /// Game controllers, listened to from the first frame on.
    gamepads: Option<crate::gamepad::Gamepads>,
    /// Big-screen mode as last applied to the window.
    big_screen: Option<bool>,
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
    /// The title whose details show over the page.
    peek: Option<torrent::discovery::TitleCard>,
    /// The title whose page is open, since when, and when it was last kept warm.
    warming: Option<(String, Instant, Instant)>,
    /// The ⌘K box.
    palette: palette::Palette,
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
    look: Option<(f32, bool, bool, bool)>,
    /// The app icon, for the top bar.
    logo: Option<egui::TextureHandle>,
    /// The picture fit last given to mpv.
    applied_fit: Option<torrent::library::VideoFit>,
    add_open: bool,
    link: String,
    settings_draft: Option<Settings>,
    /// The `settings_rev` that copy was made at.
    settings_rev: u32,
    confirm_remove: Option<String>,
    toast: Option<(String, Instant)>,
    /// The controller's notice shown last, and since when.
    notice_seen: Option<(u64, Instant)>,
    notice_dismissed: Option<u64>,
    mpv_warning_dismissed: bool,
    last_error_seen: Option<String>,
    mpv: Option<&'static Remote>,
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
    /// The window is on its way in or out of full screen, on a Mac.
    zoom: Option<window::Zoom>,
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
    updater: crate::updater::Updater,
    welcome: welcome::WelcomeState,
    history: history::History,
    /// Titles opened lately, so Back can open them again.
    opened: Vec<torrent::discovery::TitleCard>,
    stats_for_nerds: bool,
    /// Pending window close while macOS exits native full screen first.
    closing: Option<Instant>,
    /// The window was closed while a TV plays: what to do is being asked.
    quit_asked: bool,
    /// The viewer chose to stop the TV and quit.
    quit_anyway: bool,
    /// The opening, until it has played.
    splash: Option<splash::Splash>,
}

impl SajiloApp {
    pub fn new(
        commands: mpsc::Sender<Command>,
        snapshot: watch::Receiver<std::sync::Arc<Snapshot>>,
        mpv: Option<&'static Remote>,
        player_state: Option<watch::Receiver<torrent::player::PlayerState>>,
        video: Option<VideoSurface>,
        inbox: Option<crate::single_instance::Inbox>,
        media: Option<crate::media_controls::MediaKeys>,
    ) -> Self {
        // Home opens first; start fetching its browse rows.
        let _full_queue_is_retried_on_next_visit = commands.try_send(Command::LoadDiscover);
        Self {
            scroll_lock: scroll_lock::ScrollLock::default(),
            gamepads: None,
            big_screen: None,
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
            peek: None,
            warming: None,
            palette: palette::Palette::default(),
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
            settings_rev: 0,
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
            app_menu: false,
            app_menu_at: Rect::NOTHING,
            search_typing: false,
            search_open: false,
            last_playing: None,
            subtitle_query: None,
            thumbnails: crate::thumbnails::Thumbnailer::new(),
            picking: None,
            motion: Motion::default(),
            window_made_fullscreen: false,
            zoom: None,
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
            history: history::History::default(),
            opened: Vec::new(),
            stats_for_nerds: false,
            closing: None,
            quit_asked: false,
            quit_anyway: false,
            splash: Some(splash::Splash::default()),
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
                        i18n::t("That link has no add-ons Sajilo can add.").to_owned(),
                        Instant::now(),
                    ));
                } else {
                    self.addon_offer = Some(urls);
                }
            }
            Some(DeepLink::Party(_)) => {
                self.toast = Some((
                    i18n::t("Watch parties aren't in this version of Sajilo yet.").to_owned(),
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
            source: "a link".to_owned(),
            ..torrent::discovery::TitleCard::default()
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
                mpv.set_property("time-pos", at);
            }
            self.link_watch = None;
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
    /// Game controllers speak through the keys.
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        self.scroll_lock.apply(raw_input);
        self.take_presses(ctx, raw_input);
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let started = Instant::now();
        let cpu_before = stats::thread_cpu();
        self.draw(ui, frame);
        self.knock_prompt(ui.ctx());
        if let Some(splash) = &mut self.splash {
            let loaded = {
                let snap = self.snapshot.borrow();
                snap.ready || !snap.titles.is_empty()
            };
            if splash.show(ui.ctx(), loaded) {
                self.splash = None;
            }
        }
        if started.duration_since(self.images_checked) >= IMAGE_CHECK_EVERY {
            self.images_checked = started;
            let held = crate::artwork::loaded_bytes(ui.ctx());
            if held > crate::artwork::LOADED_BUDGET
                && self.images_dropped_on.as_ref() != Some(&self.screen)
            {
                tracing::info!(mib = held / (1024 * 1024), "dropping loaded images");
                if !crate::artwork::drop_unused(ui.ctx()) {
                    // Everything held is on this page: once is enough for it.
                    self.images_dropped_on = Some(self.screen.clone());
                    ui.ctx().forget_all_images();
                }
            }
        }
        let took = started.elapsed();
        stats::record_frame(ui.ctx(), took);
        // Taken every frame, so it is this frame's.
        let video_ms = self.video.as_mut().map(|v| v.take_last_draw().as_millis());
        if cfg!(debug_assertions) {
            let ctx = ui.ctx();
            let readout = egui::Id::NULL.with("frame-readout-on");
            if ctx.input(|i| i.key_pressed(egui::Key::F12)) {
                let on = ctx.data(|d| d.get_temp::<bool>(readout).unwrap_or(false));
                ctx.data_mut(|d| d.insert_temp(readout, !on));
            }
            if ctx.data(|d| d.get_temp::<bool>(readout).unwrap_or(false)) {
                stats::paint_frame_readout(ctx);
            }
        }
        if took > SLOW_FRAME {
            // Much less CPU time than time passed means the frame sat waiting:
            // for the disk, for memory to come back from swap, or for a lock.
            let cpu_ms = cpu_before
                .zip(stats::thread_cpu())
                .map(|(before, after)| after.saturating_sub(before).as_millis());
            tracing::warn!(
                ms = took.as_millis(),
                ?cpu_ms,
                ?video_ms,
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
    }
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

/// The window's smallest size normally, as `main.rs` sets it.
const WINDOW_MIN: egui::Vec2 = egui::Vec2::new(900.0, 560.0);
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

/// What the player's page of `id` is about: the torrent, or, for a video that is
/// still starting or plays from a link or a file, the title it belongs to.
fn player_page_show(
    launch: Option<&launch::Launch>,
    snap: &Snapshot,
    id: &str,
) -> Option<torrent::controller::ShowView> {
    if let Some(show) = snap.shows.iter().find(|s| s.id == id) {
        return Some(show.clone());
    }
    if let Some(l) = launch {
        return Some(show_without_torrent(
            snap,
            &l.title_id,
            &l.video_key,
            &l.name,
            &l.detail,
        ));
    }
    let (title, key) = snap.now_playing_direct.as_ref().filter(|(t, _)| t == id)?;
    let name = snap.titles.iter().find(|t| &t.id == title)?.name.as_str();
    Some(show_without_torrent(snap, title, key, name, name))
}

/// Only the episode playing is in it; the list beside the video adds the rest,
/// with what was watched (see `queue::whole_series`).
fn show_without_torrent(
    snap: &Snapshot,
    title_id: &str,
    video_key: &str,
    name: &str,
    detail: &str,
) -> torrent::controller::ShowView {
    let number = torrent::library::parse_episode_key(video_key);
    let title = snap.detail.title.as_ref().filter(|t| t.id == title_id);
    let meta = title.and_then(|t| t.metadata.as_ref());
    let progress = title.and_then(|t| t.progress.get(video_key));
    let episodes = number.map_or_else(Vec::new, |(s, e)| {
        let this = meta.and_then(|m| m.episode(s, e));
        vec![torrent::controller::EpisodeView {
            file_id: queue::ELSEWHERE,
            label: format!("S{s:02}E{e:02}"),
            file_name: detail.to_owned(),
            season: Some(s),
            episode: Some(e),
            title: this.map(|ep| ep.name.clone()).filter(|n| !n.is_empty()),
            overview: this.map(|ep| ep.overview.clone()).filter(|o| !o.is_empty()),
            still_url: this.and_then(|ep| ep.still_url.clone()),
            runtime_mins: this.and_then(|ep| ep.runtime),
            watched: progress.is_some_and(|p| p.watched),
            position_secs: progress.map_or(0.0, |p| p.position_secs),
            duration_secs: progress.map_or(0.0, |p| p.duration_secs),
            playing: true,
            ..torrent::controller::EpisodeView::default()
        }]
    });
    torrent::controller::ShowView {
        id: title_id.to_owned(),
        title_id: Some(title_id.to_owned()),
        name: name.to_owned(),
        title: name.to_owned(),
        is_series: number.is_some(),
        overview: meta.map(|m| m.overview.clone()).unwrap_or_default(),
        poster_url: meta.and_then(|m| m.poster_url.clone()),
        backdrop_url: meta.and_then(|m| m.backdrop_url.clone()),
        loading: true,
        episodes,
        ..torrent::controller::ShowView::default()
    }
}

/// Whether the player's page `id` is of the video playing.
fn plays_on(snap: &Snapshot, id: &str) -> bool {
    snap.now_playing
        .as_ref()
        .is_some_and(|(show, _)| show == id)
        || snap
            .now_playing_direct
            .as_ref()
            .is_some_and(|(title, _)| title == id)
}

#[cfg(test)]
mod motion_tests {
    use super::{Motion, VideoMode};

    #[test]
    fn a_landed_video_is_where_it_was_going_at_once() {
        let mut motion = Motion::default();
        motion.update(Some(VideoMode::Page), 0.0);
        motion.update(Some(VideoMode::Full), 10.0);
        assert!(motion.moving(10.0));
        motion.land();
        assert!(!motion.moving(10.0));
        let screen = eframe::egui::Rect::from_min_size(
            eframe::egui::Pos2::ZERO,
            eframe::egui::vec2(800.0, 500.0),
        );
        assert_eq!(motion.place(screen, 10.0), (screen, 1.0));
    }

    #[test]
    fn the_page_stays_behind_a_video_going_full_screen() {
        let mut motion = Motion::default();
        motion.update(Some(VideoMode::Page), 0.0);
        assert!(!motion.leaves_page());
        motion.update(Some(VideoMode::Full), 10.0);
        assert!(motion.leaves_page());
        motion.update(Some(VideoMode::Page), 20.0);
        assert!(!motion.leaves_page());
        // From the corner there is no such page: what was open stays.
        motion.update(Some(VideoMode::Mini), 30.0);
        motion.update(Some(VideoMode::Full), 40.0);
        assert!(!motion.leaves_page());
    }
}

#[cfg(test)]
mod volume_tests {
    use super::window::{POP_OUT_SIZE, pop_out_position};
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
