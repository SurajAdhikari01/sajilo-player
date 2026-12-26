//! "What fits tonight?": three titles from the library for the time there is,
//! each with why, so choosing takes seconds.

use eframe::egui::{self, Align2, FontId, Rect, Sense, Ui, vec2};
use torrent::controller::TitleView;

use super::Action;
use super::i18n::{t, tf};
use super::icons::{self, Icon};
use super::theme;

/// The time there is, and the most minutes it holds.
const TIMES: [(&str, u32); 3] = [
    ("Half an hour", 35),
    ("An hour and a half", 95),
    ("All evening", 24 * 60),
];
const SHOWN: usize = 3;

/// What was asked for, kept while the panel is open.
#[derive(Clone, Copy, Default)]
pub struct Tonight {
    time: usize,
    /// How many times other picks were asked for.
    turn: usize,
}

/// Why a title is picked, best reason first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Why {
    PartWay,
    NextEpisode,
    Watchlist,
    Favorite,
    Unseen,
}

impl Why {
    const fn of(title: &TitleView) -> Self {
        match &title.up_next {
            Some(next) if next.resume => Self::PartWay,
            Some(_) => Self::NextEpisode,
            None if title.watchlist => Self::Watchlist,
            None if title.favorite => Self::Favorite,
            None => Self::Unseen,
        }
    }

    fn line(self, minutes: Option<u32>) -> String {
        let why = match self {
            Self::PartWay => {
                return minutes.map_or_else(
                    || t("Pick up where you left off").to_owned(),
                    |m| tf(format!("{m} min left")),
                );
            }
            Self::NextEpisode => t("Your next episode"),
            Self::Watchlist => t("On your watchlist"),
            Self::Favorite => t("One of your favorites"),
            Self::Unseen => t("Not watched yet"),
        };
        minutes.map_or_else(
            || why.to_owned(),
            |m| format!("{why} · {}", tf(format!("{m} min"))),
        )
    }
}

/// The titles that fit in `most` minutes, best reason first; `turn` moves on to
/// others of them. One whose length isn't known fits only a whole evening.
fn picks(titles: &[&TitleView], most: u32, turn: usize) -> Vec<(usize, Why)> {
    let evening = most >= 24 * 60;
    let mut fits: Vec<(usize, Why)> = titles
        .iter()
        .enumerate()
        .filter(|(_, title)| title.total == 0 || title.watched < title.total)
        .filter(|(_, title)| title.minutes_left.map_or(evening, |m| m > 0 && m <= most))
        .map(|(i, title)| (i, Why::of(title)))
        .collect();
    fits.sort_by_key(|(i, why)| {
        let recent = titles
            .get(*i)
            .map_or(0, |title| title.last_watched_at.max(title.added_at));
        (*why, std::cmp::Reverse(recent))
    });
    if fits.is_empty() {
        return fits;
    }
    let start = (turn * SHOWN) % fits.len();
    fits.rotate_left(start);
    fits.truncate(SHOWN);
    fits
}

/// The panel. Returns false when closed.
pub fn show(
    ui: &mut Ui,
    titles: &[&TitleView],
    asked: &mut Tonight,
    actions: &mut Vec<Action>,
) -> bool {
    let mut open = true;
    egui::Frame::new()
        .fill(theme::surface())
        .corner_radius(theme::RADIUS_PANEL)
        .inner_margin(vec2(24.0, 22.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let most = TIMES.get(asked.time).map_or(u32::MAX, |(_, m)| *m);
            let found = picks(titles, most, asked.turn);
            theme::header_row(
                ui,
                720.0,
                |ui| theme::two_tone(ui, t("What fits"), t("tonight?"), 24.0),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let labels: Vec<String> =
                        TIMES.iter().map(|(name, _)| (*name).to_owned()).collect();
                    if let Some(time) = theme::segmented_tabs(
                        ui,
                        ui.scope_id().with("tonight-time"),
                        &labels,
                        asked.time,
                        false,
                        true,
                        0.0,
                        theme::CONTROL_H,
                    ) {
                        *asked = Tonight { time, turn: 0 };
                    }
                    if theme::control_pill(
                        ui,
                        &icons::with_label(Icon::Shuffle, t("Others")),
                        false,
                    )
                    .clicked()
                    {
                        asked.turn += 1;
                    }
                    if theme::control_pill(ui, &icons::with_label(Icon::X, t("Close")), false)
                        .clicked()
                    {
                        open = false;
                    }
                },
            );
            ui.add_space(18.0);
            if found.is_empty() {
                ui.label(
                    egui::RichText::new(t(
                        "Nothing in your library fits. Give it more time, or add something new.",
                    ))
                    .color(theme::muted()),
                );
                return;
            }
            cards(ui, titles, &found, actions);
        });
    open
}

fn cards(ui: &mut Ui, titles: &[&TitleView], found: &[(usize, Why)], actions: &mut Vec<Action>) {
    const GAP: f32 = 14.0;
    const HIGH: f32 = 116.0;
    let across = super::home::columns_for(ui.available_width(), 250.0, SHOWN);
    #[expect(clippy::cast_precision_loss, reason = "at most three columns")]
    let each = (GAP.mul_add(-(across as f32 - 1.0), ui.available_width())) / across as f32;
    for row in found.chunks(across) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = GAP;
            for (index, why) in row {
                if let Some(title) = titles.get(*index) {
                    card(ui, title, *why, vec2(each, HIGH), actions);
                }
            }
        });
        ui.add_space(GAP);
    }
}

/// One pick: its poster, name and why; a click plays it, or opens a title
/// that was never started.
fn card(ui: &mut Ui, title: &TitleView, why: Why, size: egui::Vec2, actions: &mut Vec<Action>) {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let response = super::access::button(response, &title.name)
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let fill = if response.hovered() || response.has_focus() {
        theme::surface_hover()
    } else {
        theme::sunken()
    };
    ui.painter().rect_filled(rect, theme::RADIUS_MD, fill);
    let poster = Rect::from_min_size(rect.min + vec2(10.0, 10.0), vec2(64.0, 96.0));
    theme::cover_or_colors(
        ui,
        title.poster_url.as_deref(),
        poster,
        2.0 / 3.0,
        6,
        theme::title_colors(&title.name),
    );
    let left = poster.right() + 14.0;
    let width = rect.right() - 14.0 - left;
    let top = rect.center().y - 34.0;
    let name = FontId::new(16.0, theme::semibold());
    if let Some(g) = super::home::fit(ui, &title.name, name, theme::text(), width) {
        ui.painter().galley(egui::pos2(left, top), g, theme::text());
    }
    let line = why.line(title.minutes_left);
    if let Some(g) = super::home::truncated(ui, &line, 13.0, theme::muted(), width) {
        ui.painter()
            .galley(egui::pos2(left, top + 25.0), g, theme::muted());
    }
    let plays = title.up_next.is_some();
    ui.painter().text(
        egui::pos2(left, top + 50.0),
        Align2::LEFT_TOP,
        if plays {
            icons::with_label(Icon::Play, t("Play"))
        } else {
            icons::with_label(Icon::Info, t("Open"))
        },
        FontId::new(13.5, theme::semibold()),
        theme::ACCENT,
    );
    if response.clicked() {
        actions.push(if plays {
            Action::ResumeTitle(title.id.clone())
        } else {
            Action::OpenLibraryTitle(title.id.clone())
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use torrent::controller::VideoRef;

    fn title(minutes: Option<u32>, resume: Option<bool>) -> TitleView {
        TitleView {
            minutes_left: minutes,
            total: 1,
            up_next: resume.map(|resume| VideoRef {
                resume,
                ..VideoRef::default()
            }),
            ..TitleView::default()
        }
    }

    #[test]
    fn only_what_fits_is_picked_and_what_is_begun_comes_first() {
        let film = title(Some(120), None);
        let episode = title(Some(24), Some(false));
        let half = title(Some(20), Some(true));
        let unknown = title(None, None);
        let done = TitleView {
            watched: 1,
            ..title(Some(20), None)
        };
        let all = [&film, &episode, &half, &unknown, &done];
        let of = |most| picks(&all, most, 0).into_iter().map(|(i, _)| i);
        assert_eq!(of(35).collect::<Vec<_>>(), [2, 1]);
        assert_eq!(of(24 * 60).collect::<Vec<_>>(), [2, 1, 0]);
        // Asking for others shows the rest first.
        assert_eq!(picks(&all, 24 * 60, 1).first().map(|(i, _)| *i), Some(3));
    }
}
