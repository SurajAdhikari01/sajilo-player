//! The screen shown the moment something is asked to play, before its video
//! exists: the title over its backdrop and what is happening (finding a
//! stream, connecting to peers). The player takes its place once it starts.

use std::time::Instant;

use eframe::egui::{self, Align2, Color32, FontId, Rect, RichText, Sense, Ui, pos2, vec2};
use torrent::controller::Snapshot;
use torrent::library::Title;

use super::icons::{self, Icon};
use super::theme::{self, ACCENT, BG, ERROR, MUTED, TEXT, TEXT_SOFT};

/// A video being started.
pub struct Launch {
    pub title_id: String,
    pub video_key: String,
    name: String,
    /// `S1 · E2 · Name` for an episode, the year for a film.
    detail: String,
    backdrop: Option<String>,
    since: Instant,
    /// The last error when this started, so only a new one counts.
    error_before: Option<String>,
}

impl Launch {
    pub fn new(title: &Title, video_key: &str, snap: &Snapshot) -> Self {
        let meta = title.metadata.as_ref();
        let detail = torrent::library::parse_episode_key(video_key).map_or_else(
            || {
                meta.and_then(|m| m.year)
                    .map(|y| y.to_string())
                    .unwrap_or_default()
            },
            |(season, episode)| {
                let name = meta
                    .and_then(|m| {
                        m.episodes
                            .iter()
                            .find(|e| e.season == season && e.episode == episode)
                    })
                    .map(|e| e.name.clone())
                    .filter(|n| !n.is_empty());
                name.map_or_else(
                    || format!("Season {season} · Episode {episode}"),
                    |name| format!("S{season} · E{episode} · {name}"),
                )
            },
        );
        Self {
            title_id: title.id.clone(),
            video_key: video_key.to_owned(),
            name: title.name.clone(),
            detail,
            backdrop: meta.and_then(|m| m.backdrop_url.clone().or_else(|| m.poster_url.clone())),
            since: Instant::now(),
            error_before: snap.last_error.clone(),
        }
    }
}

/// What the viewer chose on the launch screen.
pub enum Outcome {
    Wait,
    /// Stop starting it.
    Cancel,
    /// It couldn't start: back to the page, to pick a stream by hand.
    Close,
}

/// How far along starting is.
enum Stage {
    Finding,
    Connecting,
    Failed(String),
}

fn stage(launch: &Launch, snap: &Snapshot) -> Stage {
    if let Some(error) = snap
        .last_error
        .as_ref()
        .filter(|e| Some(*e) != launch.error_before.as_ref())
    {
        return Stage::Failed(error.clone());
    }
    let streams = &snap.streams;
    if streams.title_id != launch.title_id || streams.video_key != launch.video_key {
        return Stage::Finding;
    }
    if streams.auto_play {
        return Stage::Finding;
    }
    if streams.loading && streams.message.is_none() {
        return Stage::Finding;
    }
    match &streams.message {
        Some(message) if message.starts_with("No stream fits") => Stage::Failed(message.clone()),
        None if streams.candidates.is_empty() => {
            Stage::Failed("No streams found for this one. Your add-ons had nothing for it.".into())
        }
        _ => Stage::Connecting,
    }
}

pub fn show(ui: &mut Ui, launch: &Launch, snap: &Snapshot) -> Outcome {
    let rect = ui.max_rect();
    ui.allocate_rect(rect, Sense::hover());
    ui.painter().rect_filled(rect, 0, Color32::BLACK);
    if let Some(url) = &launch.backdrop {
        theme::paint_cover(ui, url, rect, 16.0 / 9.0, 0);
    }
    // Darken the picture, most of all in the middle where the text sits.
    ui.painter()
        .rect_filled(rect, 0, Color32::from_black_alpha(170));
    theme::vertical_gradient(
        ui,
        Rect::from_min_max(pos2(rect.left(), rect.center().y), rect.max),
        Color32::TRANSPARENT,
        BG,
    );

    let stage = stage(launch, snap);
    let mut outcome = Outcome::Wait;
    let column = Rect::from_center_size(rect.center(), vec2(rect.width().min(560.0), 320.0));
    let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(column));
    ui.vertical_centered(|ui| {
        ui.label(RichText::new(&launch.name).size(30.0).strong().color(TEXT));
        if !launch.detail.is_empty() {
            ui.add_space(4.0);
            ui.label(RichText::new(&launch.detail).size(15.0).color(TEXT_SOFT));
        }
        ui.add_space(28.0);
        match &stage {
            Stage::Failed(why) => {
                ui.label(
                    RichText::new(icons::icon(Icon::CircleAlert))
                        .size(30.0)
                        .color(ERROR),
                );
                ui.add_space(8.0);
                ui.label(RichText::new(why).size(14.0).color(TEXT_SOFT));
                ui.add_space(20.0);
                if theme::primary_button(ui, &icons::with_label(Icon::ListVideo, "Choose a stream"))
                    .clicked()
                {
                    outcome = Outcome::Close;
                }
            }
            Stage::Finding | Stage::Connecting => {
                ui.add(egui::Spinner::new().size(38.0).color(ACCENT));
                ui.add_space(14.0);
                let (text, hint) = if matches!(stage, Stage::Finding) {
                    ("Finding the best stream…", "Asking your add-ons")
                } else {
                    ("Connecting to peers…", "Getting the first minutes ready")
                };
                ui.label(RichText::new(text).size(17.0).strong().color(TEXT));
                ui.add_space(2.0);
                let slow = launch.since.elapsed().as_secs() >= 15;
                ui.label(
                    RichText::new(if slow {
                        "Taking a while: torrents with few seeders start slower."
                    } else {
                        hint
                    })
                    .size(13.0)
                    .color(MUTED),
                );
                ui.add_space(16.0);
                steps(ui, matches!(stage, Stage::Connecting));
                ui.add_space(22.0);
                if theme::secondary_button(ui, "  Cancel  ").clicked() {
                    outcome = Outcome::Cancel;
                }
            }
        }
    });
    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        outcome = match stage {
            Stage::Failed(_) => Outcome::Close,
            _ => Outcome::Cancel,
        };
    }
    outcome
}

/// Three dots for find, connect, play; the done ones lit.
fn steps(ui: &mut Ui, connecting: bool) {
    let (rect, _) = ui.allocate_exact_size(vec2(240.0, 34.0), Sense::hover());
    let labels = ["Stream", "Peers", "Play"];
    let done = if connecting { 2 } else { 1 };
    let step = rect.width() / 3.0;
    for (i, label) in labels.iter().enumerate() {
        #[expect(clippy::cast_precision_loss, reason = "three steps")]
        let x = (i as f32 + 0.5).mul_add(step, rect.left());
        let lit = i < done;
        let color = if lit {
            ACCENT
        } else {
            Color32::from_white_alpha(50)
        };
        if i > 0 {
            ui.painter().line_segment(
                [
                    pos2(x - step + 8.0, rect.top() + 6.0),
                    pos2(x - 8.0, rect.top() + 6.0),
                ],
                egui::Stroke::new(2.0, color),
            );
        }
        ui.painter()
            .circle_filled(pos2(x, rect.top() + 6.0), 5.0, color);
        ui.painter().text(
            pos2(x, rect.top() + 18.0),
            Align2::CENTER_TOP,
            *label,
            FontId::proportional(11.5),
            if lit { TEXT_SOFT } else { MUTED },
        );
    }
}
