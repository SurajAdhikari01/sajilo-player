//! The Settings page: grouped cards of rows, each a title and a short explanation
//! on the left with its control on the right. Changes apply as soon as they are made.

use eframe::egui::{
    self, Align, Color32, FontId, Layout, RichText, Sense, TextEdit, Ui, pos2, vec2,
};
use torrent::library::Settings;

use super::icons::{self, Icon};
use super::theme::{self, ACCENT, GOOD, MARGIN, MUTED, SURFACE};

/// Widest the settings column grows, so rows stay easy to scan on big screens.
const MAX_WIDTH: f32 = 920.0;

pub fn show(ui: &mut Ui, draft: &mut Settings) {
    let width = 2.0f32.mul_add(-MARGIN, ui.available_width()).min(MAX_WIDTH);
    ui.add_space(28.0);
    // Centred on wide windows.
    let indent = ((ui.available_width() - width) / 2.0).max(MARGIN);
    ui.horizontal(|ui| {
        ui.add_space(indent);
        ui.vertical(|ui| {
            ui.set_width(width);
            ui.label(RichText::new("Settings").size(30.0).strong());
            ui.label(RichText::new("Changes are saved as you make them.").size(14.0).color(MUTED));
            ui.add_space(24.0);

            section(ui, width, Icon::Play, "Playback", |ui| {
                row(ui, "Autoplay", "Start the next episode when one ends.", |ui| {
                    switch(ui, &mut draft.autoplay_next);
                });
                divider(ui);
                row(ui, "Counts as watched at", "After this much of an episode, it is marked watched.", |ui| {
                    ui.label(RichText::new(format!("{:.0}%", draft.watched_threshold * 100.0)).size(14.0).strong());
                    ui.add(egui::Slider::new(&mut draft.watched_threshold, 0.5..=1.0).show_value(false));
                });
            });

            section(ui, width, Icon::Download, "Downloads", |ui| {
                row(ui, "Download the whole show", "Fetch every episode in the background.", |ui| {
                    switch(ui, &mut draft.prefetch_whole_show);
                });
                divider(ui);
                row(ui, "Download ahead", "Episodes to fetch after the one you are on. Each show can override this from its ⋯ menu.", |ui| {
                    ui.add_enabled_ui(!draft.prefetch_whole_show, |ui| stepper(ui, &mut draft.lookahead, 0, 10));
                });
                divider(ui);
                row(ui, "Clean up watched episodes", "Delete an episode's file once you have watched it.", |ui| {
                    switch(ui, &mut draft.delete_watched);
                });
                divider(ui);
                row(ui, "Download folder", "Takes effect after Sajilo restarts.", |ui| {
                    if ui.button(icons::with_label(Icon::FolderOpen, "Change…")).clicked()
                        && let Some(dir) = rfd::FileDialog::new().set_directory(&draft.download_dir).pick_folder()
                    {
                        draft.download_dir = dir;
                    }
                    let path = draft.download_dir.display().to_string();
                    let home = torrent::library::home_dir().display().to_string();
                    let short = if home.is_empty() { path.clone() } else { path.replacen(&home, "~", 1) };
                    ui.label(RichText::new(short).size(13.0).color(MUTED)).on_hover_text(path);
                });
            });

            section(ui, width, Icon::Languages, "Languages", |ui| {
                row(ui, "Subtitles", "Preferred first, as language codes such as en, es, ne.", |ui| {
                    field(ui, &mut draft.subtitle_languages, "en,eng", false);
                });
                divider(ui);
                row(ui, "Audio", "Leave empty to keep each video's original audio.", |ui| {
                    field(ui, &mut draft.audio_languages, "original", false);
                });
            });

            section(ui, width, Icon::Globe, "Online services", |ui| {
                key_row(
                    ui,
                    "OpenSubtitles",
                    "Search and download subtitles while watching.",
                    &mut draft.opensubtitles_api_key,
                    "https://www.opensubtitles.com/en/consumers",
                );
                divider(ui);
                key_row(
                    ui,
                    "TMDB",
                    "Optional: wide backdrops and richer details. Without it, TVmaze and Wikipedia are used.",
                    &mut draft.tmdb_api_key,
                    "https://www.themoviedb.org/settings/api",
                );
            });
            ui.add_space(40.0);
        });
    });
}

/// A titled card holding rows.
fn section(ui: &mut Ui, width: f32, icon: Icon, title: &str, add: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.label(icons::sized(icon, 15.0).color(ACCENT));
        ui.label(
            RichText::new(title.to_uppercase())
                .size(12.5)
                .strong()
                .extra_letter_spacing(1.0)
                .color(MUTED),
        );
    });
    ui.add_space(8.0);
    egui::Frame::new()
        .fill(SURFACE)
        .corner_radius(16)
        .stroke(egui::Stroke::new(1.0, Color32::from_white_alpha(8)))
        .inner_margin(egui::Margin::symmetric(24, 8))
        .show(ui, |ui| {
            ui.set_width(width - 48.0);
            add(ui);
        });
    ui.add_space(28.0);
}

/// Title and explanation on the left, the control right-aligned.
fn row(ui: &mut Ui, title: &str, description: &str, control: impl FnOnce(&mut Ui)) {
    let width = ui.available_width();
    let text_width = (width * 0.55).max(220.0);
    ui.allocate_ui_with_layout(
        vec2(width, 0.0),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.allocate_ui_with_layout(vec2(text_width, 0.0), Layout::top_down(Align::Min), |ui| {
                ui.add_space(14.0);
                ui.label(RichText::new(title).size(15.0));
                ui.add(egui::Label::new(RichText::new(description).size(12.5).color(MUTED)).wrap());
                ui.add_space(14.0);
            });
            ui.with_layout(Layout::right_to_left(Align::Center), control);
        },
    );
}

fn divider(ui: &Ui) {
    let rect = ui.max_rect();
    let y = ui.cursor().top();
    ui.painter().hline(
        rect.x_range(),
        y,
        egui::Stroke::new(1.0, Color32::from_white_alpha(10)),
    );
}

/// An animated on/off switch.
fn switch(ui: &mut Ui, on: &mut bool) {
    let (rect, response) = ui.allocate_exact_size(vec2(44.0, 24.0), Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if response.clicked() {
        *on = !*on;
    }
    let t = ui.ctx().animate_bool_with_time(response.id, *on, 0.15);
    let track = Color32::from_white_alpha(40).lerp_to_gamma(ACCENT, t);
    ui.painter().rect_filled(rect, 12, track);
    let x = egui::lerp(rect.left() + 12.0..=rect.right() - 12.0, t);
    ui.painter()
        .circle_filled(pos2(x, rect.center().y), 9.0, Color32::WHITE);
}

/// − value + with the value in the middle.
fn stepper(ui: &mut Ui, value: &mut usize, min: usize, max: usize) {
    let enabled = ui.is_enabled();
    egui::Frame::new()
        .fill(Color32::from_white_alpha(8))
        .corner_radius(10)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let size = vec2(152.0, 34.0);
            ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
                if step_button(ui, Icon::Minus, *value > min).clicked() {
                    *value = value.saturating_sub(1).max(min);
                }
                let (rect, _) = ui.allocate_exact_size(vec2(84.0, 34.0), Sense::hover());
                let text = match *value {
                    1 => "1 episode".to_owned(),
                    n => format!("{n} episodes"),
                };
                let color = if enabled { theme::TEXT } else { MUTED };
                ui.painter().text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    text,
                    FontId::proportional(13.5),
                    color,
                );
                if step_button(ui, Icon::Plus, *value < max).clicked() {
                    *value = (*value + 1).min(max);
                }
            });
        });
}

fn step_button(ui: &mut Ui, icon: Icon, enabled: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(
        vec2(34.0, 34.0),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    let active = enabled && ui.is_enabled();
    if active && response.hovered() {
        ui.painter()
            .rect_filled(rect, 10, Color32::from_white_alpha(14));
    }
    let color = if active {
        theme::TEXT
    } else {
        Color32::from_white_alpha(60)
    };
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        icons::icon(icon),
        FontId::proportional(15.0),
        color,
    );
    response
}

/// A dark rounded text field.
fn field(ui: &mut Ui, text: &mut String, hint: &str, secret: bool) {
    // A fixed box: inside the row's centred layout the frame would otherwise
    // stretch to the height of the text beside it.
    let size = vec2(246.0, 38.0);
    ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
        field_box(ui, text, hint, secret);
    });
}

fn field_box(ui: &mut Ui, text: &mut String, hint: &str, secret: bool) {
    egui::Frame::new()
        .fill(Color32::from_rgb(14, 14, 18))
        .corner_radius(10)
        .stroke(egui::Stroke::new(1.0, Color32::from_white_alpha(16)))
        .inner_margin(egui::Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.add(
                TextEdit::singleline(text)
                    .hint_text(hint)
                    .password(secret)
                    .frame(egui::Frame::NONE)
                    .desired_width(220.0),
            );
        });
}

/// An API key row: a status chip, the key field and a link to get one.
fn key_row(ui: &mut Ui, title: &str, description: &str, key: &mut String, url: &str) {
    row(ui, title, description, |ui| {
        field(ui, key, "Paste your API key", true);
        ui.add_space(4.0);
        let (text, color) = if key.trim().is_empty() {
            ("Not set", MUTED)
        } else {
            ("Key added", GOOD)
        };
        chip(ui, text, color);
    });
    ui.horizontal(|ui| {
        ui.label(RichText::new("No key yet?").size(12.0).color(MUTED));
        ui.hyperlink_to(RichText::new("Get a free one").size(12.0), url);
    });
    ui.add_space(12.0);
}

fn chip(ui: &mut Ui, text: &str, color: Color32) {
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), FontId::proportional(12.0), color);
    let (rect, _) = ui.allocate_exact_size(galley.size() + vec2(24.0, 10.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, 12, color.gamma_multiply(0.14));
    ui.painter()
        .circle_filled(pos2(rect.left() + 10.0, rect.center().y), 3.0, color);
    ui.painter().galley(
        pos2(rect.left() + 17.0, rect.center().y - galley.size().y / 2.0),
        galley,
        color,
    );
}
