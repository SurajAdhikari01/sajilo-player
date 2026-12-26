//! The language button beside Play: every language the film or episode can be
//! heard in, the original first. Picking one plays it.

use eframe::egui::{self, Align2, FontId, RichText, Sense, Stroke, Ui, vec2};
use torrent::audio::{self, AudioOption};
use torrent::controller::{Command, Snapshot, StreamRequest};
use torrent::library::Title;
use torrent::streams::Candidate;

use super::{Action, find, local, play_local};
use crate::ui::i18n::{t, tf};
use crate::ui::icons::{self, Icon};
use crate::ui::theme::{self, ACCENT};

const ROW_H: f32 = 46.0;

/// What was picked in the menu.
enum Pick {
    /// Follow Settings again.
    Automatic,
    /// Play in this language.
    Language(String),
}

/// A language's name in the viewer's language; its code for a rare one.
pub fn name(code: &str) -> String {
    torrent::player::language_name(code).map_or_else(
        || code.to_uppercase(),
        |english| {
            let mut name = english.to_owned();
            if let Some(first) = name.get_mut(..1) {
                first.make_ascii_uppercase();
            }
            t(&name).to_owned()
        },
    )
}

/// The language chosen for `title`.
pub fn chosen(snap: &Snapshot, title: &Title) -> Option<String> {
    audio::chosen(title, &snap.settings.audio_languages)
}

/// The languages of the copy here of `key`, once read.
fn here<'a>(snap: &'a Snapshot, key: &str) -> &'a [String] {
    snap.detail
        .audio
        .iter()
        .find(|(k, _)| k == key)
        .map_or(&[], |(_, languages)| languages)
}

/// Whether the copy here can be heard in the language chosen, as far as known.
pub(super) fn plays_here(snap: &Snapshot, title: &Title, key: &str) -> bool {
    let known = here(snap, key);
    known.is_empty() || chosen(snap, title).is_none_or(|code| known.contains(&code))
}

/// The versions found for this very video.
fn versions<'a>(snap: &'a Snapshot, title: &Title, key: &str) -> &'a [Candidate] {
    let streams = &snap.streams;
    if streams.title_id == title.id && streams.video_key == key {
        &streams.candidates
    } else {
        &[]
    }
}

/// The button, named after the language chosen, and its menu.
pub(super) fn button(
    ui: &mut Ui,
    snap: &Snapshot,
    title: &Title,
    key: &str,
    selected: &mut Option<String>,
    actions: &mut Vec<Action>,
) {
    let current = chosen(snap, title);
    let label = current
        .as_deref()
        .map_or_else(|| t("Audio").to_owned(), name);
    let button = theme::secondary_button(ui, &icons::with_label(Icon::Volume2, &label))
        .on_hover_text(t("The language it plays in."));
    let asked = ui.scope_id().with(("audio-read", &title.id, key));
    if local(snap, key).is_some() && ui.data(|d| d.get_temp::<bool>(asked)).is_none() {
        ui.data_mut(|d| d.insert_temp(asked, true));
        actions.push(Action::Send(Command::FindAudio {
            title: title.id.clone(),
            key: key.to_owned(),
        }));
    }
    if button.clicked() {
        // Read again: its download may have finished since the page opened.
        actions.push(Action::Send(Command::FindAudio {
            title: title.id.clone(),
            key: key.to_owned(),
        }));
        // What can be had elsewhere, unless it was looked up already.
        if snap.streams.title_id != title.id || snap.streams.video_key != key {
            actions.push(find(title, key, false));
        }
    }
    let picked = egui::Popup::menu(&button)
        .width(290.0)
        .show(|ui| menu(ui, snap, title, key, current.as_deref()));
    let (picked, play) = match picked.and_then(|shown| shown.inner) {
        None => return,
        Some(Pick::Automatic) => (None, false),
        Some(Pick::Language(code)) => (Some(code), true),
    };
    let request = Title {
        preferred_audio_lang: picked.clone(),
        anime_audio: None,
        ..title.clone()
    };
    actions.push(Action::Send(Command::SetTitleAudio {
        title: title.id.clone(),
        language: picked,
    }));
    if !play {
        return;
    }
    if let Some(video) = local(snap, key).filter(|_| plays_here(snap, &request, key)) {
        play_local(&request, video, actions);
    } else {
        *selected = Some(key.to_owned());
        actions.push(Action::Send(Command::FindStreams(Box::new(
            StreamRequest {
                title: request,
                video_key: key.to_owned(),
                auto_play: true,
            },
        ))));
    }
}

/// The languages to pick from.
fn menu(
    ui: &mut Ui,
    snap: &Snapshot,
    title: &Title,
    key: &str,
    current: Option<&str>,
) -> Option<Pick> {
    let options = audio::options(
        audio::original(title),
        here(snap, key),
        versions(snap, title, key),
        &snap.settings.audio_languages,
    );
    let mut picked = None;
    ui.spacing_mut().item_spacing.y = 2.0;
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.add_space(10.0);
        ui.label(RichText::new(t("Play in")).size(12.0).color(theme::muted()));
    });
    ui.add_space(4.0);
    egui::ScrollArea::vertical()
        .max_height(340.0)
        .show(ui, |ui| {
            for option in &options {
                let on = current == Some(option.code.as_str());
                if row(ui, &name(&option.code), &about(option), on) {
                    picked = Some(Pick::Language(option.code.clone()));
                }
            }
            if row(
                ui,
                t("Automatic"),
                t("Follows your settings"),
                current.is_none(),
            ) {
                picked = Some(Pick::Automatic);
            }
        });
    if snap.streams.title_id == title.id && snap.streams.video_key == key && snap.streams.loading {
        ui.horizontal(|ui| {
            ui.add_space(12.0);
            ui.add(egui::Spinner::new().size(13.0));
            ui.label(
                RichText::new(t("Looking for more languages…"))
                    .size(12.0)
                    .color(theme::muted()),
            );
        });
        ui.add_space(6.0);
    }
    if picked.is_some() {
        ui.close();
    }
    picked
}

/// Where a language comes from, in a few words.
fn about(option: &AudioOption) -> String {
    let mut parts = Vec::new();
    if option.original {
        parts.push(t("Original").to_owned());
    }
    if option.here {
        parts.push(t("On this computer").to_owned());
    } else if option.versions == 1 {
        parts.push(t("1 version").to_owned());
    } else if option.versions > 1 {
        parts.push(tf(format!("{} versions", option.versions)));
    } else if option.maybe > 0 {
        parts.push(t("Some versions may have it").to_owned());
    }
    parts.join(" · ")
}

/// One language: its name, where it comes from, and a tick on the chosen one.
fn row(ui: &mut Ui, title: &str, detail: &str, on: bool) -> bool {
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
    let response =
        crate::ui::access::button(response, title).on_hover_cursor(egui::CursorIcon::PointingHand);
    let hover = ui
        .ctx()
        .animate_bool_with_time(response.id, response.hovered(), theme::HOVER_SECS);
    let painter = ui.painter();
    if on {
        painter.rect_filled(rect, theme::RADIUS_SM, ACCENT.gamma_multiply(0.12));
    }
    painter.rect_filled(
        rect,
        theme::RADIUS_SM,
        theme::surface_hover().gamma_multiply(hover),
    );
    if response.has_focus() {
        let stroke = Stroke::new(1.0, ACCENT);
        painter.rect_stroke(rect, theme::RADIUS_SM, stroke, egui::StrokeKind::Inside);
    }
    let left = rect.left() + 12.0;
    let (name_y, small) = if detail.is_empty() {
        (rect.center().y, None)
    } else {
        (rect.top() + 15.0, Some(rect.top() + 32.0))
    };
    painter.text(
        egui::pos2(left, name_y),
        Align2::LEFT_CENTER,
        title,
        FontId::new(14.0, theme::semibold()),
        theme::text(),
    );
    if let Some(y) = small {
        painter.text(
            egui::pos2(left, y),
            Align2::LEFT_CENTER,
            detail,
            FontId::proportional(12.0),
            theme::muted(),
        );
    }
    let (icon, color) = if on {
        (Icon::Check, ACCENT)
    } else {
        (Icon::Play, theme::text_soft().gamma_multiply(hover))
    };
    painter.text(
        egui::pos2(rect.right() - 20.0, rect.center().y),
        Align2::CENTER_CENTER,
        icons::icon(icon),
        FontId::proportional(15.0),
        color,
    );
    response.clicked()
}
