//! First-run 3-step Welcome Wizard for new users without configured sources.

use eframe::egui::{self, Align, Color32, Layout, RichText, Stroke, TextEdit, Ui, vec2};
use torrent::controller::{Command, Snapshot};
use torrent::iptv::IptvSource;
use torrent::planner::{DEFAULT_PROFILE, QualityProfile};

use super::Action;
use super::icons::{self, Icon};
use super::theme::{ACCENT, GOOD, MUTED, SURFACE};

const SURFACE_LIGHT: Color32 = Color32::from_rgb(30, 32, 42);
const CORNER: f32 = 12.0;

/// Persistent UI state for the 3-step onboarding wizard.
pub struct WelcomeState {
    pub step: usize,
    pub addon_url: String,
    pub addon_local: bool,
    pub iptv_enabled: bool,
    pub tv_country: Option<String>,
    pub imported_indexers: Vec<torrent::indexer::Indexer>,
    pub import_message: Option<String>,
    pub quality_choice: usize,
    pub cache_limit_gb: u32,
    pub completed: bool,
}

impl Default for WelcomeState {
    fn default() -> Self {
        Self {
            step: 0,
            addon_url: String::new(),
            addon_local: false,
            iptv_enabled: false,
            tv_country: None,
            imported_indexers: Vec::new(),
            import_message: None,
            quality_choice: 0,
            cache_limit_gb: 20,
            completed: false,
        }
    }
}

/// Renders the skippable 3-step onboarding flow.
pub fn show(ui: &mut Ui, state: &mut WelcomeState, snap: &Snapshot, actions: &mut Vec<Action>) {
    let width = (ui.available_width() - 64.0).clamp(360.0, 680.0);
    let indent = ((ui.available_width() - width) / 2.0).max(24.0);

    ui.add_space(36.0);
    ui.horizontal(|ui| {
        ui.add_space(indent);
        ui.vertical(|ui| {
            ui.set_width(width);

            ui.horizontal(|ui| {
                ui.label(RichText::new("Welcome to Sajilo").size(30.0).strong());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if super::theme::Btn::new("Skip setup", super::theme::Kind::Quiet).size(super::theme::Size::Small).show(ui).clicked() {
                        state.completed = true;
                        let mut settings = (*snap.settings).clone();
                        settings.onboarding_done = true;
                        actions.push(Action::UpdateSettings(settings));
                    }
                });
            });
            ui.add_space(6.0);
            ui.label(
                RichText::new("Set up where your shows come from, your preferred quality, and how much disk space to use.")
                    .size(14.0)
                    .color(MUTED),
            );
            ui.add_space(18.0);

            // Step indicator pills.
            ui.horizontal(|ui| {
                for (idx, label) in ["1. Sources", "2. Quality", "3. Storage"].iter().enumerate() {
                    let active = state.step == idx;
                    let fill = if active { ACCENT } else { SURFACE_LIGHT };
                    let text_color = if active { Color32::WHITE } else { MUTED };
                    egui::Frame::new()
                        .fill(fill)
                        .corner_radius(14.0)
                        .inner_margin(vec2(12.0, 6.0))
                        .show(ui, |ui| {
                            ui.label(RichText::new(*label).size(12.5).color(text_color).strong());
                        });
                    ui.add_space(8.0);
                }
            });
            ui.add_space(18.0);

            egui::Frame::new()
                .fill(SURFACE)
                .corner_radius(CORNER)
                .stroke(Stroke::new(1.0, Color32::from_white_alpha(20)))
                .inner_margin(24.0)
                .show(ui, |ui| match state.step {
                    0 => step_sources(ui, state, snap, actions),
                    1 => step_quality(ui, state),
                    _ => step_storage(ui, state),
                });

            ui.add_space(18.0);
            ui.horizontal(|ui| {
                if state.step > 0 && super::theme::Btn::new("Back", super::theme::Kind::Secondary).size(super::theme::Size::Large).show(ui).clicked() {
                    state.step -= 1;
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if state.step < 2 {
                        if super::theme::primary_button(ui, "Next").clicked() {
                            state.step += 1;
                        }
                    } else if super::theme::primary_button(ui, "Finish setup").clicked() {
                        finish_wizard(state, snap, actions);
                    }
                });
            });
        });
    });
}

fn step_sources(ui: &mut Ui, state: &mut WelcomeState, snap: &Snapshot, actions: &mut Vec<Action>) {
    ui.label(
        RichText::new("Where should Sajilo look for movies, shows, or channels?")
            .size(16.0)
            .strong(),
    );
    ui.add_space(4.0);
    ui.label(
        RichText::new(
            "Pick one or more below—you can always change or add more later in Settings.",
        )
        .size(13.0)
        .color(MUTED),
    );
    ui.add_space(14.0);

    // 1. Stremio Add-on URL
    ui.label(RichText::new("Stremio add-on URL").size(13.5).strong());
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.add(
            TextEdit::singleline(&mut state.addon_url)
                .hint_text("https://.../manifest.json")
                .desired_width((ui.available_width() - 100.0).max(180.0)),
        );
        let can_install = !state.addon_url.trim().is_empty() && snap.addons.busy.is_empty();
        if ui
            .add_enabled(can_install, egui::Button::new("Add"))
            .clicked()
        {
            actions.push(Action::Send(Command::InstallAddon {
                url: state.addon_url.trim().to_owned(),
                allow_local: state.addon_local,
            }));
            state.addon_url.clear();
        }
    });
    if !snap.addons.installed.is_empty() {
        ui.add_space(4.0);
        ui.label(
            RichText::new(format!("{} add-on(s) added.", snap.addons.installed.len()))
                .size(12.5)
                .color(GOOD),
        );
    }

    ui.add_space(14.0);
    ui.separator();
    ui.add_space(12.0);
    super::settings::stremio_import_block(ui, snap, actions);

    ui.add_space(14.0);
    ui.separator();
    ui.add_space(12.0);

    // 2. JSON indexer template import
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.label(
                RichText::new("Import a JSON indexer template")
                    .size(13.5)
                    .strong(),
            );
            ui.label(
                RichText::new("Load a shared .json search template file from your computer.")
                    .size(12.5)
                    .color(MUTED),
            );
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui
                .button(icons::with_label(Icon::Upload, "Import .json…"))
                .clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("JSON template", &["json"])
                    .pick_file()
            {
                match std::fs::read_to_string(&path) {
                    Ok(text) => match torrent::indexer::template::import(&text) {
                        Ok(indexers) => {
                            let count = indexers.len();
                            state.imported_indexers.extend(indexers);
                            state.import_message =
                                Some(format!("Ready to add {count} indexer(s)."));
                        }
                        Err(e) => {
                            state.import_message = Some(format!("Could not read template: {e}"));
                        }
                    },
                    Err(e) => {
                        state.import_message = Some(format!("Could not open file: {e}"));
                    }
                }
            }
        });
    });
    if let Some(msg) = &state.import_message {
        ui.add_space(4.0);
        ui.label(RichText::new(msg).size(12.5).color(MUTED));
    }

    ui.add_space(14.0);
    ui.separator();
    ui.add_space(12.0);

    // 3. iptv-org Live TV
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.label(
                RichText::new("Free Live TV (iptv-org directory)")
                    .size(13.5)
                    .strong(),
            );
            ui.label(
                RichText::new("Browse thousands of free public TV channels worldwide.")
                    .size(12.5)
                    .color(MUTED),
            );
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let label = if state.iptv_enabled {
                "Enabled ✓"
            } else {
                "Enable Live TV"
            };
            if super::theme::pill(ui, label, state.iptv_enabled).clicked() {
                state.iptv_enabled = !state.iptv_enabled;
            }
        });
    });
    if state.iptv_enabled {
        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("Your region (for Live TV):")
                    .size(12.5)
                    .color(MUTED),
            );
            for (code, label) in [
                (None, "All"),
                (Some("NP"), "Nepal"),
                (Some("US"), "US"),
                (Some("GB"), "UK"),
                (Some("IN"), "India"),
                (Some("CA"), "Canada"),
                (Some("AU"), "Australia"),
            ] {
                let selected = state.tv_country.as_deref() == code;
                if super::theme::pill(ui, label, selected).clicked() {
                    state.tv_country = code.map(str::to_owned);
                }
            }
        });
    }
}

fn step_quality(ui: &mut Ui, state: &mut WelcomeState) {
    ui.label(
        RichText::new("Pick your default streaming quality")
            .size(16.0)
            .strong(),
    );
    ui.add_space(4.0);
    ui.label(
        RichText::new("Sajilo picks the best match automatically. You can always pick another version on any title.")
            .size(13.0)
            .color(MUTED),
    );
    ui.add_space(14.0);

    let presets = [
        (
            "Balanced 1080p (Recommended)",
            "Sharp HD playback with reasonable file sizes and fast startup.",
        ),
        (
            "Best 4K HDR",
            "Prefers 2160p, HDR, and surround audio for large displays.",
        ),
        (
            "Data Saver 720p",
            "Compact files that start quickly and save bandwidth and storage.",
        ),
    ];
    for (idx, (title, desc)) in presets.iter().enumerate() {
        let selected = state.quality_choice == idx;
        let fill = if selected {
            Color32::from_rgba_unmultiplied(ACCENT.r(), ACCENT.g(), ACCENT.b(), 34)
        } else {
            SURFACE_LIGHT
        };
        let stroke = if selected {
            Stroke::new(1.5, ACCENT)
        } else {
            Stroke::new(1.0, Color32::from_white_alpha(18))
        };
        let resp = egui::Frame::new()
            .fill(fill)
            .stroke(stroke)
            .corner_radius(10.0)
            .inner_margin(14.0)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(*title).size(14.5).strong());
                ui.add_space(2.0);
                ui.label(RichText::new(*desc).size(12.5).color(MUTED));
            })
            .response
            .interact(egui::Sense::click());
        if resp.clicked() {
            state.quality_choice = idx;
        }
        ui.add_space(8.0);
    }
}

fn step_storage(ui: &mut Ui, state: &mut WelcomeState) {
    ui.label(
        RichText::new("How much disk space can Sajilo use for cached streams?")
            .size(16.0)
            .strong(),
    );
    ui.add_space(4.0);
    ui.label(
        RichText::new("Older watched files are cleaned up automatically once this limit is reached. Saved offline titles are kept.")
            .size(13.0)
            .color(MUTED),
    );
    ui.add_space(16.0);

    ui.horizontal(|ui| {
        for (gb, label) in [
            (10, "10 GB"),
            (20, "20 GB (Recommended)"),
            (50, "50 GB"),
            (0, "Unlimited"),
        ] {
            if super::theme::pill(ui, label, state.cache_limit_gb == gb).clicked() {
                state.cache_limit_gb = gb;
            }
            ui.add_space(6.0);
        }
    });
}

fn finish_wizard(state: &mut WelcomeState, snap: &Snapshot, actions: &mut Vec<Action>) {
    state.completed = true;
    let mut settings = (*snap.settings).clone();
    settings.onboarding_done = true;
    settings.cache_limit_gb = state.cache_limit_gb;
    settings.tv_country.clone_from(&state.tv_country);

    for idx in &state.imported_indexers {
        if !settings
            .indexers
            .iter()
            .any(|existing| existing.endpoint() == idx.endpoint())
        {
            settings.indexers.push(idx.clone());
        }
    }

    if state.iptv_enabled
        && !settings
            .iptv_sources
            .iter()
            .any(|s| matches!(s, IptvSource::IptvOrg))
    {
        settings.iptv_sources.push(IptvSource::IptvOrg);
    }

    let profile = preset_profile(state.quality_choice);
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

fn preset_profile(choice: usize) -> QualityProfile {
    match choice {
        1 => QualityProfile {
            id: DEFAULT_PROFILE.to_owned(),
            name: "Best 4K HDR".to_owned(),
            resolutions: ["2160p", "1080p", "720p"].map(str::to_owned).to_vec(),
            prefer_words: "HDR, DV, Atmos, x265".to_owned(),
            reject_words: "CAM, TS, HDCAM".to_owned(),
            ..QualityProfile::default()
        },
        2 => QualityProfile {
            id: DEFAULT_PROFILE.to_owned(),
            name: "Data Saver 720p".to_owned(),
            resolutions: ["720p", "480p", "1080p"].map(str::to_owned).to_vec(),
            max_size_mb: 2_500,
            reject_words: "CAM, TS, HDCAM, REMUX".to_owned(),
            ..QualityProfile::default()
        },
        _ => QualityProfile {
            id: DEFAULT_PROFILE.to_owned(),
            name: "Balanced 1080p".to_owned(),
            resolutions: ["1080p", "720p", "2160p"].map(str::to_owned).to_vec(),
            max_size_mb: 8_000,
            reject_words: "CAM, TS, HDCAM".to_owned(),
            ..QualityProfile::default()
        },
    }
}
