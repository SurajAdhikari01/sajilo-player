//! The episode drawer: seasons, rows, readiness and what plays next.

use super::{
    ACCENT, Align2, Color32, DrawerEpisode, FontId, Icon, NOT_HELD, PlayerAction, Rect, Sense,
    Stroke, Ui, access, alpha, egui, format_minutes, icons, menu_heading, pos2, theme, vec2,
};
use crate::ui::i18n::{t, tf};

/// The ring on the Episodes button: how much of the next episode is on disk, so
/// it is clear at a glance whether it will start straight away. A small dot
/// once it is all there; nothing when it is not downloading.
pub(super) fn next_download_ring(ui: &Ui, rect: Rect, next: Option<&DrawerEpisode>) {
    let Some(readiness) = next.map(readiness) else {
        return;
    };
    let center = rect.center();
    match readiness {
        Readiness::Ready => {
            ui.painter().circle(
                center + vec2(11.0, -11.0),
                3.5,
                theme::good(),
                Stroke::new(1.5, theme::OVER_VIDEO),
            );
        }
        Readiness::Downloading(done) => {
            let radius = 17.5;
            ui.painter().circle_stroke(
                center,
                radius,
                Stroke::new(2.0, Color32::from_white_alpha(28)),
            );
            progress_arc(
                ui.painter(),
                center,
                radius,
                done,
                Stroke::new(2.0, theme::info().gamma_multiply(0.9)),
            );
        }
        Readiness::Streams => {}
    }
}

/// Width of the episode list.
pub(super) const EPISODE_MENU_WIDTH: f32 = 400.0;

/// "Episodes" with how many of them are watched.
pub(super) fn episode_heading(
    ui: &mut Ui,
    episodes: &[DrawerEpisode],
    season: &mut Option<u32>,
) -> bool {
    let seasons = episode_seasons(episodes);
    let shown: Vec<&DrawerEpisode> = episodes.iter().filter(|e| e.season == *season).collect();
    let watched = shown.iter().filter(|e| e.watched).count();
    let summary = match season {
        Some(number) if seasons.len() > 1 => tf(format!(
            "Season {number}  ·  {watched} of {} watched",
            shown.len()
        )),
        _ => tf(format!("{watched} of {} watched", shown.len())),
    };
    // The same title row as every other player menu, buttons where Cast has its own.
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
    ui.painter().text(
        pos2(rect.left() + 8.0, rect.center().y),
        Align2::LEFT_CENTER,
        t("Episodes"),
        FontId::proportional(16.0),
        Color32::WHITE,
    );
    let mut changed = false;
    if seasons.len() > 1 {
        let at = seasons.iter().position(|s| s == season).unwrap_or(0);
        let next =
            Rect::from_center_size(pos2(rect.right() - 18.0, rect.center().y), vec2(30.0, 30.0));
        let previous = next.translate(vec2(-34.0, 0.0));
        for (button, icon, tip, to) in [
            (
                previous,
                Icon::ChevronLeft,
                t("Previous season"),
                at.checked_sub(1),
            ),
            (
                next,
                Icon::ChevronRight,
                t("Next season"),
                Some(at + 1).filter(|&i| i < seasons.len()),
            ),
        ] {
            if season_button(ui, button, icon, tip, to.is_some()).clicked()
                && let Some(to) = to
            {
                *season = seasons[to];
                changed = true;
            }
        }
    }
    ui.add_space(6.0);
    menu_heading(ui, &summary);
    changed
}

/// A round chevron button in the episode heading; faint and inert when there is
/// no season that way.
pub(super) fn season_button(
    ui: &Ui,
    rect: Rect,
    icon: Icon,
    tip: &str,
    enabled: bool,
) -> egui::Response {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let response = ui
        .interact(rect, ui.scope_id().with(tip), sense)
        .on_hover_text(tip);
    let response = access::button(response, tip);
    let fill = if enabled && response.hovered() {
        Color32::from_white_alpha(34)
    } else {
        Color32::from_white_alpha(14)
    };
    ui.painter()
        .circle_filled(rect.center(), rect.width() / 2.0, fill);
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        icons::icon(icon),
        FontId::proportional(16.0),
        Color32::from_white_alpha(if enabled { 235 } else { 60 }),
    );
    if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    }
}

/// The seasons of a series in order; one `None` when episodes have no season.
pub(super) fn episode_seasons(episodes: &[DrawerEpisode]) -> Vec<Option<u32>> {
    let mut seasons: Vec<Option<u32>> = episodes.iter().map(|e| e.season).collect();
    seasons.sort_unstable();
    seasons.dedup();
    seasons
}

/// The season the list opens on: the one playing, else the first.
pub(super) fn default_season(episodes: &[DrawerEpisode]) -> Option<u32> {
    episodes
        .iter()
        .find(|e| e.playing)
        .or_else(|| episodes.first())
        .and_then(|e| e.season)
}

/// One season's episodes. The one playing stands out, watched ones fade back,
/// and clicking another plays it. When `scroll` is set the list scrolls to the
/// episode playing, or to the first unwatched one.
pub(super) fn episode_list(
    ui: &mut Ui,
    episodes: &[DrawerEpisode],
    season: Option<u32>,
    actions: &mut Vec<PlayerAction>,
) {
    let next = up_next(episodes).map(|e| e.file_id);
    ui.spacing_mut().item_spacing.y = 2.0;
    for episode in episodes.iter().filter(|e| e.season == season) {
        let row = episode_row(ui, episode, next == Some(episode.file_id));
        if !episode.playing && row.clicked() {
            if episode.file_id != NOT_HELD {
                actions.push(PlayerAction::PlayEpisode(episode.file_id));
            } else if let (Some(season), Some(number)) = (episode.season, episode.episode) {
                actions.push(PlayerAction::FindEpisode {
                    season,
                    episode: number,
                });
            }
            ui.close();
        }
    }
}

/// Height of the episode menu above its list: the title row and the season line,
/// with the card's margins.
pub(super) const EPISODE_HEADING: f32 = 84.0;

/// Height of one row in the episode menu.
pub(super) const EPISODE_ROW: f32 = 54.0;

/// Which row of `season` the episode menu opens on: the one playing, else the
/// first not watched.
pub(super) fn episode_scroll_index(
    episodes: &[DrawerEpisode],
    season: Option<u32>,
) -> Option<usize> {
    let mut shown = episodes.iter().filter(|e| e.season == season);
    let playing = shown.clone().position(|e| e.playing);
    playing.or_else(|| shown.position(|e| !e.watched))
}

/// One episode: its number, the name, a status line, and a thin bar for how far
/// it was watched (or, while it downloads, how much is on disk).
pub(super) fn episode_row(ui: &mut Ui, episode: &DrawerEpisode, is_next: bool) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), EPISODE_ROW), Sense::click());
    let response =
        crate::ui::access::button(response, episode.title.as_deref().unwrap_or(&episode.label));
    let response = if episode.playing {
        response
    } else {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    };
    let painter = ui.painter();
    let hover = ui
        .ctx()
        .animate_bool_with_time(response.id, response.hovered(), theme::HOVER_SECS);
    if episode.playing {
        painter.rect_filled(rect, theme::RADIUS_MD, ACCENT.gamma_multiply(0.12));
        let bar = Rect::from_min_size(
            pos2(rect.left() + 2.0, rect.top() + 12.0),
            vec2(3.0, rect.height() - 24.0),
        );
        painter.rect_filled(bar, 2, ACCENT);
    } else if hover > 0.0 {
        painter.rect_filled(
            rect,
            theme::RADIUS_MD,
            Color32::from_white_alpha(alpha(14.0 * hover)),
        );
    }
    let state = readiness(episode);
    let faded = episode.watched && !episode.playing;
    let strength = if faded { 0.5 } else { 1.0 };

    // The number, or what a click does.
    let number_at = pos2(rect.left() + 26.0, rect.center().y);
    let (mark, size, color) = if episode.playing {
        (icons::icon(Icon::AudioLines), 17.0, ACCENT)
    } else if hover > 0.5 {
        (icons::icon(Icon::Play), 15.0, Color32::WHITE)
    } else {
        let number = episode
            .episode
            .map_or_else(|| episode.label.clone(), |n| n.to_string());
        (
            number,
            15.0,
            Color32::from_white_alpha(alpha(150.0 * strength)),
        )
    };
    painter.text(
        number_at,
        Align2::CENTER_CENTER,
        mark,
        FontId::proportional(size),
        color,
    );

    // Name and status.
    let left = rect.left() + 50.0;
    let right = rect.right() - 36.0;
    let name = episode
        .title
        .clone()
        .unwrap_or_else(|| episode.label.clone());
    let name_color = Color32::from_white_alpha(alpha(if episode.playing {
        255.0
    } else {
        235.0 * strength
    }));
    let mut job =
        egui::text::LayoutJob::simple_singleline(name, FontId::proportional(14.5), name_color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(right - left);
    let galley = painter.layout_job(job);
    painter.galley(pos2(left, rect.top() + 9.0), galley, name_color);
    let mut job = egui::text::LayoutJob::simple_singleline(
        episode_subline(episode),
        FontId::proportional(12.0),
        theme::muted().gamma_multiply(strength.max(0.8)),
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(right - left);
    let galley = painter.layout_job(job);
    painter.galley(pos2(left, rect.top() + 29.0), galley, Color32::WHITE);

    // Right-hand mark: watched, on disk, or how much is downloaded.
    let mark = pos2(rect.right() - 18.0, rect.center().y);
    if faded {
        painter.text(
            mark,
            Align2::CENTER_CENTER,
            icons::icon(Icon::Check),
            FontId::proportional(15.0),
            theme::good().gamma_multiply(0.7),
        );
    } else if !episode.playing {
        match state {
            // A blue ring fills as it downloads and turns green once it is all there.
            Readiness::Ready => {
                painter.circle_stroke(mark, 7.0, Stroke::new(2.0, theme::good()));
            }
            Readiness::Downloading(done) => {
                painter.circle_stroke(
                    mark,
                    7.0,
                    Stroke::new(2.0, theme::info().gamma_multiply(0.35)),
                );
                progress_arc(painter, mark, 7.0, done, Stroke::new(2.0, theme::info()));
            }
            Readiness::Streams => {
                painter.circle_stroke(
                    mark,
                    7.0,
                    Stroke::new(2.0, theme::info().gamma_multiply(0.35)),
                );
            }
        }
    }

    // How far it was watched, along the bottom of the text.
    if episode.progress > 0.0 {
        let track = Rect::from_min_max(
            pos2(left, rect.bottom() - 6.0),
            pos2(right, rect.bottom() - 4.0),
        );
        painter.rect_filled(track, 1, Color32::from_white_alpha(18));
        let mut done = track;
        done.set_width(track.width() * episode.progress.clamp(0.0, 1.0));
        painter.rect_filled(done, 1, ACCENT);
    }
    if episode.playing {
        response
    } else {
        response.on_hover_text(episode_status(episode, is_next))
    }
}

/// The line under an episode's name: its code and length, or the time left.
pub(super) fn episode_subline(episode: &DrawerEpisode) -> String {
    let code = episode.title.is_some().then_some(episode.label.as_str());
    let length = if episode.progress > 0.0 && !episode.watched && episode.duration > 0.0 {
        let left = episode.duration * (1.0 - f64::from(episode.progress));
        Some(tf(format!("{} left", format_minutes(left))))
    } else {
        (episode.duration > 0.0).then(|| format_minutes(episode.duration))
    };
    code.into_iter()
        .chain(length.as_deref())
        .collect::<Vec<_>>()
        .join("  ·  ")
}

/// A clockwise arc from the top, `done` (0 to 1) of the way round.
pub(in crate::ui) fn progress_arc(
    painter: &egui::Painter,
    center: egui::Pos2,
    radius: f32,
    done: f32,
    stroke: Stroke,
) {
    let steps = 40;
    let points: Vec<egui::Pos2> = (0..=steps)
        .map(|i| {
            #[expect(
                clippy::cast_precision_loss,
                reason = "a few dozen points along an arc"
            )]
            let t = i as f32 / steps as f32;
            let angle = done
                .clamp(0.0, 1.0)
                .mul_add(t * std::f32::consts::TAU, -std::f32::consts::FRAC_PI_2);
            center + radius * vec2(angle.cos(), angle.sin())
        })
        .collect();
    painter.add(egui::Shape::line(points, stroke));
}

/// What an episode's marks mean, in words, for its tooltip. The next episode
/// says whether it is ready to start at once.
pub(super) fn episode_status(episode: &DrawerEpisode, is_next: bool) -> String {
    let length = (episode.duration > 0.0).then(|| format_minutes(episode.duration));
    let with_length = |text: &str| {
        length
            .as_ref()
            .map_or_else(|| text.to_owned(), |l| format!("{text}  ·  {l}"))
    };
    if episode.playing {
        return t("Now playing").to_owned();
    }
    if is_next {
        return match readiness(episode) {
            Readiness::Ready => t("Up next  ·  Downloaded, starts at once").to_owned(),
            Readiness::Downloading(done) => {
                tf(format!("Up next  ·  {:.0}% downloaded", done * 100.0))
            }
            Readiness::Streams => t("Up next  ·  Streams when played").to_owned(),
        };
    }
    if episode.watched {
        with_length(t("Watched"))
    } else {
        match readiness(episode) {
            Readiness::Ready => t("Downloaded").to_owned(),
            Readiness::Downloading(done) => tf(format!("Downloading  {:.0}%", done * 100.0)),
            Readiness::Streams => t("Streams when played").to_owned(),
        }
    }
}

/// Whether an episode is on disk, partly downloaded, or will stream.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Readiness {
    Ready,
    /// This share of it is on disk, 0 to 1.
    Downloading(f32),
    Streams,
}

pub(super) fn readiness(episode: &DrawerEpisode) -> Readiness {
    if episode.ready {
        Readiness::Ready
    } else if !episode.deleted && episode.downloaded > 0.0 {
        Readiness::Downloading(episode.downloaded.min(1.0))
    } else {
        Readiness::Streams
    }
}

/// The episode after the one playing, in list order.
pub(super) fn up_next(episodes: &[DrawerEpisode]) -> Option<&DrawerEpisode> {
    let playing = episodes.iter().position(|e| e.playing)?;
    episodes.get(playing + 1)
}
