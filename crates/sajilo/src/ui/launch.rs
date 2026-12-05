//! The screen shown the moment something is asked to play, before its video
//! exists: the title over its backdrop and what is happening (finding a
//! stream, connecting to peers). The player takes its place once it starts.

use std::time::Instant;

use eframe::egui::{self, Color32, FontId, Rect, RichText, Sense, Ui, pos2, vec2};
use torrent::controller::Snapshot;
use torrent::library::Title;

use super::icons::{self, Icon};
use super::theme::{self, BG, ERROR, MUTED, TEXT, TEXT_SOFT};

/// A video being started.
pub struct Launch {
    pub title_id: String,
    pub video_key: String,
    name: String,
    /// `S1 · E2 · Name` for an episode, the year for a film.
    detail: String,
    backdrop: Option<String>,
    since: Instant,
    poster: Option<String>,
    overview: String,
    cast: Vec<torrent::metadata::CastMember>,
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
        let episode_still = torrent::library::parse_episode_key(video_key).and_then(|(s, e)| {
            meta.and_then(|m| {
                m.episodes
                    .iter()
                    .find(|ep| ep.season == s && ep.episode == e)
                    .and_then(|ep| ep.still_url.clone())
            })
        });
        Self {
            title_id: title.id.clone(),
            video_key: video_key.to_owned(),
            name: title.name.clone(),
            detail,
            backdrop: episode_still.or_else(|| {
                meta.and_then(|m| m.backdrop_url.clone().or_else(|| m.poster_url.clone()))
            }),
            since: Instant::now(),
            poster: meta.and_then(|m| m.poster_url.clone()),
            overview: meta.map(|m| m.overview.clone()).unwrap_or_default(),
            cast: meta
                .map(|m| m.cast.iter().take(8).cloned().collect())
                .unwrap_or_default(),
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
        let elapsed = launch.since.elapsed().as_secs_f32();
        let zoom = (elapsed * 0.15).sin().abs().mul_add(0.035, 1.0);
        let bg_rect = Rect::from_center_size(rect.center(), rect.size() * zoom);
        theme::paint_cover(ui, url, bg_rect, 16.0 / 9.0, 0);
        ui.ctx().request_repaint();
    }
    // Darken the picture, most of all in the middle where the text sits.
    ui.painter()
        .rect_filled(rect, 0, Color32::from_black_alpha(175));
    theme::vertical_gradient(
        ui,
        Rect::from_min_max(pos2(rect.left(), rect.center().y), rect.max),
        Color32::TRANSPARENT,
        BG,
    );

    let stage = stage(launch, snap);
    let mut outcome = Outcome::Wait;
    let column = Rect::from_center_size(
        rect.center(),
        vec2(rect.width().min(560.0), rect.height().min(620.0)),
    );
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
                let elapsed = launch.since.elapsed().as_secs_f32();
                ui.ctx().request_repaint();
                if let Some(poster) = &launch.poster {
                    let (cover, _) = ui.allocate_exact_size(vec2(120.0, 180.0), Sense::hover());
                    let scale = (elapsed * 0.65).sin().mul_add(0.025, 1.0);
                    theme::paint_cover(
                        ui,
                        poster,
                        Rect::from_center_size(cover.center(), cover.size() * scale),
                        2.0 / 3.0,
                        8,
                    );
                    ui.add_space(20.0);
                }
                let meta = snap
                    .detail
                    .title
                    .as_ref()
                    .filter(|t| t.id == launch.title_id)
                    .and_then(|t| t.metadata.as_ref());
                let cast = meta
                    .map(|m| m.cast.as_slice())
                    .filter(|c| !c.is_empty())
                    .unwrap_or(&launch.cast);
                let overview = meta
                    .map(|m| m.overview.as_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&launch.overview);
                let page_id = ui.scope_id().with(("launch-preview", &launch.title_id));
                let automatic_cast =
                    !cast.is_empty() && (launch.since.elapsed().as_secs() / 7) % 2 == 1;
                let mut show_cast = ui
                    .data_mut(|d| d.get_temp::<bool>(page_id))
                    .unwrap_or(automatic_cast);
                ui.horizontal(|ui| {
                    if ui.selectable_label(!show_cast, "The story").clicked() {
                        show_cast = false;
                        ui.data_mut(|d| d.insert_temp(page_id, false));
                    }
                    if !cast.is_empty() && ui.selectable_label(show_cast, "Meet the cast").clicked()
                    {
                        show_cast = true;
                        ui.data_mut(|d| d.insert_temp(page_id, true));
                    }
                });
                ui.add_space(10.0);
                // Reserve the same space for each preview so controls never jump.
                ui.allocate_ui(vec2(ui.available_width(), 112.0), |ui| {
                    ui.set_min_height(112.0);
                    if show_cast && !cast.is_empty() {
                        let count = [330.0, 220.0, 110.0]
                            .iter()
                            .filter(|width| ui.available_width() >= **width + 110.0)
                            .count()
                            + 1;
                        ui.horizontal(|ui| {
                            for actor in cast.iter().take(count) {
                                ui.allocate_ui(vec2(100.0, 112.0), |ui| {
                                    ui.vertical_centered(|ui| {
                                        if let Some(url) = &actor.profile_url {
                                            let (portrait, _) = ui.allocate_exact_size(
                                                vec2(46.0, 60.0),
                                                Sense::hover(),
                                            );
                                            theme::paint_cover(ui, url, portrait, 2.0 / 3.0, 6);
                                        }
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(&actor.name).size(12.0).color(TEXT),
                                            )
                                            .truncate(),
                                        )
                                        .on_hover_text(&actor.name);
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(&actor.role).size(11.0).color(MUTED),
                                            )
                                            .truncate(),
                                        )
                                        .on_hover_text(&actor.role);
                                    });
                                });
                            }
                        });
                    } else if !overview.is_empty() {
                        let mut job = egui::text::LayoutJob::simple(
                            overview.to_owned(),
                            FontId::proportional(14.0),
                            TEXT_SOFT,
                            ui.available_width().min(480.0),
                        );
                        job.wrap.max_rows = 4;
                        ui.label(job);
                    } else {
                        ui.label(
                            RichText::new("Your next watch is on its way.")
                                .size(14.0)
                                .color(TEXT_SOFT),
                        );
                    }
                });
                ui.add_space(12.0);
                let status = if matches!(stage, Stage::Finding) {
                    "Finding a stream for your profile"
                } else {
                    "Connecting to your stream"
                };
                ui.label(RichText::new(status).size(12.0).color(MUTED));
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
