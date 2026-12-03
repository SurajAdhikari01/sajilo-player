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
use super::theme::{self, ACCENT, GOOD, MARGIN, MUTED, SURFACE, SURFACE_HOVER};
use crate::thumbnails::Thumbnailer;

const THUMB_WIDTH: f32 = 176.0;
const ROW_HEIGHT: f32 = 99.0;
/// Narrowest an episode card gets before the list drops to fewer columns.
const MIN_CARD_WIDTH: f32 = 680.0;

pub fn show(
    ui: &mut Ui,
    show: &ShowView,
    season: &mut Option<u32>,
    video: Option<&mut VideoFrame<'_>>,
    thumbs: &Thumbnailer,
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
        episodes(ui, show, season, thumbs, actions);
    } else if let Some(ep) = show.episodes.first() {
        movie_file(ui, show, ep, thumbs, actions);
    }
    ui.add_space(24.0);
    under_the_hood(ui, show);
    ui.add_space(40.0);
}

/// What the torrent engine is doing: headline numbers, the piece map of the episode
/// in focus, and swarm history.
fn under_the_hood(ui: &mut Ui, show: &ShowView) {
    let width = 2.0f32.mul_add(-MARGIN, ui.available_width());
    let focus = theme::next_episode(show).or_else(|| show.episodes.first());
    let latest = show.history.last().copied().unwrap_or_default();
    ui.horizontal(|ui| {
        ui.add_space(MARGIN);
        ui.vertical(|ui| {
            ui.set_max_width(width);
            ui.label(RichText::new("Under the hood").size(21.0).strong());
            ui.add_space(10.0);

            // Headline numbers.
            let gap = 12.0;
            let tile_width = 3.0f32.mul_add(-gap, width) / 4.0;
            let downloaded = focus.map_or_else(|| (String::from("—"), String::new()), |ep| {
                let pct = if ep.size == 0 { 0.0 } else { ep.downloaded as f64 / ep.size as f64 * 100.0 };
                (format!("{pct:.0}%"), format!("{} of {}", theme::format_bytes(ep.downloaded), theme::format_bytes(ep.size)))
            });
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                stat_tile(ui, tile_width, "Downloaded", &downloaded.0, &downloaded.1, ACCENT);
                stat_tile(ui, tile_width, "Download", &format!("{:.1}", latest.down_mibps), "MiB/s", ACCENT);
                stat_tile(ui, tile_width, "Upload", &format!("{:.1}", latest.up_mibps), "MiB/s", UPLOAD);
                let seeders = if show.peers == 0 { String::from("no seeders") } else { format!("{} seeding", show.seeders) };
                stat_tile(ui, tile_width, "Peers", &show.peers.to_string(), &format!("{seeders} · {} known", show.seen), GOOD);
            });
            ui.add_space(gap);

            if let Some(ep) = focus {
                panel(ui, width, |ui, inner| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Pieces").size(14.0).strong());
                        ui.label(RichText::new(&ep.label).size(13.0).color(MUTED));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ep.piece_count > 0 {
                                ui.label(RichText::new(format!("{} × {}", ep.piece_count, theme::format_bytes(u64::from(ep.piece_len)))).size(12.0).color(MUTED));
                            }
                        });
                    });
                    ui.add_space(10.0);
                    if ep.pieces.is_empty() {
                        ui.label(RichText::new("The piece map appears while this episode is downloading or playing.").size(13.0).color(MUTED));
                    } else {
                        charts::piece_grid(ui, &ep.pieces, ep.read_head, inner);
                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            legend(ui, ACCENT, "Downloaded");
                            legend(ui, charts::EMPTY, "Missing");
                            legend(ui, Color32::WHITE, "Player position");
                        });
                    }
                });
                ui.add_space(gap);
            }

            let history = &show.history;
            let half = (width - gap) / 2.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                charts::line_chart(
                    ui,
                    "Speed",
                    half,
                    190.0,
                    torrent::controller::HISTORY_SECS,
                    &[
                        Series { name: "Down", color: ACCENT, values: history.iter().map(|h| h.down_mibps).collect() },
                        Series { name: "Up", color: UPLOAD, values: history.iter().map(|h| h.up_mibps).collect() },
                    ],
                    "MiB/s",
                );
                charts::line_chart(
                    ui,
                    "Swarm",
                    half,
                    190.0,
                    torrent::controller::HISTORY_SECS,
                    &[
                        Series { name: "Peers", color: GOOD, values: history.iter().map(|h| f64::from(h.peers)).collect() },
                        Series { name: "Seeders", color: ACCENT, values: history.iter().map(|h| f64::from(h.seeders)).collect() },
                        Series { name: "Connecting", color: MUTED, values: history.iter().map(|h| f64::from(h.connecting)).collect() },
                    ],
                    "",
                );
            });
        });
    });
}

/// Colour for upload figures.
const UPLOAD: Color32 = Color32::from_rgb(120, 170, 255);

/// A rounded surface with padding; `add` gets the inner width.
fn panel(ui: &mut Ui, width: f32, add: impl FnOnce(&mut Ui, f32)) {
    let padding = 18.0;
    egui::Frame::new()
        .fill(SURFACE)
        .corner_radius(14)
        .inner_margin(padding)
        .show(ui, |ui| {
            let inner = 2.0f32.mul_add(-padding, width);
            ui.set_width(inner);
            add(ui, inner);
        });
}

/// A small card with a caption, a big value and a muted note.
fn stat_tile(ui: &mut Ui, width: f32, caption: &str, value: &str, note: &str, accent: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, 86.0), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, 14, SURFACE);
    painter.circle_filled(pos2(rect.left() + 20.0, rect.top() + 22.0), 3.5, accent);
    painter.text(
        pos2(rect.left() + 30.0, rect.top() + 22.0),
        egui::Align2::LEFT_CENTER,
        caption,
        FontId::proportional(12.0),
        MUTED,
    );
    let value_galley =
        painter.layout_no_wrap(value.to_owned(), FontId::proportional(26.0), theme::TEXT);
    let value_pos = pos2(
        rect.left() + 16.0,
        rect.bottom() - 18.0 - value_galley.size().y,
    );
    let value_width = value_galley.size().x;
    painter.galley(value_pos, value_galley, theme::TEXT);
    painter.with_clip_rect(rect.shrink(8.0)).text(
        pos2(value_pos.x + value_width + 8.0, rect.bottom() - 24.0),
        egui::Align2::LEFT_BOTTOM,
        note,
        FontId::proportional(12.0),
        MUTED,
    );
}

fn legend(ui: &mut Ui, color: Color32, text: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(8.0, 14.0), Sense::hover());
    ui.painter().circle_filled(rect.center(), 4.0, color);
    ui.label(RichText::new(text).size(12.0).color(MUTED));
    ui.add_space(10.0);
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
                theme::expandable_text(ui, &item.description, 15.0, Color32::from_gray(215), 4);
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
            let (row, _) = ui.allocate_exact_size(vec2(available, 99.0), Sense::hover());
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
    // Edge to edge, as tall as 16:9 allows while still fitting the window; the
    // details follow below and scroll into view.
    let width = ui.available_width().max(320.0);
    let height = (width * 9.0 / 16.0).min(ui.clip_rect().height()).max(200.0);
    let size = vec2(width, height);
    let available = 2.0f32.mul_add(-MARGIN, width);
    ui.spacing_mut().item_spacing.y = 0.0;
    actions.extend(
        player_view::show(ui, video, size, false, false)
            .into_iter()
            .map(Action::Video),
    );
    ui.spacing_mut().item_spacing.y = 8.0;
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
                theme::expandable_text(ui, &show.overview, 15.0, Color32::from_gray(215), 3);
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

fn episodes(
    ui: &mut Ui,
    show: &ShowView,
    season: &mut Option<u32>,
    thumbs: &Thumbnailer,
    actions: &mut Vec<Action>,
) {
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

    // As many columns as fit at a comfortable card width, so wide windows fill up.
    let full = 2.0f32.mul_add(-MARGIN, ui.available_width());
    let gap = 12.0;
    let columns = ((full + gap) / (MIN_CARD_WIDTH + gap))
        .floor()
        .clamp(1.0, 3.0);
    let width = (columns - 1.0).mul_add(-gap, full) / columns;
    let in_season: Vec<&EpisodeView> = show
        .episodes
        .iter()
        .filter(|e| e.season.unwrap_or(1) == current)
        .collect();
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "1 to 3 columns"
    )]
    for row in in_season.chunks(columns as usize) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            ui.add_space(MARGIN - gap);
            for ep in row {
                episode_card(ui, show, ep, width, thumbs, actions);
            }
        });
        ui.add_space(gap - ui.spacing().item_spacing.y);
    }
}

/// One episode: still frame with watch progress, title, status, piece strip and
/// actions. Clicking anywhere on the card plays it.
fn episode_card(
    ui: &mut Ui,
    show: &ShowView,
    ep: &EpisodeView,
    width: f32,
    thumbs: &Thumbnailer,
    actions: &mut Vec<Action>,
) {
    const RADIUS: u8 = 12;
    let (rect, response) = ui.allocate_exact_size(vec2(width, ROW_HEIGHT), Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let hover = ui
        .ctx()
        .animate_bool_with_time(response.id, response.hovered(), 0.12);
    let fill = SURFACE.lerp_to_gamma(SURFACE_HOVER, if ep.playing { 1.0 } else { hover });
    ui.painter().rect_filled(rect, RADIUS, fill);
    download_fill(ui, rect, RADIUS, &ep.pieces);

    // Still frame once the start is downloaded, else the show's artwork, else its colours.
    let thumb = Rect::from_min_size(rect.min, vec2(THUMB_WIDTH, ROW_HEIGHT)).shrink(6.0);
    let (top, bottom) = theme::title_colors(&show.title);
    // TMDB's still when there is one; else a frame grabbed from the downloaded start.
    let still = ep.still_url.clone().or_else(|| {
        start_downloaded(&ep.pieces)
            .then(|| thumbs.request(&ep.stream_url, STILL_AT_SECS, ui.ctx()))
            .flatten()
            .map(|path| format!("file://{}", path.display()))
    });
    let radius = RADIUS - 4;
    if let Some(url) = still
        .as_ref()
        .or(show.backdrop_url.as_ref())
        .or(show.poster_url.as_ref())
    {
        theme::paint_cover(ui, url, thumb, 16.0 / 9.0, radius);
    } else {
        ui.painter().rect_filled(thumb, radius, bottom);
        theme::vertical_gradient(ui, thumb.shrink2(vec2(0.0, f32::from(radius))), top, bottom);
    }
    ui.painter().rect_filled(
        thumb,
        radius,
        Color32::BLACK.gamma_multiply((-0.16f32).mul_add(hover, 0.28)),
    );
    // Episode number in the corner; a play disc in the middle on hover or while playing.
    if let Some(n) = ep.episode {
        let tag = Rect::from_min_size(
            thumb.min + vec2(6.0, 6.0),
            vec2(if n >= 10 { 30.0 } else { 24.0 }, 20.0),
        );
        ui.painter()
            .rect_filled(tag, 6, Color32::from_black_alpha(150));
        ui.painter().text(
            tag.center(),
            egui::Align2::CENTER_CENTER,
            n.to_string(),
            FontId::proportional(12.0),
            Color32::WHITE,
        );
    }
    let disc = if ep.playing { 1.0 } else { hover };
    if disc > 0.0 {
        let center = thumb.center();
        ui.painter()
            .circle_filled(center, 20.0, Color32::BLACK.gamma_multiply(0.6 * disc));
        ui.painter().circle_stroke(
            center,
            20.0,
            egui::Stroke::new(1.0, Color32::WHITE.gamma_multiply(0.35 * disc)),
        );
        ui.painter().text(
            center + vec2(1.5, 0.0),
            egui::Align2::CENTER_CENTER,
            icons::icon(Icon::Play),
            FontId::proportional(18.0),
            Color32::WHITE.gamma_multiply(disc),
        );
    }
    let fraction = theme::episode_fraction(ep);
    if fraction > 0.0 {
        let line = Rect::from_min_max(
            pos2(thumb.left() + 8.0, thumb.bottom() - 7.0),
            pos2(thumb.right() - 8.0, thumb.bottom() - 4.0),
        );
        theme::progress_line(ui, line, fraction, ACCENT);
    }

    // Text column.
    let right_column = 210.0;
    let left = thumb.right() + 16.0;
    let text_rect = Rect::from_min_max(
        pos2(left, rect.center().y - 24.0),
        pos2(rect.right() - right_column, rect.bottom() - 8.0),
    );
    let mut text = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(text_rect)
            .layout(Layout::top_down(Align::Min)),
    );
    text.spacing_mut().item_spacing.y = 6.0;
    // The episode's own name when TMDB has it; its number is on the thumbnail.
    let heading = ep.title.clone().unwrap_or_else(|| {
        ep.episode
            .map_or_else(|| ep.label.clone(), |n| format!("Episode {n}"))
    });
    text.add(Label::new(RichText::new(heading).size(16.0).strong()).truncate());
    let (status, color) = theme::download_status(ep);
    text.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let (dot, _) = ui.allocate_exact_size(vec2(7.0, 14.0), Sense::hover());
        ui.painter().circle_filled(dot.center(), 3.5, color);
        ui.label(RichText::new(status).size(12.5).color(color));
        if ep.playing || (ep.position_secs > 15.0 && !ep.watched) {
            let total = if ep.duration_secs > 0.0 {
                format!(" / {}", theme::format_time(ep.duration_secs))
            } else {
                String::new()
            };
            ui.label(
                RichText::new(format!("{}{total}", theme::format_time(ep.position_secs)))
                    .size(12.5)
                    .color(MUTED),
            );
        }
    });

    // Right column: size and quick actions. Added after the card, so they take clicks first.
    ui.painter().text(
        pos2(rect.right() - 16.0, rect.top() + 22.0),
        egui::Align2::RIGHT_CENTER,
        theme::format_bytes(ep.size),
        FontId::proportional(12.0),
        MUTED,
    );
    let can_delete = !ep.deleted && ep.downloaded > 0 && !ep.playing;
    let pill_right = rect.right() - if can_delete { 58.0 } else { 16.0 };
    if watched_pill(ui, pos2(pill_right, rect.bottom() - 30.0), ep.watched).clicked() {
        actions.push(Action::SetWatched {
            show: show.id.clone(),
            file_id: ep.file_id,
            watched: !ep.watched,
        });
        return;
    }
    if can_delete {
        let delete_rect = Rect::from_center_size(
            pos2(rect.right() - 34.0, rect.bottom() - 30.0),
            vec2(32.0, 32.0),
        );
        if round_toggle(
            ui,
            delete_rect,
            Icon::Trash2,
            false,
            "Delete this episode's file now",
        )
        .clicked()
        {
            actions.push(Action::DeleteEpisode {
                show: show.id.clone(),
                file_id: ep.file_id,
            });
            return;
        }
    }
    if response.clicked() {
        actions.push(Action::Play {
            show: show.id.clone(),
            file_id: ep.file_id,
        });
    }
}

/// What is on disk, as a faint accent wash across the whole card: each stretch of
/// the file lights the matching stretch of the card, so a fully downloaded episode
/// is evenly tinted and a partial one shows where its pieces are.
fn download_fill(ui: &Ui, rect: Rect, radius: u8, pieces: &[u8]) {
    if pieces.is_empty() || pieces.iter().all(|&p| p == 0) {
        return;
    }
    let cell = rect.width() / pieces.len() as f32;
    let mut start = 0;
    while start < pieces.len() {
        let level = pieces[start];
        let end = pieces[start..]
            .iter()
            .position(|&p| p != level)
            .map_or(pieces.len(), |n| start + n);
        if level > 0 {
            let x0 = (start as f32).mul_add(cell, rect.left());
            let x1 = (end as f32).mul_add(cell, rect.left());
            let r = |edge: bool| if edge { radius } else { 0 };
            let corners = egui::CornerRadius {
                nw: r(start == 0),
                sw: r(start == 0),
                ne: r(end == pieces.len()),
                se: r(end == pieces.len()),
            };
            ui.painter().rect_filled(
                Rect::from_x_y_ranges(x0..=x1, rect.y_range()),
                corners,
                ACCENT.gamma_multiply(0.09 * f32::from(level) / 255.0),
            );
        }
        start = end;
    }
}

/// For a movie: one card describing the file and its download state.
fn movie_file(
    ui: &mut Ui,
    show: &ShowView,
    ep: &EpisodeView,
    thumbs: &Thumbnailer,
    actions: &mut Vec<Action>,
) {
    ui.horizontal(|ui| {
        ui.add_space(MARGIN);
        ui.label(RichText::new("File").size(21.0).strong());
    });
    ui.add_space(8.0);
    let width = 2.0f32.mul_add(-MARGIN, ui.available_width());
    ui.horizontal(|ui| {
        ui.add_space(MARGIN);
        episode_card(ui, show, ep, width, thumbs, actions);
    });
}

/// Seconds into an episode its still frame is taken from.
const STILL_AT_SECS: f64 = 90.0;

/// The first part of the file is on disk, so a still can be grabbed without downloading.
fn start_downloaded(pieces: &[u8]) -> bool {
    let head = pieces.len().div_ceil(6).max(1);
    pieces.len() >= 2 && pieces.iter().take(head).all(|&p| p == u8::MAX)
}

/// The watched toggle: an outlined "Mark watched" pill, or a filled green "Watched"
/// one. `right_center` is the middle of its right edge.
fn watched_pill(ui: &Ui, right_center: egui::Pos2, watched: bool) -> egui::Response {
    let (icon, label, tip) = if watched {
        (Icon::Check, "Watched", "Click to mark as not watched")
    } else {
        (Icon::Eye, "Mark watched", "Count this episode as watched")
    };
    let font = FontId::proportional(13.0);
    let text = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font.clone(), theme::TEXT);
    let size = vec2(text.size().x + 50.0, 32.0);
    let rect = Rect::from_min_size(
        pos2(right_center.x - size.x, right_center.y - size.y / 2.0),
        size,
    );
    let response = ui
        .interact(
            rect,
            ui.scope_id()
                .with(("watched", rect.min.x.to_bits(), rect.min.y.to_bits())),
            Sense::click(),
        )
        .on_hover_text(tip)
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let hover = ui
        .ctx()
        .animate_bool_with_time(response.id, response.hovered(), 0.12);
    let painter = ui.painter();
    let (fill, stroke, color) = if watched {
        (
            GOOD.gamma_multiply(0.06f32.mul_add(hover, 0.16)),
            GOOD.gamma_multiply(0.5),
            GOOD,
        )
    } else {
        (
            Color32::WHITE.gamma_multiply(0.06f32.mul_add(hover, 0.04)),
            Color32::WHITE.gamma_multiply(0.12f32.mul_add(hover, 0.12)),
            theme::TEXT,
        )
    };
    painter.rect(
        rect,
        16,
        fill,
        egui::Stroke::new(1.0, stroke),
        egui::StrokeKind::Inside,
    );
    painter.text(
        pos2(rect.left() + 20.0, rect.center().y),
        egui::Align2::CENTER_CENTER,
        icons::icon(icon),
        FontId::proportional(14.0),
        color,
    );
    painter.text(
        pos2(rect.left() + 34.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        font,
        color,
    );
    response
}

/// A small round icon button; `on` fills it with the accent colour.
fn round_toggle(ui: &Ui, rect: Rect, icon: Icon, on: bool, tip: &str) -> egui::Response {
    let response = ui
        .interact(
            rect,
            ui.scope_id()
                .with((tip, rect.min.x.to_bits(), rect.min.y.to_bits())),
            Sense::click(),
        )
        .on_hover_text(tip)
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let hover = ui
        .ctx()
        .animate_bool_with_time(response.id, response.hovered(), 0.12);
    let fill = if on {
        ACCENT.gamma_multiply(0.15f32.mul_add(hover, 0.85))
    } else {
        Color32::WHITE.gamma_multiply(0.16f32.mul_add(hover, 0.06))
    };
    ui.painter()
        .circle_filled(rect.center(), rect.width() / 2.0, fill);
    let color = if on {
        Color32::WHITE
    } else {
        theme::TEXT.gamma_multiply(0.3f32.mul_add(hover, 0.7))
    };
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        icons::icon(icon),
        FontId::proportional(17.0),
        color,
    );
    response
}
