//! Learning a language from the subtitles: the app draws the line itself, so
//! each word can be clicked for what it means and kept.

use crate::ui::i18n::{t, tf};
use eframe::egui::{self, Align2, Color32, FontId, Rect, RichText, Sense, Ui, pos2, vec2};
use torrent::library::Learning;
use torrent::words::{Lookup, Reader, SavedWord, pieces};

use super::{Icon, Learn, PlayerAction, VideoFrame, menu_card, menu_heading, switch_row};
use crate::ui::player_menu::{action_row, panel_frame};
use crate::ui::{access, icons, notices, theme};
use torrent::remote::Remote;

/// Text size at 100%, as a share of the picture's height: about mpv's own.
const TEXT: f32 = 0.05;
/// Room kept below the line, as a share of the picture's height.
const MARGIN: f32 = 0.03;
/// Kept words listed in the menu; all of them go into the file.
const LISTED: usize = 6;

fn reader_id() -> egui::Id {
    egui::Id::NULL.with("learn-reader")
}

/// Draws the subtitle line with words to click, and the word looked up.
pub(super) fn show(
    ui: &Ui,
    rect: Rect,
    video: &VideoFrame<'_>,
    lift: f32,
    small: bool,
    actions: &mut Vec<PlayerAction>,
) {
    let state = video.state;
    let track = state
        .tracks
        .iter()
        .find(|t| Some(t.id) == state.sid && t.is_text());
    let on = video.learn.choice.on && !small && video.live.is_none() && track.is_some();
    hide_players_own(ui, video.mpv, on);
    let Some(track) = track.filter(|_| on) else {
        ui.data_mut(|d| d.remove::<Reader>(reader_id()));
        if video.learn.lookup.is_some() {
            actions.push(PlayerAction::CloseLookup);
        }
        return;
    };
    let mut reader: Reader = ui.data(|d| d.get_temp(reader_id())).unwrap_or_default();
    let stop = reader.follow(
        state.sub_text.trim(),
        state.position,
        state.paused,
        video.learn.choice.each_line,
    );
    if stop {
        video.mpv.set_property("pause", true);
    }
    let line = reader.line.clone();
    ui.data_mut(|d| d.insert_temp(reader_id(), reader));
    // Playing on closes the card.
    let was_paused_id = egui::Id::NULL.with("learn-was-paused");
    let was_paused = ui.data(|d| d.get_temp(was_paused_id)).unwrap_or(false);
    ui.data_mut(|d| d.insert_temp(was_paused_id, state.paused));
    if was_paused && !state.paused && video.learn.lookup.is_some() {
        actions.push(PlayerAction::CloseLookup);
    }
    if line.is_empty() {
        return;
    }
    let top = paint_line(ui, rect, video, &line, lift, &mut |word| {
        video.mpv.set_property("pause", true);
        actions.push(PlayerAction::LookUpWord(
            word.to_owned(),
            line.clone(),
            track.lang.clone(),
        ));
    });
    if let Some(lookup) = video.learn.lookup {
        let kept = video.learn.words.iter().any(|w| w.word == lookup.word);
        card(
            ui,
            pos2(rect.center().x, top - 10.0),
            lookup,
            kept,
            video.mpv,
            actions,
        );
    }
}

/// Tells the player to stop drawing the subtitles while the app does, once.
fn hide_players_own(ui: &Ui, mpv: &Remote, hide: bool) {
    let id = egui::Id::NULL.with("learn-hides-subtitles");
    let hidden = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    if hidden != hide {
        mpv.set_property("sub-visibility", !hide);
        ui.data_mut(|d| d.insert_temp(id, hide));
    }
}

/// Draws `line` above the bottom of `rect` and calls `clicked` with a word that
/// was. Returns where its top is.
fn paint_line(
    ui: &Ui,
    rect: Rect,
    video: &VideoFrame<'_>,
    line: &str,
    lift: f32,
    clicked: &mut dyn FnMut(&str),
) -> f32 {
    let style = video.subtitles.0;
    #[expect(clippy::cast_precision_loss, reason = "percentages")]
    let (size, position) = (style.size as f32 / 100.0, style.position as f32 / 100.0);
    let size = (rect.height() * TEXT * size).clamp(14.0, 96.0);
    let font = FontId::new(size, theme::semibold());
    let ink = theme::from_hex(style.color);
    let widest = rect.width() * 0.86;
    // Lay every piece out, then break lines where they'd get too wide.
    let mut rows: Vec<(f32, Vec<(&str, bool, std::sync::Arc<egui::Galley>)>)> = Vec::new();
    for written in line.lines() {
        rows.push((0.0, Vec::new()));
        for piece in pieces(written) {
            let galley = ui
                .painter()
                .layout_no_wrap(piece.text.to_owned(), font.clone(), ink);
            let width = galley.size().x;
            if piece.word
                && rows
                    .last()
                    .is_some_and(|(w, _)| *w > 0.0 && w + width > widest)
            {
                rows.push((0.0, Vec::new()));
            }
            if let Some((so_far, row)) = rows.last_mut() {
                *so_far += width;
                row.push((piece.text, piece.word, galley));
            }
        }
    }
    let height = size * 1.32;
    #[expect(clippy::cast_precision_loss, reason = "a few rows")]
    let block = height * rows.len() as f32;
    let bottom = rect
        .height()
        .mul_add(-(1.0 - position + MARGIN), rect.bottom())
        - lift;
    let top = (bottom - block).max(rect.top());
    for (i, (width, row)) in rows.into_iter().enumerate() {
        #[expect(clippy::cast_precision_loss, reason = "a few rows")]
        let y = height.mul_add(i as f32, top);
        let mut x = rect.center().x - width / 2.0;
        ui.painter().rect_filled(
            Rect::from_min_size(pos2(x - 10.0, y), vec2(width + 20.0, height)),
            theme::RADIUS_SM,
            Color32::from_black_alpha(165),
        );
        for (j, (text, word, galley)) in row.into_iter().enumerate() {
            let spot = Rect::from_min_size(pos2(x, y), vec2(galley.size().x, height));
            x = spot.right();
            if word {
                let id = egui::Id::NULL.with(("learn-word", i, j));
                let response = access::button(ui.interact(spot, id, Sense::click()), text)
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                if response.hovered() || video.learn.lookup.is_some_and(|l| l.word == text) {
                    ui.painter().rect_filled(
                        spot.expand2(vec2(2.0, 0.0)),
                        theme::RADIUS_SM,
                        theme::ACCENT.gamma_multiply(0.75),
                    );
                }
                if response.clicked() {
                    clicked(text);
                }
            }
            let at = spot.left_center() - vec2(0.0, galley.size().y / 2.0);
            ui.painter().galley(at, galley, ink);
        }
    }
    top
}

/// What a word means, above its line.
fn card(
    ui: &Ui,
    bottom: egui::Pos2,
    lookup: &Lookup,
    kept: bool,
    mpv: &Remote,
    actions: &mut Vec<PlayerAction>,
) {
    let area = egui::Area::new(egui::Id::NULL.with("learn-card"))
        .order(egui::Order::Foreground)
        .pivot(Align2::CENTER_BOTTOM)
        .fixed_pos(bottom);
    theme::in_page_look(|| {
        area.show(ui.ctx(), |ui| {
            panel_frame().show(ui, |ui| {
                ui.set_width(360.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(&lookup.word)
                            .size(20.0)
                            .family(theme::bold())
                            .color(theme::text()),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if cross(ui, t("Close")) {
                            actions.push(PlayerAction::CloseLookup);
                        }
                    });
                });
                if lookup.busy {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(RichText::new(t("Looking it up…")).color(theme::muted()));
                    });
                }
                for meaning in &lookup.meanings {
                    ui.label(RichText::new(meaning).size(14.0).color(theme::text_soft()));
                }
                if let Some(problem) = &lookup.problem {
                    ui.label(RichText::new(problem).size(14.0).color(theme::muted()));
                }
                if let Some(line) = &lookup.line_meaning {
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(line)
                            .size(14.0)
                            .italics()
                            .color(theme::muted()),
                    );
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let keep = if kept { t("Kept") } else { t("Keep word") };
                    let icon = if kept {
                        Icon::BookmarkCheck
                    } else {
                        Icon::Bookmark
                    };
                    if theme::pill(ui, &icons::with_label(icon, keep), kept).clicked()
                        && !lookup.busy
                    {
                        actions.push(if kept {
                            PlayerAction::ForgetWord(lookup.word.clone())
                        } else {
                            PlayerAction::KeepWord
                        });
                    }
                    let again = icons::with_label(Icon::RotateCcw, t("Hear it again"));
                    if theme::pill(ui, &again, false).clicked() {
                        mpv.command("sub-seek", &["0"]);
                        mpv.set_property("pause", false);
                    }
                });
            });
        })
    });
}

/// A small ✕; true when clicked.
fn cross(ui: &mut Ui, says: &str) -> bool {
    let button = egui::Button::new(icons::sized(Icon::X, 14.0).color(theme::muted())).frame(false);
    crate::ui::access::button(ui.add(button), says)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(says)
        .clicked()
}

/// The menu page: the two choices, then the words kept.
pub fn menu(ui: &mut Ui, video: &VideoFrame<'_>, actions: &mut Vec<PlayerAction>) {
    let Learn { choice, words, .. } = video.learn;
    menu_card(ui, |ui| {
        if switch_row(
            ui,
            choice.on,
            t("Words to click"),
            t("Shows what a word means"),
        ) {
            actions.push(PlayerAction::SetLearning(Learning {
                on: !choice.on,
                ..choice
            }));
        }
        if switch_row(
            ui,
            choice.each_line,
            t("Pause after each line"),
            t("Space plays the next one"),
        ) {
            actions.push(PlayerAction::SetLearning(Learning {
                on: true,
                each_line: !choice.each_line,
            }));
        }
    });
    if words.is_empty() {
        return;
    }
    ui.add_space(6.0);
    menu_heading(ui, &tf(format!("Words kept: {}", words.len())));
    menu_card(ui, |ui| {
        for word in words.iter().rev().take(LISTED) {
            word_row(ui, word, actions);
        }
        if action_row(ui, Icon::FileOutput, t("Save as Anki cards"), &[]).clicked() {
            ui.close();
            save_cards(ui.ctx(), words);
        }
    });
}

fn word_row(ui: &mut Ui, word: &SavedWord, actions: &mut Vec<PlayerAction>) {
    ui.horizontal(|ui| {
        ui.add_space(10.0);
        ui.label(
            RichText::new(&word.word)
                .size(13.5)
                .strong()
                .color(theme::text()),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if cross(ui, t("Drop this word")) {
                actions.push(PlayerAction::ForgetWord(word.word.clone()));
            }
            ui.add(
                egui::Label::new(
                    RichText::new(&word.meaning)
                        .size(12.5)
                        .color(theme::muted()),
                )
                .truncate(),
            );
        });
    });
}

/// Asks where to, and writes the kept words as a file Anki imports.
fn save_cards(ctx: &egui::Context, words: &[SavedWord]) {
    let Some(path) = rfd::FileDialog::new()
        .set_file_name("Sajilo words.txt")
        .save_file()
    else {
        return;
    };
    match std::fs::write(&path, torrent::words::cards(words)) {
        Ok(()) => notices::say(ctx, t("Saved. In Anki, choose Import and pick the file.")),
        Err(e) => notices::say(ctx, &tf(format!("Couldn't save the words: {e}"))),
    }
}
