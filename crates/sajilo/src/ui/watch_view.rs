//! The playing view of a title page: the video filling the left, a slim rail, and
//! a column of episode thumbnails on the right with a status light on each and a
//! crimson glow around the one playing.

use eframe::egui::{self, Align2, Color32, FontId, Rect, Sense, Stroke, Ui, pos2, vec2};
use torrent::controller::{EpisodeView, ShowView};

use super::Action;
use super::icons::{self, Icon};
use super::player_view::{self, VideoFrame};
use super::theme::{self, ACCENT, BORDER, GOOD, MUTED, SURFACE, TEXT, WARN};

const RAIL: f32 = 56.0;
const QUEUE: f32 = 236.0;
const GAP: f32 = 14.0;
const RADIUS: u8 = 12;

/// Video, rail and episode column, as tall as the window allows.
pub fn show(
    ui: &mut Ui,
    show: &ShowView,
    season: &mut Option<u32>,
    video: &mut VideoFrame<'_>,
    actions: &mut Vec<Action>,
) {
    let open_id = ui.scope_id().with(("queue-open", &show.id));
    let mut open: bool = ui.data_mut(|d| d.get_temp(open_id)).unwrap_or(true);
    let full = ui.available_width();
    // A film has nothing to list.
    let queue = open && show.is_series && full > 900.0;
    let side = if show.is_series {
        RAIL + if queue { QUEUE + GAP } else { 0.0 }
    } else {
        0.0
    };
    let video_width = 2.0f32.mul_add(-GAP, full - side).max(320.0);
    let height = 2.0f32
        .mul_add(-GAP, ui.clip_rect().height())
        .min(video_width * 0.75)
        .max(240.0);

    ui.add_space(GAP);
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.add_space(GAP);
        // The video, in a rounded frame with a hairline.
        let frame = Rect::from_min_size(ui.cursor().min, vec2(video_width, height));
        ui.painter().rect_filled(frame, RADIUS, Color32::BLACK);
        ui.scope(|ui| {
            ui.set_clip_rect(frame.intersect(ui.clip_rect()));
            actions.extend(
                player_view::show(ui, video, vec2(video_width, height), false, false)
                    .into_iter()
                    .map(Action::Video),
            );
        });
        // Rounded corners: paint the page colour over what the square video leaves.
        corner_mask(ui, frame);

        if show.is_series {
            rail(ui, show, season, &mut open, height, actions);
            if queue {
                ui.add_space(GAP);
                episode_column(ui, show, *season, height, actions);
            }
        }
    });
    ui.data_mut(|d| d.insert_temp(open_id, open));
    ui.add_space(GAP);
}

/// Covers the square corners of the video with the page colour, so the frame
/// reads as rounded.
fn corner_mask(ui: &Ui, frame: Rect) {
    let r = f32::from(RADIUS);
    let painter = ui.painter();
    for (corner, toward) in [
        (frame.left_top(), vec2(1.0, 1.0)),
        (frame.right_top(), vec2(-1.0, 1.0)),
        (frame.left_bottom(), vec2(1.0, -1.0)),
        (frame.right_bottom(), vec2(-1.0, -1.0)),
    ] {
        let center = corner + toward * r;
        let mut points = vec![corner];
        for step in 0..=8 {
            #[expect(clippy::cast_precision_loss, reason = "a few steps")]
            let t = step as f32 / 8.0 * std::f32::consts::FRAC_PI_2;
            points.push(center - vec2(toward.x * t.cos(), toward.y * t.sin()) * r);
        }
        painter.add(egui::Shape::convex_polygon(points, theme::BG, Stroke::NONE));
    }
    painter.rect_stroke(
        frame,
        RADIUS,
        Stroke::new(1.0, BORDER),
        egui::StrokeKind::Inside,
    );
}

/// The slim column between video and episodes: a menu, a dot per season, and a
/// chevron that folds the episode column away.
fn rail(
    ui: &mut Ui,
    show: &ShowView,
    season: &mut Option<u32>,
    open: &mut bool,
    height: f32,
    actions: &mut Vec<Action>,
) {
    let (rect, _) = ui.allocate_exact_size(vec2(RAIL, height), Sense::hover());
    let painter = ui.painter();
    for x in [GAP.mul_add(0.5, rect.left()), rect.right() - 0.5] {
        painter.line_segment(
            [pos2(x, rect.top()), pos2(x, rect.bottom())],
            Stroke::new(1.0, BORDER),
        );
    }
    let center_x = GAP.mul_add(0.25, rect.center().x);

    // Menu.
    let more = rail_button(
        ui,
        pos2(center_x, rect.top() + 26.0),
        Icon::Ellipsis,
        "More",
    );
    egui::Popup::menu(&more)
        .align(egui::RectAlign::BOTTOM_START)
        .show(|ui| {
            if ui
                .button(icons::with_label(Icon::ArrowLeft, "Back to Home"))
                .clicked()
            {
                actions.push(Action::Home);
                ui.close();
            }
            if ui
                .button(icons::with_label(Icon::Trash2, "Remove from library"))
                .clicked()
            {
                actions.push(Action::ConfirmRemove(show.id.clone()));
                ui.close();
            }
        });

    // A dot per season; the one shown is crimson and longer.
    let seasons = theme::seasons(show);
    let current = season
        .filter(|s| seasons.contains(s))
        .or_else(|| playing_season(show))
        .or_else(|| seasons.first().copied());
    if seasons.len() > 1 {
        let spacing = 22.0;
        #[expect(clippy::cast_precision_loss, reason = "a handful of seasons")]
        let top = rect.center().y - spacing * (seasons.len() as f32 - 1.0) / 2.0;
        for (i, s) in seasons.iter().enumerate() {
            #[expect(clippy::cast_precision_loss, reason = "a handful of seasons")]
            let at = pos2(center_x, spacing.mul_add(i as f32, top));
            let hit = Rect::from_center_size(at, vec2(RAIL - 8.0, spacing));
            let response = ui
                .interact(hit, ui.scope_id().with(("season-dot", s)), Sense::click())
                .on_hover_text(format!("Season {s}"))
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            let active = Some(*s) == current;
            let painter = ui.painter();
            if active {
                painter.rect_filled(Rect::from_center_size(at, vec2(4.0, 14.0)), 2, ACCENT);
            } else {
                let color = if response.hovered() { TEXT } else { MUTED };
                painter.circle_filled(at, 2.5, color);
            }
            if response.clicked() {
                *season = Some(*s);
            }
        }
    }

    let (icon, tip) = if *open {
        (Icon::ChevronRight, "Hide episodes")
    } else {
        (Icon::ChevronLeft, "Show episodes")
    };
    if rail_button(ui, pos2(center_x, rect.bottom() - 26.0), icon, tip).clicked() {
        *open = !*open;
    }
}

fn rail_button(ui: &Ui, center: egui::Pos2, icon: Icon, tip: &str) -> egui::Response {
    let rect = Rect::from_center_size(center, vec2(34.0, 34.0));
    let response = ui
        .interact(rect, ui.scope_id().with(("rail", tip)), Sense::click())
        .on_hover_text(tip)
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let hover = ui
        .ctx()
        .animate_bool_with_time(response.id, response.hovered(), 0.12);
    if hover > 0.0 {
        ui.painter()
            .rect_filled(rect, 8, SURFACE.gamma_multiply(hover));
    }
    ui.painter().text(
        center,
        Align2::CENTER_CENTER,
        icons::icon(icon),
        FontId::proportional(16.0),
        MUTED.lerp_to_gamma(TEXT, hover),
    );
    response
}

fn playing_season(show: &ShowView) -> Option<u32> {
    show.episodes.iter().find(|e| e.playing)?.season
}

/// The season's episodes as thumbnails, scrolled independently of the page.
fn episode_column(
    ui: &mut Ui,
    show: &ShowView,
    season: Option<u32>,
    height: f32,
    actions: &mut Vec<Action>,
) {
    let wanted = season.or_else(|| playing_season(show));
    let episodes: Vec<&EpisodeView> = show
        .episodes
        .iter()
        .filter(|e| wanted.is_none() || e.season == wanted || e.season.is_none())
        .collect();
    ui.allocate_ui_with_layout(
        vec2(QUEUE, height),
        egui::Layout::top_down(egui::Align::Min),
        |ui| {
            ui.set_width(QUEUE);
            egui::ScrollArea::vertical()
                .id_salt(("queue", &show.id))
                .max_height(height)
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                .show(ui, |ui| {
                    // One under another, whatever layout the row around it uses.
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = GAP;
                        for episode in episodes {
                            thumbnail(ui, show, episode, actions);
                        }
                    });
                });
        },
    );
}

/// One episode: its still (veiled until watched), a status light, and its label.
fn thumbnail(ui: &mut Ui, show: &ShowView, episode: &EpisodeView, actions: &mut Vec<Action>) {
    let size = vec2(QUEUE - 8.0, (QUEUE - 8.0) * 9.0 / 16.0);
    let (outer, response) = ui.allocate_exact_size(size + vec2(8.0, 6.0), Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let rect = Rect::from_min_size(outer.min + vec2(4.0, 3.0), size);
    let hover = ui
        .ctx()
        .animate_bool_with_time(response.id, response.hovered(), 0.14);
    let painter = ui.painter();

    // The playing one glows crimson.
    if episode.playing {
        for (grow, alpha) in [(6.0, 0.08), (4.0, 0.14), (2.0, 0.24)] {
            painter.rect_stroke(
                rect.expand(grow),
                f32::from(RADIUS) + grow,
                Stroke::new(2.0, ACCENT.gamma_multiply(alpha)),
                egui::StrokeKind::Outside,
            );
        }
    }

    let (top, bottom) = theme::title_colors(&format!("{}{}", show.title, episode.label));
    painter.rect_filled(rect, RADIUS, bottom);
    match &episode.still_url {
        Some(url) => theme::paint_cover(ui, url, rect, 16.0 / 9.0, RADIUS),
        None => theme::vertical_gradient(ui, rect.shrink(f32::from(RADIUS)), top, bottom),
    }
    let painter = ui.painter();
    // Spoiler veil on what you haven't seen; lifts on hover.
    if !episode.watched && !episode.playing {
        let veil = 0.62 * (1.0 - hover);
        painter.rect_filled(
            rect,
            RADIUS,
            Color32::from_rgb(14, 16, 19).gamma_multiply(veil),
        );
    }
    // Shade under the label.
    let shade = Rect::from_min_max(pos2(rect.left(), rect.bottom() - 46.0), rect.max);
    theme::vertical_gradient(
        ui,
        shade,
        Color32::TRANSPARENT,
        Color32::from_black_alpha(200),
    );
    let painter = ui.painter();
    painter.text(
        pos2(rect.left() + 10.0, rect.bottom() - 26.0),
        Align2::LEFT_BOTTOM,
        &episode.label,
        FontId::proportional(11.5),
        Color32::from_white_alpha(200),
    );
    let name = episode
        .title
        .clone()
        .unwrap_or_else(|| episode.file_name.clone());
    let galley = painter.layout(
        name,
        FontId::proportional(13.0),
        Color32::WHITE,
        rect.width() - 20.0,
    );
    let galley = if galley.rows.len() > 1 {
        let first: String = galley.rows[0].text().trim_end().to_owned();
        painter.layout_no_wrap(
            format!("{first}…"),
            FontId::proportional(13.0),
            Color32::WHITE,
        )
    } else {
        galley
    };
    painter.galley(
        pos2(rect.left() + 10.0, rect.bottom() - 24.0),
        galley,
        Color32::WHITE,
    );

    // Progress along the bottom edge.
    let fraction = theme::episode_fraction(episode);
    if fraction > 0.0 && !episode.watched {
        let line = Rect::from_min_max(
            pos2(rect.left() + 10.0, rect.bottom() - 5.0),
            pos2(rect.right() - 10.0, rect.bottom() - 3.0),
        );
        theme::progress_line(ui, line, fraction, ACCENT);
    }

    status_light(ui, rect, episode);
    if episode.playing || hover > 0.0 {
        let color = if episode.playing {
            ACCENT
        } else {
            Color32::WHITE.gamma_multiply(0.35 * hover)
        };
        ui.painter().rect_stroke(
            rect,
            RADIUS,
            Stroke::new(1.5, color),
            egui::StrokeKind::Inside,
        );
    } else {
        ui.painter().rect_stroke(
            rect,
            RADIUS,
            Stroke::new(1.0, Color32::from_white_alpha(18)),
            egui::StrokeKind::Inside,
        );
    }

    let tip = if episode.watched {
        "Watched"
    } else if episode.size > 0 && episode.downloaded >= episode.size {
        "Ready to play"
    } else if episode.wanted {
        "Downloading"
    } else {
        "Not downloaded yet; streams when played"
    };
    let response = response.on_hover_text(format!("{} — {tip}", episode.label));
    if response.clicked() && !episode.playing {
        actions.push(Action::Play {
            show: show.id.clone(),
            file_id: episode.file_id,
        });
    }
}

/// The capsule in the corner: green when on disk, amber while downloading, red when
/// not downloaded; a check once watched.
fn status_light(ui: &Ui, rect: Rect, episode: &EpisodeView) {
    let ready = episode.size > 0 && episode.downloaded >= episode.size;
    let color = if ready {
        GOOD
    } else if episode.wanted {
        WARN
    } else {
        ACCENT
    };
    let pill = Rect::from_min_size(
        pos2(rect.right() - 46.0, rect.top() + 8.0),
        vec2(38.0, 20.0),
    );
    let painter = ui.painter();
    painter.rect_filled(pill, 10, Color32::from_black_alpha(150));
    painter.circle_filled(pos2(pill.right() - 10.0, pill.center().y), 5.0, color);
    if episode.watched {
        painter.text(
            pos2(pill.left() + 11.0, pill.center().y),
            Align2::CENTER_CENTER,
            icons::icon(Icon::Check),
            FontId::proportional(11.0),
            TEXT,
        );
    } else {
        painter.circle_filled(
            pos2(pill.left() + 11.0, pill.center().y),
            2.5,
            color.gamma_multiply(0.6),
        );
    }
}
