//! Title page: backdrop banner, Play button, and episode cards for series.

use eframe::egui::{
    self, Align, Color32, FontId, Label, Layout, Rect, RichText, Sense, Ui, pos2, vec2,
};
use torrent::controller::{EpisodeView, ShowView};

use super::Action;
use super::charts::{self, Series};
use super::home::{backdrop, banner_text};
use super::icons::{self, Icon};
use super::player_view::{self, VideoFrame};
use super::theme::{self, ACCENT, MARGIN, MUTED, SURFACE, SURFACE_HOVER};

const THUMB_WIDTH: f32 = 176.0;
const ROW_HEIGHT: f32 = 99.0;

pub fn show(
    ui: &mut Ui,
    show: &ShowView,
    season: &mut Option<u32>,
    video: Option<&mut VideoFrame<'_>>,
    actions: &mut Vec<Action>,
) {
    match video {
        Some(video) => playing_header(ui, show, video, actions),
        None => banner(ui, show, actions),
    }

    if show.loading {
        ui.horizontal(|ui| {
            ui.add_space(MARGIN);
            ui.spinner();
            ui.label(
                RichText::new("Fetching the torrent and checking files on disk…").color(MUTED),
            );
        });
        return;
    }
    if show.episodes.is_empty() {
        ui.horizontal(|ui| {
            ui.add_space(MARGIN);
            ui.label(RichText::new("This torrent has no playable video files.").color(MUTED));
        });
        return;
    }

    ui.add_space(8.0);
    if show.is_series {
        episodes(ui, show, season, actions);
    } else if let Some(ep) = show.episodes.first() {
        movie_file(ui, show, ep, actions);
    }
    ui.add_space(24.0);
    under_the_hood(ui, show);
    ui.add_space(40.0);
}

/// Piece map of the episode in focus and swarm charts: what the torrent engine is doing.
fn under_the_hood(ui: &mut Ui, show: &ShowView) {
    let width = 2.0f32.mul_add(-MARGIN, ui.available_width()).min(1100.0);
    let focus = theme::next_episode(show).or_else(|| show.episodes.first());
    ui.horizontal(|ui| {
        ui.add_space(MARGIN);
        ui.vertical(|ui| {
            ui.set_max_width(width);
            ui.label(RichText::new("Under the hood").size(21.0).strong());
            ui.add_space(4.0);

            if let Some(ep) = focus {
                let on_disk: u32 = ep.pieces.iter().map(|&c| u32::from(c)).sum::<u32>() / 255;
                ui.label(
                    RichText::new(format!(
                        "Piece map · {} · {} pieces of {} · cells filled ≈ {on_disk}/{}",
                        ep.label,
                        ep.piece_count,
                        theme::format_bytes(u64::from(ep.piece_len)),
                        ep.pieces.len(),
                    ))
                    .size(13.0)
                    .color(MUTED),
                );
                if ep.pieces.is_empty() {
                    ui.label(RichText::new("Piece data appears while this episode is selected for download or playing.").size(13.0).color(MUTED));
                } else {
                    charts::piece_grid(ui, &ep.pieces, ep.read_head, width);
                    ui.horizontal(|ui| {
                        legend(ui, ACCENT, "downloaded");
                        legend(ui, Color32::from_gray(40), "missing");
                        legend(ui, Color32::WHITE, "player reading here (librqbit downloads ahead of it first)");
                    });
                }
                ui.add_space(14.0);
            }

            let history = &show.history;
            let half = (width - 12.0) / 2.0;
            ui.horizontal(|ui| {
                charts::line_chart(
                    ui,
                    "Speed",
                    half,
                    170.0,
                    torrent::controller::HISTORY_SECS,
                    &[
                        Series { name: "↓", color: ACCENT, values: history.iter().map(|h| h.down_mibps).collect() },
                        Series { name: "↑", color: Color32::from_rgb(120, 170, 255), values: history.iter().map(|h| h.up_mibps).collect() },
                    ],
                    "MiB/s",
                );
                charts::line_chart(
                    ui,
                    "Swarm",
                    half,
                    170.0,
                    torrent::controller::HISTORY_SECS,
                    &[
                        Series { name: "peers", color: Color32::from_rgb(110, 200, 130), values: history.iter().map(|h| f64::from(h.peers)).collect() },
                        Series { name: "seeders", color: ACCENT, values: history.iter().map(|h| f64::from(h.seeders)).collect() },
                        Series { name: "connecting", color: MUTED, values: history.iter().map(|h| f64::from(h.connecting)).collect() },
                    ],
                    "",
                );
            });
            let ratio = if show.peers == 0 { 0.0 } else { f64::from(show.seeders) / f64::from(show.peers) * 100.0 };
            ui.label(
                RichText::new(format!(
                    "{} connected ({} seeders, {ratio:.0}%) · {} connecting · {} known peers",
                    show.peers, show.seeders, show.connecting, show.seen
                ))
                .size(12.0)
                .color(MUTED),
            );
        });
    });
}

fn legend(ui: &mut Ui, color: Color32, text: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
    ui.painter().rect_filled(rect, 2.0, color);
    ui.label(RichText::new(text).size(12.0).color(MUTED));
    ui.add_space(8.0);
}

/// Shown the moment an Archive title is clicked: its artwork and description right
/// away, with pulsing placeholders where the player and file list will appear.
pub fn pending(
    ui: &mut Ui,
    item: &torrent::catalog::CatalogItem,
    snap: &torrent::controller::Snapshot,
    actions: &mut Vec<Action>,
) {
    ui.add_space(12.0);
    let available = 2.0f32.mul_add(-MARGIN, ui.available_width());
    let max_height = (ui.clip_rect().height() * 0.72).max(240.0);
    let width = available.min(max_height * 16.0 / 9.0).max(320.0);
    let size = vec2(width, width * 9.0 / 16.0);
    let still_adding = snap.adding.iter().any(|a| a == &item.title);
    ui.horizontal(|ui| {
        ui.add_space(MARGIN + (available - width).max(0.0) / 2.0);
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        ui.painter().rect_filled(rect, 18, Color32::BLACK);
        theme::paint_cover(ui, &item.poster_url, rect, 4.0 / 3.0, 18);
        ui.painter()
            .rect_filled(rect, 18, Color32::from_black_alpha(160));
        let level = theme::pulse(ui);
        ui.painter()
            .circle_filled(rect.center(), 34.0, ACCENT.gamma_multiply(level));
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            icons::icon(Icon::Play),
            FontId::proportional(28.0),
            Color32::WHITE,
        );
        let status = if still_adding {
            "Fetching the torrent…"
        } else {
            "Getting ready…"
        };
        ui.painter().text(
            rect.center() + vec2(0.0, 58.0),
            egui::Align2::CENTER_CENTER,
            status,
            FontId::proportional(15.0),
            Color32::from_gray(220),
        );
    });
    ui.add_space(18.0);
    ui.horizontal(|ui| {
        ui.add_space(MARGIN);
        ui.vertical(|ui| {
            ui.set_max_width(available);
            ui.add(Label::new(RichText::new(item.title.to_uppercase()).size(34.0).strong()).wrap());
            let meta = item.year.map_or_else(
                || "Internet Archive".to_owned(),
                |y| format!("{y}  ·  Internet Archive"),
            );
            ui.label(RichText::new(meta).size(14.0).color(MUTED));
            ui.add_space(6.0);
            if item.description.is_empty() {
                for fraction in [1.0, 0.92, 0.6] {
                    let (line, _) = ui.allocate_exact_size(
                        vec2(available.min(720.0) * fraction, 14.0),
                        Sense::hover(),
                    );
                    theme::skeleton(ui, line, 6);
                }
            } else {
                let mut job = egui::text::LayoutJob::simple(
                    item.description.clone(),
                    FontId::proportional(15.0),
                    Color32::from_gray(215),
                    ui.available_width(),
                );
                job.wrap.max_rows = 4;
                ui.label(job);
            }
            if let Some(error) = snap.last_error.as_ref().filter(|_| !still_adding) {
                ui.add_space(8.0);
                ui.colored_label(theme::ERROR, error);
            }
            ui.add_space(10.0);
            if theme::secondary_button(ui, &icons::with_label(Icon::ArrowLeft, "Back")).clicked() {
                actions.push(Action::Home);
            }
            ui.add_space(22.0);
            ui.label(RichText::new("File").size(21.0).strong());
            ui.add_space(6.0);
            let (row, _) =
                ui.allocate_exact_size(vec2(available.min(1100.0), 99.0), Sense::hover());
            theme::skeleton(ui, row, 10);
        });
    });
}

/// While this title plays: the video across the top, then a compact header.
fn playing_header(
    ui: &mut Ui,
    show: &ShowView,
    video: &mut VideoFrame<'_>,
    actions: &mut Vec<Action>,
) {
    ui.add_space(12.0);
    let available = 2.0f32.mul_add(-MARGIN, ui.available_width());
    let max_height = (ui.clip_rect().height() * 0.72).max(240.0);
    let width = available.min(max_height * 16.0 / 9.0).max(320.0);
    let size = vec2(width, width * 9.0 / 16.0);
    ui.horizontal(|ui| {
        ui.add_space(MARGIN + (available - width).max(0.0) / 2.0);
        actions.extend(
            player_view::show(ui, video, size, false, false)
                .into_iter()
                .map(Action::Video),
        );
    });
    ui.add_space(18.0);
    ui.horizontal(|ui| {
        ui.add_space(MARGIN);
        ui.vertical(|ui| {
            ui.set_max_width(available);
            let playing = show
                .episodes
                .iter()
                .find(|e| e.playing)
                .filter(|_| show.is_series);
            let heading = playing.map_or_else(
                || show.title.to_uppercase(),
                |ep| format!("{}  ·  {}", show.title.to_uppercase(), ep.label),
            );
            ui.add(Label::new(RichText::new(heading).size(34.0).strong()).wrap());
            let meta = theme::meta_line(show);
            if !meta.is_empty() {
                ui.label(RichText::new(meta).size(14.0).color(MUTED));
            }
            if !show.overview.is_empty() {
                ui.add_space(6.0);
                let mut job = egui::text::LayoutJob::simple(
                    show.overview.clone(),
                    FontId::proportional(15.0),
                    Color32::from_gray(215),
                    ui.available_width(),
                );
                job.wrap.max_rows = 3;
                ui.label(job);
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if theme::secondary_button(ui, &icons::with_label(Icon::ArrowLeft, "Back"))
                    .clicked()
                {
                    actions.push(Action::Home);
                }
                if theme::secondary_button(ui, &icons::with_label(Icon::Trash2, "Remove")).clicked()
                {
                    actions.push(Action::ConfirmRemove(show.id.clone()));
                }
            });
        });
    });
}

fn banner(ui: &mut Ui, show: &ShowView, actions: &mut Vec<Action>) {
    let height = (ui.available_width() * 0.38).clamp(300.0, 460.0);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    backdrop(ui, show, rect);

    let back = Rect::from_min_size(rect.min + vec2(MARGIN - 8.0, 16.0), vec2(90.0, 34.0));
    if ui
        .place(
            back,
            egui::Button::new(RichText::new(icons::with_label(Icon::ArrowLeft, "Back")).size(15.0))
                .fill(Color32::from_black_alpha(120)),
        )
        .clicked()
    {
        actions.push(Action::Home);
    }

    let width = (rect.width() * 0.5).clamp(320.0, 620.0);
    let content = Rect::from_min_size(
        pos2(rect.left() + MARGIN, height.mul_add(0.24, rect.top())),
        vec2(width, height * 0.76),
    );
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(content)
            .layout(Layout::top_down(Align::Min)),
    );
    banner_text(&mut child, show, 4, 52.0);
    child.add_space(14.0);
    child.horizontal(|ui| {
        if !show.loading
            && theme::primary_button(ui, &theme::play_label(show)).clicked()
            && let Some(ep) = theme::next_episode(show).or_else(|| show.episodes.first())
        {
            actions.push(Action::Play {
                show: show.id.clone(),
                file_id: ep.file_id,
            });
        }
        if theme::secondary_button(ui, &icons::with_label(Icon::Trash2, "Remove")).clicked() {
            actions.push(Action::ConfirmRemove(show.id.clone()));
        }
    });
    child.add_space(6.0);
    let mut stats = format!(
        "↓ {:.1} MiB/s   ↑ {:.1} MiB/s   {} peers",
        show.down_mibps, show.up_mibps, show.peers
    );
    if let Some(error) = &show.error {
        stats = format!("{stats}   ·   {error}");
    }
    child.label(RichText::new(stats).size(12.0).color(MUTED));
}

fn episodes(ui: &mut Ui, show: &ShowView, season: &mut Option<u32>, actions: &mut Vec<Action>) {
    let seasons = theme::seasons(show);
    let current = season
        .filter(|s| seasons.contains(s))
        .or_else(|| theme::next_episode(show).map(|e| e.season.unwrap_or(1)))
        .or_else(|| seasons.first().copied())
        .unwrap_or(1);

    ui.horizontal(|ui| {
        ui.add_space(MARGIN);
        ui.label(RichText::new("Episodes").size(21.0).strong());
        if seasons.len() > 1 {
            ui.add_space(16.0);
            for s in &seasons {
                if ui
                    .selectable_label(
                        *s == current,
                        RichText::new(format!("Season {s}")).size(15.0),
                    )
                    .clicked()
                {
                    *season = Some(*s);
                }
            }
        }
    });
    ui.add_space(8.0);

    let width = 2.0f32.mul_add(-MARGIN, ui.available_width()).min(1100.0);
    for ep in show
        .episodes
        .iter()
        .filter(|e| e.season.unwrap_or(1) == current)
    {
        ui.horizontal(|ui| {
            ui.add_space(MARGIN);
            episode_card(ui, show, ep, width, actions);
        });
        ui.add_space(6.0);
    }
}

/// One episode: numbered thumbnail with watch progress, title, status and actions.
/// Clicking anywhere on the card plays it.
fn episode_card(
    ui: &mut Ui,
    show: &ShowView,
    ep: &EpisodeView,
    width: f32,
    actions: &mut Vec<Action>,
) {
    let (rect, response) = ui.allocate_exact_size(vec2(width, ROW_HEIGHT), Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let fill = if response.hovered() || ep.playing {
        SURFACE_HOVER
    } else {
        SURFACE
    };
    ui.painter().rect_filled(rect, 10.0, fill);
    if ep.playing {
        ui.painter().rect_stroke(
            rect,
            10.0,
            egui::Stroke::new(1.5, ACCENT),
            egui::StrokeKind::Inside,
        );
    }

    // Thumbnail: the show's backdrop if there is one, else its colours, with the number on top.
    let thumb = Rect::from_min_size(rect.min, vec2(THUMB_WIDTH, ROW_HEIGHT));
    let (top, bottom) = theme::title_colors(&show.title);
    if let Some(url) = &show.backdrop_url {
        theme::paint_cover(ui, url, thumb, 16.0 / 9.0, 10);
    } else {
        ui.painter().rect_filled(thumb, 10.0, bottom);
        theme::vertical_gradient(ui, thumb.shrink2(vec2(0.0, 10.0)), top, bottom);
        ui.painter().rect_filled(
            Rect::from_min_size(thumb.min, vec2(THUMB_WIDTH, 10.0)),
            egui::CornerRadius {
                nw: 10,
                ne: 0,
                sw: 0,
                se: 0,
            },
            top,
        );
    }
    ui.painter().rect_filled(
        thumb,
        10.0,
        Color32::from_black_alpha(if response.hovered() { 60 } else { 110 }),
    );
    let center_text = if response.hovered() || ep.playing {
        icons::icon(Icon::Play)
    } else {
        ep.episode
            .map_or_else(|| icons::icon(Icon::Play), |n| n.to_string())
    };
    ui.painter().text(
        thumb.center(),
        egui::Align2::CENTER_CENTER,
        center_text,
        FontId::proportional(34.0),
        Color32::WHITE,
    );
    let fraction = theme::episode_fraction(ep);
    if fraction > 0.0 {
        let line = Rect::from_min_max(
            pos2(thumb.left() + 8.0, thumb.bottom() - 9.0),
            pos2(thumb.right() - 8.0, thumb.bottom() - 5.0),
        );
        theme::progress_line(ui, line, fraction, ACCENT);
    }

    // Text column.
    let text_rect = Rect::from_min_max(
        pos2(thumb.right() + 18.0, rect.top() + 14.0),
        pos2(rect.right() - 150.0, rect.bottom() - 10.0),
    );
    let mut text = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(text_rect)
            .layout(Layout::top_down(Align::Min)),
    );
    text.spacing_mut().item_spacing.y = 4.0;
    let heading = ep
        .episode
        .map_or_else(|| ep.label.clone(), |n| format!("Episode {n}"));
    text.add(Label::new(RichText::new(heading).size(17.0).strong()).truncate());
    text.add(Label::new(RichText::new(&ep.file_name).size(12.0).color(MUTED)).truncate());
    let (status, color) = theme::download_status(ep);
    let mut line = status;
    if ep.playing || (ep.position_secs > 15.0 && !ep.watched) {
        let at = theme::format_time(ep.position_secs);
        let total = if ep.duration_secs > 0.0 {
            format!(" / {}", theme::format_time(ep.duration_secs))
        } else {
            String::new()
        };
        line = format!("{line}  ·  {at}{total}");
    }
    text.label(RichText::new(line).size(13.0).color(color));
    let strip = Rect::from_min_max(
        pos2(thumb.right() + 18.0, rect.bottom() - 9.0),
        pos2(rect.right() - 150.0, rect.bottom() - 5.0),
    );
    charts::piece_strip(ui, strip, &ep.pieces, ep.read_head);

    // Right column: size and quick actions. Added after the card, so they take clicks first.
    let size_pos = pos2(rect.right() - 18.0, rect.top() + 26.0);
    ui.painter().text(
        size_pos,
        egui::Align2::RIGHT_CENTER,
        theme::format_bytes(ep.size),
        FontId::proportional(13.0),
        MUTED,
    );
    let watched_rect = Rect::from_min_size(
        pos2(rect.right() - 128.0, rect.bottom() - 42.0),
        vec2(72.0, 30.0),
    );
    let watched_text = if ep.watched {
        icons::with_label(Icon::Check, "Seen")
    } else {
        "Mark seen".to_owned()
    };
    if ui
        .place(
            watched_rect,
            egui::Button::new(RichText::new(watched_text).size(12.0)),
        )
        .on_hover_text("Toggle watched")
        .clicked()
    {
        actions.push(Action::SetWatched {
            show: show.id.clone(),
            file_id: ep.file_id,
            watched: !ep.watched,
        });
    } else if !ep.deleted && ep.downloaded > 0 && !ep.playing {
        let delete_rect = Rect::from_min_size(
            pos2(rect.right() - 48.0, rect.bottom() - 42.0),
            vec2(34.0, 30.0),
        );
        if ui
            .place(delete_rect, egui::Button::new(icons::icon(Icon::Trash2)))
            .on_hover_text("Delete this episode's file now")
            .clicked()
        {
            actions.push(Action::DeleteEpisode {
                show: show.id.clone(),
                file_id: ep.file_id,
            });
        } else if response.clicked() {
            actions.push(Action::Play {
                show: show.id.clone(),
                file_id: ep.file_id,
            });
        }
    } else if response.clicked() {
        actions.push(Action::Play {
            show: show.id.clone(),
            file_id: ep.file_id,
        });
    }
}

/// For a movie: one card describing the file and its download state.
fn movie_file(ui: &mut Ui, show: &ShowView, ep: &EpisodeView, actions: &mut Vec<Action>) {
    ui.horizontal(|ui| {
        ui.add_space(MARGIN);
        ui.label(RichText::new("File").size(21.0).strong());
    });
    ui.add_space(4.0);
    let width = 2.0f32.mul_add(-MARGIN, ui.available_width()).min(1100.0);
    ui.horizontal(|ui| {
        ui.add_space(MARGIN);
        episode_card(ui, show, ep, width, actions);
    });
}
