//! Following: every followed series as a card that says where it stands (new
//! episode out, airing, or no date yet), how far you are, and what to press.

use crate::ui::i18n::{t, tf};
use eframe::egui::{self, Color32, FontId, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};
use torrent::controller::{Command, Snapshot, TitleList, TitleView, UpcomingView};

use super::Action;
use super::home::{columns_for, episode_code, truncated};
use super::icons::{self, Icon};
use super::theme::{self, ACCENT, MARGIN};

/// Where a followed series stands.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Standing<'a> {
    /// Episodes out that you haven't seen: how many, and the first.
    New(usize, &'a UpcomingView),
    /// The next episode has a date.
    Airing(&'a UpcomingView),
    /// Nothing announced.
    NoDate,
}

impl Standing<'_> {
    const fn rank(&self) -> u8 {
        match self {
            Self::New(..) => 0,
            Self::Airing(_) => 1,
            Self::NoDate => 2,
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Filter {
    #[default]
    All,
    New,
    Airing,
    NoDate,
}

impl Filter {
    const ALL: [(Self, &'static str); 4] = [
        (Self::All, "All"),
        (Self::New, "New"),
        (Self::Airing, "Airing"),
        (Self::NoDate, "No date yet"),
    ];

    const fn keeps(self, standing: &Standing<'_>) -> bool {
        matches!(
            (self, standing),
            (Self::All, _)
                | (Self::New, Standing::New(..))
                | (Self::Airing, Standing::Airing(_))
                | (Self::NoDate, Standing::NoDate)
        )
    }
}

/// Where `title` stands, from the calendar's episodes.
fn standing<'a>(title: &TitleView, upcoming: &'a [UpcomingView], today: i64) -> Standing<'a> {
    let mine = || upcoming.iter().filter(|e| e.title_id == title.id);
    let mut out: Vec<&UpcomingView> = mine().filter(|e| e.aired && !e.watched).collect();
    out.sort_by_key(|e| e.day);
    if let Some(first) = out.first() {
        return Standing::New(out.len(), first);
    }
    mine()
        .filter(|e| !e.aired && e.day >= today)
        .min_by_key(|e| (e.day, e.airstamp.unwrap_or(i64::MAX)))
        .map_or(Standing::NoDate, Standing::Airing)
}

pub fn show(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    let today = torrent::calendar::today();
    let filter_id = ui.make_persistent_id("following-filter");
    let mut filter: Filter = ui.data_mut(|d| d.get_temp(filter_id)).unwrap_or_default();

    let mut shows: Vec<(&TitleView, Standing<'_>)> = snap
        .titles
        .iter()
        .filter(|t| t.follow)
        .map(|t| (t, standing(t, &snap.upcoming, today)))
        .collect();
    shows.sort_by_key(|(t, s)| {
        let day = match s {
            Standing::New(_, e) | Standing::Airing(e) => e.day,
            Standing::NoDate => i64::MAX,
        };
        (s.rank(), day, std::cmp::Reverse(t.last_watched_at))
    });
    let count = |f: Filter| shows.iter().filter(|(_, s)| f.keeps(s)).count();
    let new_episodes: usize = shows
        .iter()
        .map(|(_, s)| if let Standing::New(n, _) = s { *n } else { 0 })
        .sum();

    if !shows.is_empty() {
        theme::publish_bar_stats(
            ui.ctx(),
            vec![
                (new_episodes.to_string(), "new episodes".to_owned()),
                (count(Filter::Airing).to_string(), "still airing".to_owned()),
            ],
        );
    }
    let width = 2.0f32.mul_add(-MARGIN, ui.available_width()).max(320.0);
    ui.add_space(28.0);
    ui.horizontal(|ui| {
        ui.add_space(MARGIN);
        ui.vertical(|ui| {
            ui.set_width(width);
            let heading = |ui: &mut Ui| {
                let shows_word = if shows.len() == 1 { "show" } else { "shows" };
                theme::two_tone(
                    ui,
                    t("Following"),
                    &format!("{} {shows_word}", shows.len()),
                    40.0,
                );
            };
            let controls = |ui: &mut Ui, filter: &mut Filter, actions: &mut Vec<Action>| {
                if !shows.is_empty() {
                    let labels: Vec<String> = Filter::ALL
                        .iter()
                        .map(|(f, name)| format!("{name}  {}", count(*f)))
                        .collect();
                    let selected = Filter::ALL
                        .iter()
                        .position(|(f, _)| f == filter)
                        .unwrap_or(0);
                    if let Some(i) = theme::segmented_tabs(
                        ui,
                        ui.make_persistent_id("following-tabs"),
                        &labels,
                        selected,
                        false,
                        true,
                        0.0,
                        theme::CONTROL_H - 6.0,
                    ) {
                        *filter = Filter::ALL[i].0;
                    }
                }
                if super::calendar::square(ui, Icon::Plus, true)
                    .on_hover_text(t("Find a series to follow"))
                    .clicked()
                {
                    actions.push(Action::Go(super::Screen::Series));
                }
            };
            theme::header_row(ui, 1000.0, heading, |ui| controls(ui, &mut filter, actions));
            ui.add_space(28.0);

            if shows.is_empty() {
                empty(ui, actions);
                return;
            }
            let visible: Vec<&(&TitleView, Standing<'_>)> =
                shows.iter().filter(|(_, s)| filter.keeps(s)).collect();
            if visible.is_empty() {
                ui.label(
                    RichText::new(t("No shows here right now."))
                        .size(14.0)
                        .color(theme::muted()),
                );
                ui.add_space(10.0);
                if theme::secondary_button(ui, t("Show all")).clicked() {
                    filter = Filter::All;
                }
                return;
            }
            let columns = columns_for(width + 16.0, 356.0, 4);
            #[expect(clippy::cast_precision_loss, reason = "1–4 columns")]
            let card_w = 16.0f32.mul_add(-(columns as f32 - 1.0), width) / columns as f32;
            for row in visible.chunks(columns) {
                let (rect, _) = ui.allocate_exact_size(vec2(width, CARD_H), Sense::hover());
                if !ui.is_rect_visible(rect.expand2(vec2(0.0, CARD_H))) {
                    ui.add_space(16.0);
                    continue;
                }
                for (i, (title, standing)) in row.iter().enumerate() {
                    #[expect(clippy::cast_precision_loss, reason = "1–4 columns")]
                    let left = (card_w + 16.0).mul_add(i as f32, rect.left());
                    let card = Rect::from_min_size(pos2(left, rect.top()), vec2(card_w, CARD_H));
                    show_card(ui, title, standing, card, actions);
                }
                ui.add_space(16.0);
            }
        });
    });
    ui.data_mut(|d| d.insert_temp(filter_id, filter));
    ui.add_space(48.0);
}

const CARD_H: f32 = 254.0;

fn show_card(
    ui: &mut Ui,
    title: &TitleView,
    standing: &Standing<'_>,
    rect: Rect,
    actions: &mut Vec<Action>,
) {
    let response = ui
        .interact(
            rect,
            ui.scope_id().with(("follow-card", &title.id)),
            Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let response = crate::ui::access::button(response, &title.name);
    let hover = ui
        .ctx()
        .animate_bool_with_time(response.id, response.hovered(), theme::HOVER_SECS);
    let is_new = matches!(standing, Standing::New(..));
    if is_new {
        theme::rose_panel(ui, rect, theme::RADIUS_PANEL);
    } else {
        ui.painter().rect_filled(
            rect,
            theme::RADIUS_PANEL,
            theme::surface().lerp_to_gamma(theme::surface_hover(), hover),
        );
    }
    if hover > 0.0 {
        ui.painter().rect_stroke(
            rect,
            theme::RADIUS_PANEL,
            Stroke::new(1.0, theme::border().gamma_multiply(hover)),
            egui::StrokeKind::Inside,
        );
    }
    let inner = rect.shrink(20.0);

    // Poster.
    let poster = Rect::from_min_size(inner.min, vec2(76.0, 110.0));
    let (top, bottom) = theme::title_colors(&title.name);
    theme::cover_or_colors(
        ui,
        title.poster_url.as_deref(),
        poster,
        2.0 / 3.0,
        4,
        (top, bottom),
    );

    // Tag, name and one line on where it stands.
    let left = poster.right() + 16.0;
    let text_w = (inner.right() - left).max(60.0);
    let (tag, red) = match standing {
        Standing::New(n, _) if *n > 1 => ("NEW EPISODES", true),
        Standing::New(..) => ("NEW EPISODE", true),
        Standing::Airing(_) => ("AIRING", false),
        Standing::NoDate => ("NO DATE YET", false),
    };
    let tag_rect = tag_pill(ui, pos2(left, inner.top()), tag, red);
    let mut y = tag_rect.bottom() + 10.0;
    let mut name_job = egui::text::LayoutJob::single_section(
        title.name.clone(),
        egui::TextFormat::simple(FontId::proportional(17.0), theme::text()),
    );
    name_job.wrap.max_width = text_w;
    name_job.wrap.max_rows = 2;
    let name = ui.painter().layout_job(name_job);
    let name_h = name.size().y;
    ui.painter().galley(pos2(left, y), name, theme::text());
    y += name_h + 4.0;
    if let Some(line) = truncated(ui, &sub_line(title, standing), 14.0, theme::muted(), text_w) {
        ui.painter().galley(pos2(left, y), line, theme::muted());
    }

    // Progress.
    let line_top = poster.bottom() + 16.0;
    let line = Rect::from_min_size(pos2(inner.left(), line_top), vec2(inner.width(), 14.0));
    #[expect(clippy::cast_precision_loss, reason = "episode counts")]
    let fraction = if title.total > 0 {
        title.watched as f32 / title.total as f32
    } else {
        0.0
    };
    theme::dot_line(ui, line, fraction, theme::text());
    let small = FontId::proportional(12.5);
    let painter = ui.painter();
    if title.total > 0 {
        let at = pos2(inner.left(), line.bottom() + 4.0);
        theme::play_mark(painter, at, 12.5, theme::muted());
        painter.text(
            at + vec2(theme::play_room(12.5), 0.0),
            egui::Align2::LEFT_TOP,
            tf(format!("{} of {} watched", title.watched, title.total)),
            small.clone(),
            theme::muted(),
        );
    }
    let next = match standing {
        Standing::Airing(e) => format!("{} {}", short_code(&e.label), e.when),
        Standing::New(..) | Standing::NoDate => String::new(),
    };
    painter.text(
        pos2(inner.right(), line.bottom() + 4.0),
        egui::Align2::RIGHT_TOP,
        next,
        small,
        theme::muted(),
    );

    // The one thing to press.
    let button = Rect::from_min_max(pos2(inner.left(), inner.bottom() - 48.0), inner.max);
    let (label, play) = action_label(title, standing);
    let (fill, ink) = if is_new {
        (ACCENT, Color32::WHITE)
    } else {
        (theme::sunken(), theme::text())
    };
    let pressed = ui
        .put(
            button,
            egui::Button::new(RichText::new(label).size(15.0).strong().color(ink))
                .fill(fill)
                .stroke(Stroke::NONE)
                .corner_radius(theme::RADIUS_MD),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked();
    if pressed {
        actions.push(if play {
            Action::ResumeTitle(title.id.clone())
        } else {
            Action::OpenLibraryTitle(title.id.clone())
        });
    } else if response.clicked() {
        actions.push(Action::OpenLibraryTitle(title.id.clone()));
    }
    response.context_menu(|ui| {
        if ui
            .button(icons::with_label(Icon::Info, t("Go to show")))
            .clicked()
        {
            actions.push(Action::OpenLibraryTitle(title.id.clone()));
            ui.close();
        }
        if ui
            .button(icons::with_label(Icon::BellOff, t("Unfollow")))
            .clicked()
        {
            actions.push(Action::Send(Command::SetTitleList {
                title: title.id.clone(),
                list: TitleList::Follow,
                on: false,
            }));
            ui.close();
        }
    });
}

/// A small caps tag; returns where it went.
fn tag_pill(ui: &Ui, at: egui::Pos2, text: &str, red: bool) -> Rect {
    let (fill, ink) = if red {
        (ACCENT, Color32::WHITE)
    } else {
        (theme::sunken(), theme::text_soft())
    };
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), FontId::proportional(11.0), ink);
    let rect = Rect::from_min_size(at, galley.size() + vec2(16.0, 8.0));
    ui.painter().rect_filled(rect, theme::RADIUS_XS, fill);
    ui.painter().galley(rect.min + vec2(8.0, 4.0), galley, ink);
    rect
}

/// One line under the name: what's out, what's next, or how far you are.
fn sub_line(title: &TitleView, standing: &Standing<'_>) -> String {
    match standing {
        Standing::New(1, e) => {
            let when = if e.when == "Today" {
                "out today".to_owned()
            } else {
                "is out".to_owned()
            };
            format!("{} {when}", episode_code(&e.label))
        }
        Standing::New(n, _) => tf(format!("{n} new episodes")),
        Standing::Airing(e) => {
            let when = e
                .time
                .as_ref()
                .map_or_else(|| e.when.clone(), |t| format!("{} {t}", e.when));
            format!("{} · {when}", episode_code(&e.label))
        }
        Standing::NoDate if title.total > 0 && title.watched >= title.total => {
            t("Up to date").to_owned()
        }
        Standing::NoDate if title.total > title.watched => {
            tf(format!("{} left to watch", title.total - title.watched))
        }
        Standing::NoDate => t("Waiting for news").to_owned(),
    }
}

/// The button: play the next episode when there is one, else open the show.
fn action_label(title: &TitleView, standing: &Standing<'_>) -> (String, bool) {
    if let Some(next) = &title.up_next {
        let code = episode_code(&next.label);
        let verb = if next.resume { t("Resume") } else { t("Play") };
        let verb = if matches!(standing, Standing::NoDate) && !next.resume && title.watched > 0 {
            t("Continue")
        } else {
            verb
        };
        return (format!("{verb} {code}").trim().to_owned(), true);
    }
    (t("Open show").to_owned(), false)
}

/// `S02E08` → `E8`, for the small "next" note.
fn short_code(label: &str) -> String {
    label
        .split_once('E')
        .and_then(|(_, n)| n.parse::<u32>().ok())
        .map_or_else(|| label.to_owned(), |n| format!("E{n}"))
}

fn empty(ui: &mut Ui, actions: &mut Vec<Action>) {
    egui::Frame::new()
        .fill(theme::surface())
        .corner_radius(theme::RADIUS_PANEL)
        .inner_margin(28.0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width().min(560.0));
            theme::two_tone(ui, t("Follow a series"), "and never miss an episode", 22.0);
            ui.add_space(10.0);
            ui.label(
                RichText::new(t(
                    "Open a series and press Follow. New episodes show up here and on the \
                     calendar, and Sajilo fetches each one as it airs.",
                ))
                .size(14.0)
                .color(theme::text_soft()),
            );
            ui.add_space(16.0);
            if theme::Btn::new(t("Find a series"), theme::Kind::Primary)
                .size(theme::Size::Medium)
                .show(ui)
                .clicked()
            {
                actions.push(Action::Go(super::Screen::Series));
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ep(title: &str, day: i64, aired: bool) -> UpcomingView {
        UpcomingView {
            title_id: title.to_owned(),
            label: format!("S02E0{day}"),
            day,
            aired,
            ..UpcomingView::default()
        }
    }

    fn title(id: &str) -> TitleView {
        TitleView {
            id: id.to_owned(),
            follow: true,
            ..TitleView::default()
        }
    }

    #[test]
    fn new_beats_airing_beats_no_date() {
        let list = vec![
            ep("a", 1, true),
            ep("a", 2, true),
            ep("a", 9, false),
            ep("b", 8, false),
            ep("b", 6, false),
        ];
        assert!(matches!(standing(&title("a"), &list, 5), Standing::New(2, e) if e.day == 1));
        assert!(matches!(standing(&title("b"), &list, 5), Standing::Airing(e) if e.day == 6));
        assert_eq!(standing(&title("c"), &list, 5), Standing::NoDate);
        let mut seen = ep("d", 1, true);
        seen.watched = true;
        assert_eq!(standing(&title("d"), &[seen], 5), Standing::NoDate);
    }

    #[test]
    fn filters_and_words() {
        let e = ep("a", 3, false);
        assert!(Filter::Airing.keeps(&Standing::Airing(&e)));
        assert!(!Filter::New.keeps(&Standing::Airing(&e)));
        assert!(Filter::All.keeps(&Standing::NoDate));
        assert_eq!(short_code("S02E08"), "E8");
        assert_eq!(short_code("Special"), "Special");
        let mut t = title("a");
        t.total = 10;
        t.watched = 10;
        assert_eq!(sub_line(&t, &Standing::NoDate), "Up to date");
        t.watched = 4;
        assert_eq!(sub_line(&t, &Standing::NoDate), "6 left to watch");
        assert_eq!(
            action_label(&t, &Standing::NoDate),
            ("Open show".to_owned(), false)
        );
    }
}
