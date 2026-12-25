//! First run: one page, two questions (subtitle language, where videos come
//! from). Quality and disk space start on sensible defaults and live in
//! Settings.

use crate::ui::i18n::t;
use eframe::egui::{self, Align, Color32, Layout, RichText, Sense, Stroke, TextEdit, Ui, vec2};
use torrent::controller::{Command, Snapshot};
use torrent::iptv::IptvSource;
use torrent::local::{Folder, FolderKind};
use torrent::planner::{DEFAULT_PROFILE, QualityProfile};

use super::Action;
use super::icons::{self, Icon};
use super::theme::{self, ACCENT};

/// Disk space for streamed episodes until the viewer picks otherwise.
const DEFAULT_CACHE_GB: u32 = 20;

/// The languages offered as one-click choices, with the codes stored in
/// `subtitle_languages`.
const LANGUAGES: [(&str, &str); 10] = [
    ("English", "en,eng,english"),
    ("Nepali", "ne,nep,nepali"),
    ("Hindi", "hi,hin,hindi"),
    ("Spanish", "es,spa,spanish"),
    ("French", "fr,fre,fra,french"),
    ("German", "de,ger,deu,german"),
    ("Portuguese", "pt,por,portuguese"),
    ("Arabic", "ar,ara,arabic"),
    ("Japanese", "ja,jpn,japanese"),
    ("Korean", "ko,kor,korean"),
];

/// Where videos can come from, one card each.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    Stremio,
    AddonLink,
    Folder,
    LiveTv,
}

/// What the first-run page remembers while it is open.
pub struct WelcomeState {
    /// Set once the page has shown, so adding a source doesn't close it.
    pub showing: bool,
    pub completed: bool,
    /// Index into [`LANGUAGES`], or `None` for no subtitles.
    language: Option<usize>,
    open: Option<Source>,
    addon_url: String,
    iptv_enabled: bool,
    tv_country: Option<String>,
    /// A folder picked here instead of the default.
    download_dir: Option<std::path::PathBuf>,
}

impl Default for WelcomeState {
    fn default() -> Self {
        Self {
            showing: false,
            completed: false,
            language: Some(0),
            open: None,
            addon_url: String::new(),
            iptv_enabled: false,
            tv_country: None,
            download_dir: None,
        }
    }
}

/// Draws the first-run page.
pub fn show(ui: &mut Ui, state: &mut WelcomeState, snap: &Snapshot, actions: &mut Vec<Action>) {
    state.showing = true;
    let width = (ui.available_width() - 64.0).clamp(360.0, 620.0);
    let indent = ((ui.available_width() - width) / 2.0).max(24.0);

    ui.add_space(48.0);
    ui.horizontal(|ui| {
        ui.add_space(indent);
        ui.vertical(|ui| {
            ui.set_width(width);
            ui.label(
                RichText::new(t("Welcome to Sajilo"))
                    .size(30.0)
                    .strong()
                    .color(theme::text()),
            );
            ui.add_space(6.0);
            ui.label(
                RichText::new(t("Two quick questions, then you're watching."))
                    .size(15.0)
                    .color(theme::muted()),
            );
            ui.add_space(20.0);
            super::free_films::heading(ui);
            ui.add_space(8.0);
            let film = ui.horizontal_wrapped(super::free_films::buttons).inner;
            if let Some(play) = film {
                finish(state, snap, actions);
                actions.push(play);
            }
            ui.add_space(28.0);

            question(ui, "1", t("Subtitles in"));
            ui.add_space(10.0);
            languages(ui, state);
            ui.add_space(30.0);

            question(ui, "2", t("Where do your movies and series come from?"));
            ui.add_space(4.0);
            ui.label(
                RichText::new(t("Pick any. You can add more later in Settings → Sources."))
                    .size(13.0)
                    .color(theme::muted()),
            );
            ui.add_space(12.0);
            sources(ui, state, snap, actions);
            ui.add_space(24.0);
            save_to(ui, state, snap);
            ui.add_space(24.0);

            ui.horizontal(|ui| {
                let connected = connected_count(state, snap);
                let note = if connected == 0 {
                    t("Nothing added yet. You can browse now and add a source later.").to_owned()
                } else {
                    String::new()
                };
                // Room for the button: long words wrap instead of running under it.
                ui.allocate_ui(vec2((width - 160.0).max(120.0), 44.0), |ui| {
                    ui.label(RichText::new(note).size(12.5).color(theme::muted()));
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if theme::primary_button(ui, t("Start watching")).clicked() {
                        finish(state, snap, actions);
                    }
                });
            });
            ui.add_space(48.0);
        });
    });
}

/// Where downloads go, with a way to change it and to open it.
fn save_to(ui: &mut Ui, state: &mut WelcomeState, snap: &Snapshot) {
    let dir = state
        .download_dir
        .clone()
        .unwrap_or_else(|| snap.settings.download_dir.clone());
    egui::Frame::new()
        .fill(theme::surface())
        .corner_radius(theme::RADIUS_MD)
        .inner_margin(vec2(14.0, 10.0))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(icons::icon(Icon::FolderOpen))
                        .size(16.0)
                        .color(theme::muted()),
                );
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new(t("Downloads are saved to"))
                            .size(12.5)
                            .color(theme::muted()),
                    );
                    ui.label(
                        RichText::new(crate::logging::short_path(&dir))
                            .size(14.0)
                            .color(theme::text()),
                    )
                    .on_hover_text(dir.display().to_string());
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if theme::Btn::new(t("Change…"), theme::Kind::Secondary)
                        .size(theme::Size::Small)
                        .show(ui)
                        .clicked()
                        && let Some(picked) =
                            rfd::FileDialog::new().set_directory(&dir).pick_folder()
                    {
                        state.download_dir = Some(picked);
                    }
                    if theme::Btn::new(
                        crate::logging::show_in_file_manager(),
                        theme::Kind::Secondary,
                    )
                    .size(theme::Size::Small)
                    .show(ui)
                    .clicked()
                    {
                        crate::logging::open_folder(&dir);
                    }
                });
            });
        });
}

/// A numbered question heading.
fn question(ui: &mut Ui, number: &str, text: &str) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::hover());
        ui.painter().circle_filled(rect.center(), 12.0, ACCENT);
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            number,
            egui::FontId::proportional(13.0),
            Color32::WHITE,
        );
        ui.add_space(4.0);
        ui.label(RichText::new(text).size(17.0).strong().color(theme::text()));
    });
}

fn languages(ui: &mut Ui, state: &mut WelcomeState) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        for (i, (name, _)) in LANGUAGES.iter().enumerate() {
            if theme::pill(ui, name, state.language == Some(i)).clicked() {
                state.language = Some(i);
            }
        }
        if theme::pill(ui, t("No subtitles"), state.language.is_none()).clicked() {
            state.language = None;
        }
    });
}

fn sources(ui: &mut Ui, state: &mut WelcomeState, snap: &Snapshot, actions: &mut Vec<Action>) {
    let addons = snap.addons.installed.len();
    let folders = snap.settings.folders.len();
    let cards = [
        (
            Source::Stremio,
            Icon::Download,
            "I use Stremio",
            t("Bring over your add-ons, library and where you left off."),
            (addons > 0).then(|| plural(addons, "add-on")),
        ),
        (
            Source::AddonLink,
            Icon::Plus,
            "I have an add-on link",
            t("Paste a link that ends in manifest.json."),
            None,
        ),
        (
            Source::Folder,
            Icon::FolderOpen,
            t("Videos on this computer"),
            t("Pick a folder; Sajilo finds the movies and series inside."),
            (folders > 0).then(|| plural(folders, "folder")),
        ),
        (
            Source::LiveTv,
            Icon::Tv,
            t("Free live TV"),
            t("Thousands of public channels from around the world."),
            state.iptv_enabled.then(|| t("On").to_owned()),
        ),
    ];
    for (source, icon, title, line, done) in cards {
        let open = state.open == Some(source);
        if card(ui, icon, title, line, done.as_deref(), open) {
            state.open = if open { None } else { Some(source) };
        }
        if open {
            egui::Frame::new()
                .inner_margin(egui::Margin {
                    left: 50,
                    right: 16,
                    top: 4,
                    bottom: 14,
                })
                .show(ui, |ui| match source {
                    Source::Stremio => super::settings::stremio_import_block(ui, snap, actions),
                    Source::AddonLink => addon_link(ui, state, snap, actions),
                    Source::Folder => folder(ui, actions),
                    Source::LiveTv => live_tv(ui, state),
                });
        }
        ui.add_space(8.0);
    }
}

/// One source card; true when clicked.
fn card(ui: &mut Ui, icon: Icon, title: &str, line: &str, done: Option<&str>, open: bool) -> bool {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(vec2(width, 62.0), Sense::click());
    let response = crate::ui::access::button(response, title);
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let painter = ui.painter();
    let stroke = if open || response.hovered() {
        Stroke::new(1.0, ACCENT)
    } else {
        Stroke::new(1.0, theme::border())
    };
    painter.rect(rect, 12, theme::surface(), stroke, egui::StrokeKind::Inside);
    let mid = rect.center().y;
    painter.text(
        egui::pos2(rect.left() + 18.0, mid),
        egui::Align2::LEFT_CENTER,
        icons::icon(icon),
        egui::FontId::proportional(18.0),
        ACCENT,
    );
    painter.text(
        egui::pos2(rect.left() + 50.0, mid - 10.0),
        egui::Align2::LEFT_CENTER,
        title,
        egui::FontId::proportional(15.0),
        theme::text(),
    );
    painter.text(
        egui::pos2(rect.left() + 50.0, mid + 11.0),
        egui::Align2::LEFT_CENTER,
        line,
        egui::FontId::proportional(12.5),
        theme::muted(),
    );
    let right = egui::pos2(rect.right() - 18.0, mid);
    if let Some(done) = done {
        painter.text(
            right,
            egui::Align2::RIGHT_CENTER,
            format!("{}  {done}", icons::icon(Icon::Check)),
            egui::FontId::proportional(13.0),
            theme::good(),
        );
    } else {
        painter.text(
            right,
            egui::Align2::RIGHT_CENTER,
            icons::icon(if open {
                Icon::ChevronDown
            } else {
                Icon::ChevronRight
            }),
            egui::FontId::proportional(15.0),
            theme::muted(),
        );
    }
    response.clicked()
}

fn addon_link(ui: &mut Ui, state: &mut WelcomeState, snap: &Snapshot, actions: &mut Vec<Action>) {
    ui.horizontal(|ui| {
        ui.add(
            TextEdit::singleline(&mut state.addon_url)
                .hint_text(t("https://…/manifest.json"))
                .desired_width((ui.available_width() - 80.0).max(160.0)),
        );
        let busy = !snap.addons.busy.is_empty();
        let can_add = !state.addon_url.trim().is_empty() && !busy;
        let label = if busy { "Adding…" } else { t("Add") };
        if ui.add_enabled(can_add, egui::Button::new(label)).clicked() {
            actions.push(Action::Send(Command::InstallAddon {
                url: state.addon_url.trim().to_owned(),
                allow_local: false,
            }));
            state.addon_url.clear();
        }
    });
    for addon in &snap.addons.installed {
        ui.label(
            RichText::new(format!("{}  {}", icons::icon(Icon::Check), addon.name))
                .size(12.5)
                .color(theme::good()),
        );
    }
}

fn folder(ui: &mut Ui, actions: &mut Vec<Action>) {
    let pick = theme::Btn::new(
        &icons::with_label(Icon::FolderOpen, t("Choose a folder…")),
        theme::Kind::Secondary,
    )
    .size(theme::Size::Small)
    .show(ui);
    if pick.clicked()
        && let Some(path) = rfd::FileDialog::new().pick_folder()
    {
        actions.push(Action::Send(Command::AddFolder(Folder {
            path,
            kind: FolderKind::Mixed,
        })));
        actions.push(Action::Send(Command::ScanFolders));
    }
}

fn live_tv(ui: &mut Ui, state: &mut WelcomeState) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        let label = if state.iptv_enabled {
            t("On")
        } else {
            "Turn on"
        };
        if theme::pill(ui, label, state.iptv_enabled).clicked() {
            state.iptv_enabled = !state.iptv_enabled;
        }
    });
    if state.iptv_enabled {
        ui.add_space(8.0);
        ui.label(
            RichText::new(t("Channels from"))
                .size(12.5)
                .color(theme::muted()),
        );
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            for (code, label) in [
                (None, "Everywhere"),
                (Some("NP"), "Nepal"),
                (Some("US"), "US"),
                (Some("GB"), "UK"),
                (Some("IN"), "India"),
                (Some("CA"), "Canada"),
                (Some("AU"), "Australia"),
            ] {
                let selected = state.tv_country.as_deref() == code;
                if theme::pill(ui, label, selected).clicked() {
                    state.tv_country = code.map(str::to_owned);
                }
            }
        });
    }
}

fn plural(count: usize, noun: &str) -> String {
    if count == 1 {
        format!("1 {noun}")
    } else {
        format!("{count} {noun}s")
    }
}

fn connected_count(state: &WelcomeState, snap: &Snapshot) -> usize {
    snap.addons.installed.len()
        + snap.settings.folders.len()
        + snap.settings.indexers.len()
        + usize::from(state.iptv_enabled)
}

fn finish(state: &mut WelcomeState, snap: &Snapshot, actions: &mut Vec<Action>) {
    state.completed = true;
    let mut settings = (*snap.settings).clone();
    settings.onboarding_done = true;
    settings.cache_limit_gb = DEFAULT_CACHE_GB;
    settings.tv_country.clone_from(&state.tv_country);
    if let Some(dir) = state.download_dir.take() {
        settings.download_dir = dir;
    }
    settings.subtitle_languages = state
        .language
        .and_then(|i| LANGUAGES.get(i))
        .map_or_else(String::new, |(_, codes)| (*codes).to_owned());
    if state.iptv_enabled
        && !settings
            .iptv_sources
            .iter()
            .any(|s| matches!(s, IptvSource::IptvOrg))
    {
        settings.iptv_sources.push(IptvSource::IptvOrg);
    }
    let profile = balanced_profile();
    if let Some(existing) = settings
        .profiles
        .iter_mut()
        .find(|p| p.id == DEFAULT_PROFILE)
    {
        *existing = profile;
    } else {
        settings.profiles.insert(0, profile);
    }
    actions.push(Action::UpdateSettings(settings));
    if state.iptv_enabled {
        actions.push(Action::Send(Command::LoadIptv { refresh: false }));
    }
    actions.push(Action::Send(Command::LoadDiscover));
}

/// 1080p first, capped at 8 GB, no cam rips: right for most screens and links.
fn balanced_profile() -> QualityProfile {
    QualityProfile {
        id: DEFAULT_PROFILE.to_owned(),
        name: "Balanced 1080p".to_owned(),
        resolutions: ["1080p", "720p", "2160p"].map(str::to_owned).to_vec(),
        max_size_mb: 8_000,
        reject_words: "CAM, TS, HDCAM".to_owned(),
        ..QualityProfile::default()
    }
}

#[cfg(test)]
mod tests {
    use super::{LANGUAGES, plural};

    #[test]
    fn every_language_lists_its_two_letter_code_first() {
        for (name, codes) in LANGUAGES {
            let first = codes.split(',').next().unwrap_or_default();
            assert_eq!(first.len(), 2, "{name}");
            assert!(codes.contains(&name.to_lowercase()), "{name}");
        }
    }

    #[test]
    fn counts_read_naturally() {
        assert_eq!(plural(1, "folder"), "1 folder");
        assert_eq!(plural(3, "add-on"), "3 add-ons");
    }
}
