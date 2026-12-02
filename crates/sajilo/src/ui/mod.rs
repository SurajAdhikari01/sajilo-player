//! The Sajilo window: a top bar, then either the home screen or a title page.

mod charts;
mod discover;
mod home;
pub mod icons;
mod lab;
mod player_view;
pub mod theme;
mod title_page;
mod widgets;

use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, Align2, CentralPanel, Color32, Frame, Key, Layout, Panel, RichText, ScrollArea,
    Slider, TextEdit, ViewportCommand, Window, vec2,
};

use crate::video::VideoSurface;
use icons::Icon;
use libmpv2::Mpv;
use player_view::{PlayerAction, VideoFrame};
use tokio::sync::{mpsc, watch};
use torrent::catalog::CatalogItem;
use torrent::controller::{Command, Snapshot};
use torrent::library::Settings;
use torrent::subtitles::SubtitleQuery;

use theme::{ACCENT, BG, ERROR, MARGIN, MUTED};

/// Something the viewer did this frame, applied after drawing.
pub enum Action {
    Home,
    Open(String),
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
    AddFromCatalog {
        item: CatalogItem,
        play: bool,
    },
    /// The pointer is over an Archive card this frame.
    HoverCatalog(CatalogItem),
    SearchCatalog(String),
    UpdateSettings(Settings),
}

#[derive(PartialEq, Eq)]
enum Screen {
    Home,
    Title(String),
    /// An Archive title that was just clicked; its torrent is still loading.
    Pending(CatalogItem),
    Discover,
    Lab,
}

pub struct SajiloApp {
    commands: mpsc::Sender<Command>,
    snapshot: watch::Receiver<Snapshot>,
    screen: Screen,
    season: Option<u32>,
    search: String,
    discover_query: String,
    expanded: std::collections::HashSet<String>,
    add_open: bool,
    link: String,
    settings_draft: Option<Settings>,
    confirm_remove: Option<String>,
    toast: Option<(String, Instant)>,
    last_error_seen: Option<String>,
    mpv: Option<&'static Mpv>,
    video: Option<VideoSurface>,
    /// Pixel size the video was drawn at last frame; mpv renders at this size.
    render_px: [i32; 2],
    fullscreen: bool,
    last_playing: Option<(String, usize)>,
    /// Archive card under the pointer and since when, for hover preloading.
    hovering: Option<(String, Instant)>,
    preload_sent: std::collections::HashSet<String>,
    /// Open subtitle search panel and its query.
    subtitle_query: Option<SubtitleQuery>,
    thumbnails: crate::thumbnails::Thumbnailer,
    /// Ticked videos in the "Choose videos" window, for the torrent it shows.
    picking: Option<(String, std::collections::BTreeSet<usize>, String)>,
}

impl SajiloApp {
    pub fn new(
        commands: mpsc::Sender<Command>,
        snapshot: watch::Receiver<Snapshot>,
        mpv: Option<&'static Mpv>,
        video: Option<VideoSurface>,
    ) -> Self {
        Self {
            commands,
            snapshot,
            screen: Screen::Home,
            season: None,
            search: String::new(),
            discover_query: String::new(),
            expanded: std::collections::HashSet::new(),
            add_open: false,
            link: String::new(),
            settings_draft: None,
            confirm_remove: None,
            toast: None,
            last_error_seen: None,
            mpv,
            video,
            render_px: [1280, 720],
            fullscreen: false,
            last_playing: None,
            hovering: None,
            preload_sent: std::collections::HashSet::new(),
            subtitle_query: None,
            thumbnails: crate::thumbnails::Thumbnailer::new(),
            picking: None,
        }
    }

    fn set_fullscreen(&mut self, ctx: &egui::Context, on: bool) {
        if self.fullscreen != on {
            self.fullscreen = on;
            ctx.send_viewport_cmd(ViewportCommand::Fullscreen(on));
        }
    }

    fn send(&mut self, command: Command) {
        if let Err(e) = self.commands.try_send(command) {
            self.toast = Some((format!("Sajilo is busy, try again ({e})"), Instant::now()));
        }
    }

    fn apply(&mut self, ctx: &egui::Context, snap: &Snapshot, action: Action) {
        match action {
            Action::Home => self.screen = Screen::Home,
            Action::Open(id) => {
                self.screen = Screen::Title(id);
                self.season = None;
            }
            Action::OpenAndPlay(id) => {
                let episode = snap.shows.iter().find(|s| s.id == id).and_then(|s| {
                    theme::next_episode(s)
                        .or_else(|| s.episodes.first())
                        .map(|e| e.file_id)
                });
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
                self.set_fullscreen(ctx, false);
                self.send(Command::StopPlayback);
            }
            Action::Video(PlayerAction::ToggleFullscreen) => {
                self.set_fullscreen(ctx, !self.fullscreen);
            }
            Action::Video(PlayerAction::SearchSubtitles) => {
                let query = subtitle_query_for(snap);
                self.send(Command::SearchSubtitles(query.clone()));
                self.subtitle_query = Some(query);
            }
            Action::Video(PlayerAction::NextEpisode) => {
                if let Some((show, file_id)) = next_episode(snap) {
                    self.send(Command::Play { show, file_id });
                }
            }
            Action::Video(PlayerAction::Expand) => {
                if let Some((show, _)) = &snap.now_playing {
                    self.screen = Screen::Title(show.clone());
                }
            }
            Action::Play { show, file_id } => self.send(Command::Play { show, file_id }),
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
            Action::AddFromCatalog { item, play } => {
                self.preload_sent.insert(item.id.clone());
                if play {
                    self.screen = Screen::Pending(item.clone());
                } else {
                    self.toast = Some((
                        format!("Adding “{}” to My Library…", item.title),
                        Instant::now(),
                    ));
                }
                self.send(Command::AddFromCatalog { item, play });
            }
            Action::HoverCatalog(item) => {
                // Preload after a short, deliberate hover, once per item.
                const HOVER_DELAY: Duration = Duration::from_millis(350);
                match &self.hovering {
                    Some((id, since)) if *id == item.id => {
                        if since.elapsed() >= HOVER_DELAY
                            && self.preload_sent.insert(item.id.clone())
                        {
                            self.send(Command::Preload(item));
                        }
                    }
                    _ => self.hovering = Some((item.id, Instant::now())),
                }
            }
            Action::SearchCatalog(query) => self.send(Command::SearchCatalog(query)),
            Action::UpdateSettings(settings) => self.send(Command::UpdateSettings(settings)),
        }
    }

    fn add_link(&mut self, link: &str) {
        let link = link.trim().to_owned();
        if !link.is_empty() {
            self.send(Command::Add(link));
            self.add_open = false;
            self.screen = Screen::Home;
            self.search.clear();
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
        if screen == Screen::Discover {
            self.send(Command::LoadDiscover);
        }
        if screen == Screen::Home {
            self.search.clear();
        }
        self.screen = screen;
    }

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.add_space(28.0);
            // Logo: accent tile with a play glyph, then the wordmark.
            let (tile, tile_response) =
                ui.allocate_exact_size(vec2(38.0, 38.0), egui::Sense::click());
            ui.painter().rect_filled(tile, 10.0, ACCENT);
            ui.painter().text(
                tile.center(),
                Align2::CENTER_CENTER,
                icons::icon(Icon::Play),
                egui::FontId::proportional(20.0),
                Color32::WHITE,
            );
            let word = ui.add(
                egui::Label::new(
                    RichText::new("SAJILO")
                        .size(24.0)
                        .strong()
                        .extra_letter_spacing(2.0),
                )
                .sense(egui::Sense::click()),
            );
            if tile_response.clicked()
                || word
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
            {
                self.go(Screen::Home);
            }
            ui.add_space(44.0);
            for (label, screen) in [
                ("HOME", Screen::Home),
                ("DISCOVER", Screen::Discover),
                ("LAB", Screen::Lab),
            ] {
                let active = self.screen == screen
                    || (screen == Screen::Home && matches!(self.screen, Screen::Title(_)));
                let color = if active { Color32::WHITE } else { MUTED };
                let link = ui.add(
                    egui::Label::new(
                        RichText::new(label)
                            .size(14.5)
                            .strong()
                            .extra_letter_spacing(1.0)
                            .color(color),
                    )
                    .sense(egui::Sense::click()),
                );
                if active {
                    let r = link.rect;
                    ui.painter().line_segment(
                        [
                            r.left_bottom() + vec2(0.0, 6.0),
                            r.right_bottom() + vec2(0.0, 6.0),
                        ],
                        (2.0, ACCENT),
                    );
                }
                if link
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    self.go(screen);
                }
                ui.add_space(22.0);
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(MARGIN);
                let add = egui::Button::new(
                    RichText::new(icons::with_label(Icon::Plus, "ADD"))
                        .size(14.0)
                        .strong()
                        .extra_letter_spacing(1.0)
                        .color(Color32::WHITE),
                )
                .fill(ACCENT)
                .corner_radius(20)
                .min_size(vec2(96.0, 40.0));
                if ui.add(add).clicked() {
                    self.add_open = true;
                }
                ui.add_space(12.0);
                let search_width = (ui.available_width() - 40.0).clamp(200.0, 520.0);
                let search = ui.add(
                    TextEdit::singleline(&mut self.search)
                        .hint_text(icons::with_label(Icon::Search, " Search"))
                        .desired_width(search_width)
                        .margin(vec2(16.0, 11.0))
                        .background_color(theme::SURFACE),
                );
                if search.changed() && !self.search.is_empty() {
                    self.screen = Screen::Home;
                }
            });
        });
    }

    /// Icon rail on the left, with an accent bar next to the active page.
    fn sidebar(&mut self, ui: &mut egui::Ui) {
        ui.add_space(36.0);
        let items: [(Icon, &str, Option<Screen>); 5] = [
            (Icon::House, "Home", Some(Screen::Home)),
            (Icon::Compass, "Discover", Some(Screen::Discover)),
            (Icon::FlaskConical, "Lab", Some(Screen::Lab)),
            (Icon::CirclePlus, "Add a title", None),
            (Icon::Settings, "Settings", None),
        ];
        for (icon, tip, screen) in items {
            let icon = icons::icon(icon);
            let (rect, response) =
                ui.allocate_exact_size(vec2(ui.available_width(), 56.0), egui::Sense::click());
            let active = screen.as_ref().is_some_and(|s| {
                *s == self.screen || (*s == Screen::Home && matches!(self.screen, Screen::Title(_)))
            });
            if active {
                ui.painter().rect_filled(
                    egui::Rect::from_min_size(rect.left_top() + vec2(0.0, 12.0), vec2(4.0, 32.0)),
                    2.0,
                    ACCENT,
                );
            }
            let color = if active {
                ACCENT
            } else if response.hovered() {
                Color32::WHITE
            } else {
                MUTED
            };
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                icon,
                egui::FontId::proportional(22.0),
                color,
            );
            if response
                .on_hover_text(tip)
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                match (screen, tip) {
                    (Some(screen), _) => self.go(screen),
                    (None, "Settings") => {
                        if self.settings_draft.is_none() {
                            self.settings_draft = Some(self.snapshot.borrow().settings.clone());
                        }
                    }
                    (None, _) => self.add_open = true,
                }
            }
            ui.add_space(18.0);
        }
    }

    fn empty_state(&mut self, ui: &mut egui::Ui, snap: &Snapshot) {
        ui.add_space((ui.available_height() * 0.25).max(40.0));
        ui.vertical_centered(|ui| {
            if !snap.ready {
                ui.spinner();
                ui.label(RichText::new("Starting…").color(MUTED));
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
                .color(MUTED),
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
                if theme::secondary_button(ui, "Browse open films").clicked() {
                    self.screen = Screen::Discover;
                    self.send(Command::LoadDiscover);
                }
            });
        });
    }

    fn add_dialog(&mut self, ctx: &egui::Context) {
        if !self.add_open {
            return;
        }
        let mut open = true;
        let mut submit = None;
        Window::new("Add a title")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_TOP, [0.0, 120.0])
            .fixed_size([520.0, 0.0])
            .show(ctx, |ui| {
                ui.label(
                    RichText::new("Paste a magnet link or a link to a .torrent file.").color(MUTED),
                );
                ui.add_space(6.0);
                let field = ui.add(
                    TextEdit::singleline(&mut self.link)
                        .hint_text("magnet:?xt=urn:btih:…")
                        .desired_width(f32::INFINITY)
                        .margin(vec2(10.0, 8.0)),
                );
                field.request_focus();
                let entered = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if theme::primary_button(ui, "Add").clicked() || entered {
                        submit = Some(std::mem::take(&mut self.link));
                    }
                    if theme::secondary_button(ui, "Open .torrent file…").clicked()
                        && let Some(path) = rfd::FileDialog::new()
                            .add_filter("Torrent", &["torrent"])
                            .pick_file()
                    {
                        submit = Some(path.to_string_lossy().into_owned());
                    }
                });
                ui.add_space(4.0);
                ui.label(
                    RichText::new(
                        "Season packs work best: episodes are found by names like S01E02.",
                    )
                    .size(12.0)
                    .color(MUTED),
                );
            });
        if let Some(link) = submit {
            self.add_link(&link);
        }
        if !open || ctx.input(|i| i.key_pressed(Key::Escape)) {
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
                    .color(MUTED),
                );
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.add(
                        TextEdit::singleline(filter)
                            .hint_text("Filter by name or episode…")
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
                    if ui.button("Select all").clicked() {
                        picked.extend(visible.iter().copied());
                    }
                    if ui.button("Select none").clicked() {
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
                                    text = text.color(MUTED);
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
                                        RichText::new(theme::format_bytes(file.len)).color(MUTED),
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

    fn settings_window(&mut self, ctx: &egui::Context) {
        let Some(draft) = self.settings_draft.as_mut() else {
            return;
        };
        let before = draft.clone();
        let mut open = true;
        Window::new("Settings")
            .open(&mut open)
            .resizable(false)
            .collapsible(false)
            .anchor(Align2::CENTER_TOP, [0.0, 100.0])
            .show(ctx, |ui| {
                egui::Grid::new("settings")
                    .num_columns(2)
                    .spacing([20.0, 12.0])
                    .show(ui, |ui| {
                        ui.label("Download ahead");
                        ui.horizontal(|ui| {
                            ui.add_enabled(
                                !draft.prefetch_whole_show,
                                egui::DragValue::new(&mut draft.lookahead)
                                    .range(0..=10)
                                    .suffix(" episodes"),
                            );
                            ui.checkbox(&mut draft.prefetch_whole_show, "Whole show");
                        });
                        ui.end_row();

                        ui.label("Clean up");
                        ui.checkbox(
                            &mut draft.delete_watched,
                            "Delete episodes after watching them",
                        );
                        ui.end_row();

                        ui.label("Counts as watched at");
                        ui.add(
                            Slider::new(&mut draft.watched_threshold, 0.5..=1.0)
                                .custom_formatter(|v, _| format!("{:.0}%", v * 100.0)),
                        );
                        ui.end_row();

                        ui.label("Autoplay");
                        ui.checkbox(
                            &mut draft.autoplay_next,
                            "Play the next episode when one ends",
                        );
                        ui.end_row();

                        ui.label("Subtitle languages");
                        ui.vertical(|ui| {
                            ui.add(
                                TextEdit::singleline(&mut draft.subtitle_languages)
                                    .hint_text("en,eng")
                                    .desired_width(200.0),
                            );
                            ui.label(
                                RichText::new("Preferred first. Codes like en, es, ne.")
                                    .size(12.0)
                                    .color(MUTED),
                            );
                        });
                        ui.end_row();

                        ui.label("Audio languages");
                        ui.add(
                            TextEdit::singleline(&mut draft.audio_languages)
                                .hint_text("original")
                                .desired_width(200.0),
                        );
                        ui.end_row();

                        ui.label("Subtitle search");
                        ui.vertical(|ui| {
                            ui.add(
                                TextEdit::singleline(&mut draft.opensubtitles_api_key)
                                    .password(true)
                                    .hint_text("OpenSubtitles API key")
                                    .desired_width(300.0),
                            );
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("Free key from").size(12.0).color(MUTED));
                                ui.hyperlink_to(
                                    RichText::new("opensubtitles.com").size(12.0),
                                    "https://www.opensubtitles.com/en/consumers",
                                );
                            });
                        });
                        ui.end_row();

                        ui.label("Posters & descriptions");
                        ui.vertical(|ui| {
                            ui.add(
                                TextEdit::singleline(&mut draft.tmdb_api_key)
                                    .password(true)
                                    .hint_text("TMDB API key")
                                    .desired_width(300.0),
                            );
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("Free key from").size(12.0).color(MUTED));
                                ui.hyperlink_to(
                                    RichText::new("themoviedb.org").size(12.0),
                                    "https://www.themoviedb.org/settings/api",
                                );
                            });
                        });
                        ui.end_row();

                        ui.label("Download folder");
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                ui.monospace(draft.download_dir.display().to_string());
                                if ui.button("Change…").clicked()
                                    && let Some(dir) = rfd::FileDialog::new()
                                        .set_directory(&draft.download_dir)
                                        .pick_folder()
                                {
                                    draft.download_dir = dir;
                                }
                            });
                            ui.label(
                                RichText::new("Takes effect after Sajilo restarts.")
                                    .size(12.0)
                                    .color(MUTED),
                            );
                        });
                        ui.end_row();
                    });
            });
        let changed = self
            .settings_draft
            .as_ref()
            .filter(|d| **d != before)
            .cloned();
        if let Some(settings) = changed {
            self.send(Command::UpdateSettings(settings));
        }
        if !open {
            self.settings_draft = None;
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
                            .desired_width(250.0),
                    );
                    ui.add(
                        TextEdit::singleline(&mut query.languages)
                            .hint_text("en,es")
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
                    ui.colored_label(ERROR, error);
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
                                .color(Color32::WHITE)
                                .background_color(theme::SURFACE_HOVER);
                            ui.label(tag);
                            ui.vertical(|ui| {
                                ui.set_width(340.0);
                                let name = if hit.release.is_empty() {
                                    &hit.file_name
                                } else {
                                    &hit.release
                                };
                                ui.add(egui::Label::new(name).truncate());
                                let mut details = format!("{} downloads", hit.downloads);
                                if hit.hearing_impaired {
                                    details.push_str(" · hearing impaired");
                                }
                                ui.label(egui::RichText::new(details).size(11.5).color(MUTED));
                            });
                            if search.added == Some(hit.file_id) {
                                ui.label(
                                    egui::RichText::new(icons::with_label(Icon::Check, "Added"))
                                        .color(theme::GOOD),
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
                            .color(MUTED),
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
                    if ui.button("Remove and delete files").clicked() {
                        choice = Some(Some(true));
                    }
                    if ui.button("Remove, keep files").clicked() {
                        choice = Some(Some(false));
                    }
                    if ui.button("Cancel").clicked() {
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

    fn toasts(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        if snap.last_error != self.last_error_seen {
            self.last_error_seen.clone_from(&snap.last_error);
            if let Some(error) = &snap.last_error {
                self.toast = Some((error.clone(), Instant::now()));
            }
        }
        let mpv_warning = (snap.ready && !snap.player_ready && snap.last_error.is_none())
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
        egui::Area::new(egui::Id::NULL.with("sajilo-toast"))
            .anchor(Align2::RIGHT_BOTTOM, [-20.0, -20.0])
            .show(ctx, |ui| {
                Frame::new()
                    .fill(Color32::from_rgb(45, 30, 32))
                    .corner_radius(10)
                    .inner_margin(12)
                    .stroke((1.0, ERROR))
                    .show(ui, |ui| {
                        ui.set_max_width(420.0);
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(message).color(Color32::from_rgb(255, 200, 200)),
                                )
                                .wrap(),
                            );
                            if ui.small_button(icons::icon(Icon::X)).clicked() {
                                dismiss = true;
                            }
                        });
                    });
            });
        if dismiss {
            self.toast = None;
        }
    }
}

impl eframe::App for SajiloApp {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        ctx.request_repaint_after(Duration::from_millis(500));
        let snap = self.snapshot.borrow().clone();
        self.add_dropped_files(&ctx);
        if let Screen::Title(id) = &self.screen
            && !snap.shows.iter().any(|s| &s.id == id)
        {
            self.screen = Screen::Home;
        }

        // A clicked Archive title becomes a normal title page once its torrent is loaded.
        if let Screen::Pending(item) = &self.screen
            && let Some(show) = snap
                .shows
                .iter()
                .find(|s| s.source == item.torrent_url && !s.loading)
        {
            self.screen = Screen::Title(show.id.clone());
        }
        // Leave full screen when the video stops.
        if snap.now_playing != self.last_playing {
            if snap.now_playing.is_none() {
                self.set_fullscreen(&ctx, false);
            }
            self.last_playing.clone_from(&snap.now_playing);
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
        let has_next = next_episode(&snap).is_some();
        let texture = match (&mut self.video, &playing) {
            (Some(video), Some(_)) => video.texture(frame, self.render_px),
            _ => None,
        };
        if let (Some(mpv), Some(_)) = (self.mpv, &playing)
            && player_view::handle_keys(&ctx, mpv)
        {
            self.set_fullscreen(&ctx, !self.fullscreen);
        }
        if ctx.input(|i| i.key_pressed(Key::Escape))
            && !self.add_open
            && self.settings_draft.is_none()
        {
            if self.fullscreen {
                self.set_fullscreen(&ctx, false);
            } else {
                self.screen = Screen::Home;
            }
        }

        let mut actions = Vec::new();
        if let (true, Some(mpv)) = (self.fullscreen && playing.is_some(), self.mpv) {
            CentralPanel::no_frame()
                .frame(Frame::new().fill(Color32::BLACK))
                .show(ui, |ui| {
                    let size = ui.available_size();
                    let mut video = VideoFrame {
                        mpv,
                        texture,
                        render_px: &mut self.render_px,
                        thumbnails: &self.thumbnails,
                        pieces: &playing_pieces,
                        has_next,
                    };
                    actions.extend(
                        player_view::show(ui, &mut video, size, false, true)
                            .into_iter()
                            .map(Action::Video),
                    );
                });
            for action in actions {
                self.apply(&ctx, &snap, action);
            }
            self.toasts(&ctx, &snap);
            return;
        }

        Panel::top("top_bar")
            .frame(Frame::new().fill(BG).inner_margin(vec2(0.0, 22.0)))
            .show(ui, |ui| self.top_bar(ui));
        Panel::left("sidebar")
            .exact_size(84.0)
            .resizable(false)
            .frame(Frame::new().fill(BG))
            .show(ui, |ui| self.sidebar(ui));

        let playing_here = |screen: &Screen| matches!((screen, &playing), (Screen::Title(id), Some((show, _))) if id == show);
        let on_playing_page = playing_here(&self.screen);
        CentralPanel::no_frame()
            .frame(Frame::new().fill(BG))
            .show(ui, |ui| {
                if snap.shows.is_empty() && self.search.is_empty() && self.screen == Screen::Home {
                    self.empty_state(ui, &snap);
                    return;
                }
                let mpv = self.mpv;
                let render_px = &mut self.render_px;
                let season = &mut self.season;
                let search = &self.search;
                let expanded = &mut self.expanded;
                let discover_query = &mut self.discover_query;
                let thumbnails = &self.thumbnails;
                ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| match &self.screen {
                        Screen::Home => home::show(ui, &snap, search, expanded, &mut actions),
                        Screen::Discover => discover::show(ui, &snap, discover_query, &mut actions),
                        Screen::Lab => lab::show(ui, &snap, &mut actions),
                        Screen::Pending(item) => title_page::pending(ui, item, &snap, &mut actions),
                        Screen::Title(id) => {
                            if let Some(show) = snap.shows.iter().find(|s| &s.id == id) {
                                let mut video =
                                    mpv.filter(|_| on_playing_page).map(|mpv| VideoFrame {
                                        mpv,
                                        texture,
                                        render_px: &mut *render_px,
                                        thumbnails,
                                        pieces: &playing_pieces,
                                        has_next,
                                    });
                                title_page::show(ui, show, season, video.as_mut(), &mut actions);
                            }
                        }
                    });
            });

        // Mini player in the corner while browsing elsewhere.
        if let (Some(mpv), Some(_), false) = (self.mpv, &playing, on_playing_page) {
            egui::Area::new(egui::Id::NULL.with("sajilo-mini-player"))
                .anchor(Align2::RIGHT_BOTTOM, [-24.0, -24.0])
                .show(&ctx, |ui| {
                    let mut video = VideoFrame {
                        mpv,
                        texture,
                        render_px: &mut self.render_px,
                        thumbnails: &self.thumbnails,
                        pieces: &playing_pieces,
                        has_next,
                    };
                    actions.extend(
                        player_view::show(ui, &mut video, vec2(400.0, 225.0), true, false)
                            .into_iter()
                            .map(Action::Video),
                    );
                });
        }

        for action in actions {
            self.apply(&ctx, &snap, action);
        }
        self.add_dialog(&ctx);
        self.file_picker(&ctx, &snap);
        self.settings_window(&ctx);
        self.remove_dialog(&ctx, &snap);
        self.subtitle_window(&ctx, &snap);
        self.toasts(&ctx, &snap);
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
    }
}
