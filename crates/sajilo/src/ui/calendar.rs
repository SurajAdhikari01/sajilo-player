//! Calendar page (`B5`): Agenda, Week and Month views of followed series' air
//! dates, beside a red card for the next episode to air.

use crate::ui::i18n::{t, tf};
use std::collections::BTreeMap;

use eframe::egui::{self, Color32, FontId, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};
use torrent::calendar;
use torrent::controller::{Snapshot, UpcomingView};

use super::Action;
use super::home::{countdown, episode_code, next_to_air, truncated};
use super::icons::{self, Icon};
use super::theme::{self, ACCENT, MARGIN};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum CalendarMode {
    Agenda,
    #[default]
    Week,
    Month,
}

/// Corner radius of cards and day boxes.
const RADIUS: u8 = theme::RADIUS_PANEL;
/// A card in a week column: rounded more than the columns, its artwork inset.
const WEEK_CARD_RADIUS: u8 = theme::RADIUS_MD;
/// The red card's width when there is room for it.
const ASIDE_W: f32 = 340.0;
/// Below this page width the red card goes away and the views get the room.
const ASIDE_FROM: f32 = 1040.0;
/// Narrowest a week column may get before the week shows as rows.
const COLUMN_MIN: f32 = 118.0;

pub fn show(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    let today = calendar::today();
    let now = i64::try_from(torrent::library::now_secs()).unwrap_or(i64::MAX);
    let mode_id = ui.make_persistent_id("calendar_mode");
    let offset_id = ui.make_persistent_id("calendar_offset");
    let mut mode = ui.data_mut(|d| d.get_temp::<CalendarMode>(mode_id).unwrap_or_default());
    let mut offset = ui.data_mut(|d| d.get_temp::<i64>(offset_id).unwrap_or(0));

    let width = 2.0f32.mul_add(-MARGIN, ui.available_width()).max(320.0);
    let upcoming = &snap.upcoming;
    let by_day = group_by_day(upcoming);
    ui.add_space(28.0);
    ui.horizontal(|ui| {
        ui.add_space(MARGIN);
        ui.vertical(|ui| {
            ui.set_width(width);
            header(ui, upcoming, today, &mut mode, &mut offset);
            ui.add_space(24.0);
            if upcoming.is_empty() {
                empty_state(ui, actions);
                return;
            }
            let aside = width >= ASIDE_FROM;
            let main_w = if aside { width - ASIDE_W - 16.0 } else { width };
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 16.0;
                // The week's columns run as tall as the aside beside them.
                let mut aside_h = 0.0;
                if aside {
                    let focus = focus_day(mode, today, offset);
                    let shown = ui.vertical(|ui| {
                        ui.set_width(ASIDE_W);
                        next_aside(ui, upcoming, (today, now), focus, mode, actions)
                    });
                    aside_h = shown.response.rect.height();
                    let picked = shown.inner;
                    if let Some(day) = picked {
                        mode = if mode == CalendarMode::Month {
                            CalendarMode::Week
                        } else {
                            mode
                        };
                        offset = (week_start(day) - week_start(today)) / 7;
                    }
                }
                ui.vertical(|ui| {
                    ui.set_width(main_w);
                    match mode {
                        CalendarMode::Week => {
                            let start = week_start(today) + offset * 7;
                            if gap_columns(main_w) >= COLUMN_MIN {
                                week_columns(ui, main_w, (today, start), aside_h, &by_day, actions);
                            } else {
                                let week: Vec<&UpcomingView> = (start..start + 7)
                                    .filter_map(|d| by_day.get(&d))
                                    .flatten()
                                    .copied()
                                    .collect();
                                agenda(
                                    ui,
                                    main_w,
                                    today,
                                    &week,
                                    t("Nothing airs this week."),
                                    actions,
                                );
                            }
                        }
                        CalendarMode::Agenda => {
                            let from = agenda_start(today, offset);
                            let items = agenda_items(upcoming, from);
                            agenda(
                                ui,
                                main_w,
                                today,
                                &items,
                                t("Nothing scheduled from here on."),
                                actions,
                            );
                        }
                        CalendarMode::Month => {
                            month_grid(ui, main_w, today, offset, &by_day, actions);
                        }
                    }
                });
            });
        });
    });

    ui.data_mut(|d| {
        d.insert_temp(mode_id, mode);
        d.insert_temp(offset_id, offset);
    });
    ui.add_space(48.0);
}

/// Month and year big on the left, this week's numbers, then the view tabs
/// and the arrows on the right (wrapping under on a narrow window).
fn header(
    ui: &mut Ui,
    upcoming: &[UpcomingView],
    today: i64,
    mode: &mut CalendarMode,
    offset: &mut i64,
) {
    let focus = focus_day(*mode, today, *offset);
    let (year, month, _) = calendar::ymd(focus);
    let (from, to, span) = if *mode == CalendarMode::Month {
        let first = month_start(year, month, today);
        (
            first,
            first + i64::from(days_in_month(year, month)),
            t("This month"),
        )
    } else {
        let start = week_start(focus);
        (
            start,
            start + 7,
            if *offset == 0 {
                t("This week")
            } else {
                t("That week")
            },
        )
    };
    let episodes = upcoming
        .iter()
        .filter(|e| (from..to).contains(&e.day))
        .count();
    let premieres = upcoming
        .iter()
        .filter(|e| e.day >= today && is_premiere(&e.label))
        .count();

    let mut numbers = vec![(
        episodes.to_string(),
        tf(format!("episodes {}", span.to_lowercase())),
    )];
    if premieres > 0 {
        numbers.push((premieres.to_string(), "new seasons".to_owned()));
    }
    theme::publish_bar_stats(ui.ctx(), numbers);
    let title_and_numbers = |ui: &mut Ui| {
        theme::two_tone(ui, month_name(month), &year.to_string(), 40.0);
    };
    let controls = |ui: &mut Ui, mode: &mut CalendarMode, offset: &mut i64| {
        let views = [
            t("Agenda").to_owned(),
            t("Week").to_owned(),
            t("Month").to_owned(),
        ];
        let selected = match *mode {
            CalendarMode::Agenda => 0,
            CalendarMode::Week => 1,
            CalendarMode::Month => 2,
        };
        if let Some(picked) = theme::segmented_tabs(
            ui,
            ui.make_persistent_id("calendar_mode_tabs"),
            &views,
            selected,
            false,
            true,
            0.0,
            theme::CONTROL_H,
        ) {
            let next = [
                CalendarMode::Agenda,
                CalendarMode::Week,
                CalendarMode::Month,
            ][picked];
            if next != *mode {
                *mode = next;
                *offset = 0;
            }
        }
        ui.add_space(4.0);
        let unit = if *mode == CalendarMode::Month {
            "month"
        } else {
            "week"
        };
        if square(ui, Icon::ChevronLeft, false)
            .on_hover_text(format!("Previous {unit}"))
            .clicked()
        {
            *offset -= 1;
        }
        let today_button = ui.add_enabled(
            *offset != 0,
            egui::Button::new(RichText::new(t("Today")).size(14.0).strong())
                .fill(theme::surface())
                .stroke(Stroke::NONE)
                .corner_radius(theme::CONTROL_RADIUS)
                .min_size(vec2(0.0, theme::CONTROL_H)),
        );
        if today_button.clicked() {
            *offset = 0;
        }
        if square(ui, Icon::ChevronRight, true)
            .on_hover_text(tf(format!("Next {unit}")))
            .clicked()
        {
            *offset += 1;
        }
    };

    theme::header_row(ui, 980.0, title_and_numbers, |ui| {
        controls(ui, mode, offset);
    });
}

/// A square icon button as tall as the tabs; `dark` fills it with the text colour.
pub(super) fn square(ui: &mut Ui, icon: Icon, dark: bool) -> egui::Response {
    let (fill, ink) = if dark {
        (theme::text(), theme::bg())
    } else {
        (theme::surface(), theme::text())
    };
    ui.add(
        egui::Button::new(RichText::new(icons::icon(icon)).size(17.0).color(ink))
            .fill(fill)
            .stroke(Stroke::NONE)
            .corner_radius(theme::CONTROL_RADIUS)
            .min_size(vec2(theme::CONTROL_H, theme::CONTROL_H)),
    )
    .on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn empty_state(ui: &mut Ui, actions: &mut Vec<Action>) {
    egui::Frame::new()
        .fill(theme::surface())
        .corner_radius(f32::from(RADIUS))
        .inner_margin(28.0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width().min(560.0));
            theme::two_tone(ui, t("Nothing on"), t("the calendar yet"), 22.0);
            ui.add_space(10.0);
            ui.label(
                RichText::new(t(
                    "Follow a series and its new episodes show up here on the day they air. \
                     Sajilo fetches each one as it comes out.",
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

fn group_by_day(upcoming: &[UpcomingView]) -> BTreeMap<i64, Vec<&UpcomingView>> {
    let mut map: BTreeMap<i64, Vec<&UpcomingView>> = BTreeMap::new();
    for item in upcoming {
        map.entry(item.day).or_default().push(item);
    }
    for items in map.values_mut() {
        items.sort_by_key(|e| e.airstamp.unwrap_or(i64::MAX));
    }
    map
}

/// The red card: what airs next and when, a button to it, and a small month
/// to jump to any week. Returns the day picked in the small month.
fn next_aside(
    ui: &mut Ui,
    upcoming: &[UpcomingView],
    (today, now): (i64, i64),
    focus: i64,
    mode: CalendarMode,
    actions: &mut Vec<Action>,
) -> Option<i64> {
    let white = Color32::WHITE;
    let soft = Color32::from_white_alpha(175);
    let mut picked = None;
    egui::Frame::new()
        .fill(ACCENT)
        .corner_radius(f32::from(RADIUS))
        .inner_margin(28.0)
        .show(ui, |ui| {
            ui.set_width(ASIDE_W - 56.0);
            ui.set_min_height(484.0);
            ui.spacing_mut().item_spacing.y = 4.0;
            theme::two_tone_in(ui, t("Next"), "to air", 22.0, white, soft);
            ui.add_space(14.0);
            if let Some(next) = next_to_air(upcoming, now) {
                let big = next
                    .airstamp
                    .map_or_else(|| next.when.clone(), |stamp| countdown(stamp - now));
                ui.label(RichText::new(big).size(56.0).strong().color(white));
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_secs(30));
                ui.add_space(10.0);
                ui.add(
                    egui::Label::new(RichText::new(&next.title).size(16.0).strong().color(white))
                        .truncate(),
                );
                let mut line = episode_code(&next.label);
                if let Some(name) = &next.name {
                    line = format!("{line}  ·  {name}");
                }
                ui.add(egui::Label::new(RichText::new(line).size(14.0).color(soft)).truncate());
                let when = next
                    .time
                    .as_ref()
                    .map_or_else(|| next.when.clone(), |t| format!("{} {t}", next.when));
                ui.label(
                    RichText::new(tf(format!("{when} · downloads when it airs")))
                        .size(14.0)
                        .color(soft),
                );
                ui.add_space(16.0);
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new(t("View episode"))
                                .size(15.0)
                                .strong()
                                .color(ACCENT),
                        )
                        .fill(white)
                        .stroke(Stroke::NONE)
                        .corner_radius(theme::RADIUS_MD)
                        .min_size(vec2(0.0, 48.0)),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    actions.push(Action::OpenEpisode {
                        title: next.title_id.clone(),
                        key: next.key.clone(),
                    });
                }
            } else {
                ui.label(
                    RichText::new(t("Nothing announced yet"))
                        .size(18.0)
                        .strong()
                        .color(white),
                );
                ui.label(
                    RichText::new(t("New dates appear here as networks announce them."))
                        .size(14.0)
                        .color(soft),
                );
            }
            ui.add_space(24.0);
            let shown_week = (mode != CalendarMode::Month).then(|| week_start(focus));
            picked = mini_month(ui, upcoming, today, focus, shown_week);
        });
    picked
}

/// A small month on the red card: today circled, days with episodes bold,
/// the week on show tinted. A click returns the day.
fn mini_month(
    ui: &mut Ui,
    upcoming: &[UpcomingView],
    today: i64,
    focus: i64,
    shown_week: Option<i64>,
) -> Option<i64> {
    let white = Color32::WHITE;
    let soft = Color32::from_white_alpha(150);
    let (year, month, _) = calendar::ymd(focus);
    let first = month_start(year, month, today);
    let days = i64::from(days_in_month(year, month));
    let lead = (first + 3).rem_euclid(7);
    let rows = (lead + days + 6) / 7;
    let mut picked = None;
    egui::Frame::new()
        .fill(Color32::from_white_alpha(36))
        .corner_radius(theme::RADIUS_LG)
        .inner_margin(14.0)
        .show(ui, |ui| {
            ui.label(
                RichText::new(month_name(month))
                    .size(14.0)
                    .strong()
                    .color(white),
            );
            ui.add_space(6.0);
            let width = ui.available_width();
            let cell = width / 7.0;
            #[expect(clippy::cast_precision_loss, reason = "at most 7 rows")]
            let height = (rows as f32 + 1.0) * 28.0;
            let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
            let x_of = |col: i64| {
                #[expect(clippy::cast_precision_loss, reason = "0..7")]
                let col = col as f32;
                cell.mul_add(col + 0.5, rect.left())
            };
            for (col, letter) in (0_i64..).zip(["M", "T", "W", "T", "F", "S", "S"]) {
                ui.painter().text(
                    pos2(x_of(col), rect.top() + 12.0),
                    egui::Align2::CENTER_CENTER,
                    letter,
                    FontId::proportional(11.0),
                    soft,
                );
            }
            for n in 0..days {
                let day = first + n;
                let slot = lead + n;
                #[expect(clippy::cast_precision_loss, reason = "at most 7 rows")]
                let y = ((slot / 7) as f32 + 1.0).mul_add(28.0, rect.top() + 14.0);
                let center = pos2(x_of(slot % 7), y);
                let hit = Rect::from_center_size(center, vec2(cell, 28.0));
                let response = ui
                    .interact(hit, ui.scope_id().with(("mini-day", day)), Sense::click())
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                let painter = ui.painter();
                if shown_week.is_some_and(|start| (start..start + 7).contains(&day)) {
                    painter.rect_filled(
                        hit.shrink2(vec2(0.0, 2.0)),
                        0,
                        Color32::from_white_alpha(28),
                    );
                }
                let busy = upcoming.iter().any(|e| e.day == day);
                if day == today {
                    painter.circle_filled(center, 12.0, white);
                } else if response.hovered() {
                    painter.circle_filled(center, 12.0, Color32::from_white_alpha(50));
                }
                let ink = if day == today {
                    ACCENT
                } else if busy {
                    white
                } else {
                    soft
                };
                let (_, _, date) = calendar::ymd(day);
                painter.text(
                    center,
                    egui::Align2::CENTER_CENTER,
                    date.to_string(),
                    FontId::proportional(12.5),
                    ink,
                );
                if response.clicked() {
                    picked = Some(day);
                }
            }
        });
    picked
}

/// Width of one of seven columns with 8 px between them.
fn gap_columns(width: f32) -> f32 {
    width / 7.0
}

/// Height of a week view's day heading: weekday over a big date.
const WEEK_HEAD_H: f32 = 78.0;

/// The week as one panel of seven columns, like the month: hairlines between
/// days, a big date over each, today's in a red disc with its column washed.
fn week_columns(
    ui: &mut Ui,
    width: f32,
    (today, start): (i64, i64),
    min_height: f32,
    by_day: &BTreeMap<i64, Vec<&UpcomingView>>,
    actions: &mut Vec<Action>,
) {
    let col_w = gap_columns(width);
    let card_w = col_w - 20.0;
    // Poster tiles: 2:3, a little shorter on wide columns.
    let card_h = (card_w * 1.5).min(card_w.mul_add(1.2, 40.0));
    let most = (start..start + 7)
        .map(|d| by_day.get(&d).map_or(0, Vec::len))
        .max()
        .unwrap_or(0);
    #[expect(clippy::cast_precision_loss, reason = "a few cards")]
    let height = (most as f32)
        .mul_add(card_h + 10.0, WEEK_HEAD_H + 24.0)
        .max(484.0)
        .max(min_height);
    let (frame, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let painter = ui.painter().clone();
    painter.rect_filled(frame, MONTH_RADIUS, theme::surface());
    let line = Stroke::new(1.0, theme::border());
    for (i, day) in (start..start + 7).enumerate() {
        #[expect(clippy::cast_precision_loss, reason = "0..7")]
        let left = col_w.mul_add(i as f32, frame.left());
        let column = Rect::from_min_size(pos2(left, frame.top()), vec2(col_w, height));
        let is_today = day == today;
        let past = day < today;
        if is_today {
            let corners = egui::CornerRadius {
                nw: if i == 0 { MONTH_RADIUS } else { 0 },
                sw: if i == 0 { MONTH_RADIUS } else { 0 },
                ne: if i == 6 { MONTH_RADIUS } else { 0 },
                se: if i == 6 { MONTH_RADIUS } else { 0 },
            };
            painter.rect_filled(column, corners, ACCENT.gamma_multiply(0.06));
        }
        if i > 0 {
            painter.vline(left, frame.y_range(), line);
        }
        // Weekday, then the date large; today's date in a red disc.
        let head_x = column.left() + 16.0;
        let weekday = weekday_short(day).to_uppercase();
        painter.text(
            pos2(head_x, column.top() + 16.0),
            egui::Align2::LEFT_TOP,
            weekday,
            FontId::new(11.5, theme::semibold()),
            if is_today { ACCENT } else { theme::muted() },
        );
        let (_, month, date) = calendar::ymd(day);
        let date_center = pos2(head_x + 17.0, column.top() + 50.0);
        if is_today {
            painter.circle_filled(date_center, 17.0, ACCENT);
        }
        painter.text(
            date_center,
            egui::Align2::CENTER_CENTER,
            date.to_string(),
            FontId::new(20.0, theme::bold()),
            if is_today {
                Color32::WHITE
            } else if past {
                theme::muted()
            } else {
                theme::text()
            },
        );
        if date == 1 || i == 0 {
            painter.text(
                pos2(date_center.x + 24.0, date_center.y),
                egui::Align2::LEFT_CENTER,
                &month_name(month)[..3],
                FontId::new(13.0, theme::semibold()),
                theme::muted(),
            );
        }
        let items = by_day.get(&day).map_or(&[][..], Vec::as_slice);
        let body_top = column.top() + WEEK_HEAD_H;
        if items.is_empty() {
            painter.text(
                pos2(head_x, body_top + 4.0),
                egui::Align2::LEFT_TOP,
                "—",
                FontId::proportional(14.0),
                theme::muted().gamma_multiply(0.5),
            );
        }
        #[expect(clippy::cast_precision_loss, reason = "a few cards")]
        for (n, ep) in items.iter().enumerate() {
            let card = Rect::from_min_size(
                pos2(
                    column.left() + 10.0,
                    (card_h + 10.0).mul_add(n as f32, body_top),
                ),
                vec2(card_w, card_h),
            );
            if week_card(ui, ep, card, past).clicked() {
                actions.push(open(ep));
            }
        }
    }
    painter.hline(frame.x_range(), frame.top() + WEEK_HEAD_H - 12.0, line);
    painter.rect_stroke(frame, MONTH_RADIUS, line, egui::StrokeKind::Inside);
}

fn open(ep: &UpcomingView) -> Action {
    Action::OpenEpisode {
        title: ep.title_id.clone(),
        key: ep.key.clone(),
    }
}

/// One episode in a week column: its poster filling the tile, the show and
/// episode over a shade at the bottom, news in a tag and a check once it's
/// on this computer. Days gone by draw a little dimmer.
fn week_card(ui: &Ui, ep: &UpcomingView, rect: Rect, past: bool) -> egui::Response {
    let response = ui
        .interact(
            rect,
            ui.scope_id().with(("cal-week", &ep.title_id, &ep.key)),
            Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(hover_text(ep));
    let response = crate::ui::access::button(response, &ep.title);
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let hover = ui
        .ctx()
        .animate_bool_with_time(response.id, response.hovered(), theme::HOVER_SECS);
    artwork(ui, ep, rect, WEEK_CARD_RADIUS);
    // The shade: clear at the middle, near black at the bottom, its lower
    // corners rounded with the poster's.
    let shade = Rect::from_min_max(pos2(rect.left(), rect.center().y), rect.max);
    theme::rounded_gradient(
        ui,
        shade,
        WEEK_CARD_RADIUS,
        Color32::TRANSPARENT,
        Color32::from_black_alpha(225),
    );
    if past {
        ui.painter().rect_filled(
            rect,
            WEEK_CARD_RADIUS,
            Color32::from_black_alpha(super::home::fade(90.0, 1.0 - hover)),
        );
    }
    if hover > 0.0 {
        ui.painter().rect_stroke(
            rect,
            WEEK_CARD_RADIUS,
            Stroke::new(
                1.5,
                Color32::from_white_alpha(super::home::fade(70.0, hover)),
            ),
            egui::StrokeKind::Inside,
        );
    }
    if let Some((tag, red)) = tag_for(ep) {
        if tag == READY {
            ready_mark(ui, pos2(rect.right() - 18.0, rect.top() + 18.0), true);
        } else {
            pill(ui, rect.left_top() + vec2(8.0, 8.0), tag, red);
        }
    }
    let left = rect.left() + 12.0;
    let width = rect.width() - 24.0;
    let code = episode_code(&ep.label);
    let line = ep
        .time
        .as_ref()
        .map_or_else(|| code.clone(), |time| format!("{code} · {time}"));
    let soft = Color32::from_white_alpha(190);
    if let Some(galley) = truncated(ui, &line, 12.0, soft, width) {
        ui.painter().galley(
            pos2(left, rect.bottom() - 12.0 - galley.size().y),
            galley,
            soft,
        );
    }
    if let Some(galley) = super::home::fit(
        ui,
        &ep.title,
        FontId::new(14.0, theme::bold()),
        Color32::WHITE,
        width,
    ) {
        ui.painter().galley(
            pos2(left, rect.bottom() - 32.0 - galley.size().y),
            galley,
            Color32::WHITE,
        );
    }
    response
}

/// The status of an episode on this computer: a green check, on a dark disc
/// when it sits over artwork.
fn ready_mark(ui: &Ui, center: egui::Pos2, on_art: bool) {
    let painter = ui.painter();
    if on_art {
        painter.circle_filled(center, 12.0, Color32::from_black_alpha(170));
    }
    painter.text(
        center,
        egui::Align2::CENTER_CENTER,
        super::icons::icon(super::icons::Icon::CircleCheck),
        FontId::proportional(if on_art { 15.0 } else { 17.0 }),
        theme::good(),
    );
    ui.interact(
        Rect::from_center_size(center, vec2(26.0, 26.0)),
        ui.scope_id()
            .with(("ready", center.x.to_bits(), center.y.to_bits())),
        Sense::hover(),
    )
    .on_hover_text(t("Downloaded, ready to watch"));
}

/// The show's poster, cropped to `rect`, or its colours when there is none.
fn artwork(ui: &Ui, ep: &UpcomingView, rect: Rect, radius: u8) {
    let (top, bottom) = theme::title_colors(&ep.title);
    theme::cover_or_colors(
        ui,
        ep.poster_url.as_deref(),
        rect,
        2.0 / 3.0,
        radius,
        (top, bottom),
    );
}

/// A small tag: red for news, white otherwise.
fn pill(ui: &Ui, at: egui::Pos2, text: &str, red: bool) {
    let (fill, ink) = if red {
        (ACCENT, Color32::WHITE)
    } else {
        (Color32::WHITE, theme::INK)
    };
    let galley =
        ui.painter()
            .layout_no_wrap(text.to_owned(), FontId::new(11.0, theme::semibold()), ink);
    let rect = Rect::from_min_size(at, galley.size() + vec2(14.0, 6.0));
    ui.painter().rect_filled(rect, theme::RADIUS_XS, fill);
    ui.painter().galley(rect.min + vec2(7.0, 3.0), galley, ink);
}

fn hover_text(ep: &UpcomingView) -> String {
    let mut text = format!("{} · {}", ep.title, episode_code(&ep.label));
    if let Some(name) = &ep.name {
        text = format!("{text} · {name}");
    }
    text
}

/// Rows, one per episode, the day on the left: for the Agenda view and for a
/// week too narrow for columns.
fn agenda(
    ui: &mut Ui,
    width: f32,
    today: i64,
    items: &[&UpcomingView],
    empty: &str,
    actions: &mut Vec<Action>,
) {
    if items.is_empty() {
        ui.add_space(8.0);
        ui.label(RichText::new(empty).size(14.0).color(theme::muted()));
        return;
    }
    let row_w = width.min(880.0);
    let mut last_day = None;
    for ep in items {
        let first_of_day = last_day != Some(ep.day);
        last_day = Some(ep.day);
        if first_of_day && ep.day != items[0].day {
            ui.add_space(8.0);
        }
        let (rect, _) = ui.allocate_exact_size(vec2(row_w, 96.0), Sense::hover());
        if agenda_row(ui, ep, rect, today, first_of_day).clicked() {
            actions.push(open(ep));
        }
        ui.add_space(8.0);
    }
}

fn agenda_row(
    ui: &Ui,
    ep: &UpcomingView,
    rect: Rect,
    today: i64,
    show_day: bool,
) -> egui::Response {
    let response = ui
        .interact(
            rect,
            ui.scope_id().with(("cal-row", &ep.title_id, &ep.key)),
            Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(hover_text(ep));
    let response = crate::ui::access::button(response, &ep.title);
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let hover = ui
        .ctx()
        .animate_bool_with_time(response.id, response.hovered(), theme::HOVER_SECS);
    let painter = ui.painter();
    painter.rect_filled(
        rect,
        RADIUS,
        theme::surface().lerp_to_gamma(theme::surface_hover(), hover),
    );
    let inner = rect.shrink2(vec2(18.0, 14.0));
    if show_day {
        let (_, month, date) = calendar::ymd(ep.day);
        let is_today = ep.day == today;
        painter.text(
            inner.left_top() + vec2(0.0, 8.0),
            egui::Align2::LEFT_TOP,
            if is_today {
                t("Today")
            } else if ep.day == today + 1 {
                t("Tomorrow")
            } else {
                weekday_short(ep.day)
            },
            FontId::proportional(14.0),
            if is_today { ACCENT } else { theme::text() },
        );
        painter.text(
            inner.left_top() + vec2(0.0, 27.0),
            egui::Align2::LEFT_TOP,
            format!("{} {date}", &month_name(month)[..3]),
            FontId::proportional(14.0),
            theme::muted(),
        );
    }
    let poster = Rect::from_min_size(pos2(inner.left() + 84.0, inner.top()), vec2(48.0, 68.0));
    artwork(ui, ep, poster, RADIUS);
    let right = inner.right();
    let tag = tag_for(ep);
    let tag_w = if tag.is_some() { 96.0 } else { 0.0 };
    let time_w = 84.0;
    let left = poster.right() + 18.0;
    let text_w = (right - tag_w - time_w - left).max(60.0);
    if let Some(name) = truncated(ui, &ep.title, 16.0, theme::text(), text_w) {
        ui.painter()
            .galley(pos2(left, inner.top() + 12.0), name, theme::text());
    }
    let mut line = episode_code(&ep.label);
    if let Some(name) = &ep.name {
        line = format!("{line}  ·  {name}");
    }
    if let Some(galley) = truncated(ui, &line, 14.0, theme::muted(), text_w) {
        ui.painter()
            .galley(pos2(left, inner.top() + 36.0), galley, theme::muted());
    }
    if let Some(time) = &ep.time {
        ui.painter().text(
            pos2(right - tag_w, inner.center().y),
            egui::Align2::RIGHT_CENTER,
            time,
            FontId::proportional(14.0),
            theme::text_soft(),
        );
    }
    if let Some((text, red)) = tag {
        if text == READY {
            ready_mark(ui, pos2(right - tag_w + 24.0, inner.center().y), false);
        } else {
            let at = pos2(right - tag_w + 12.0, inner.center().y - 11.0);
            pill(ui, at, text, red);
        }
    }
    response
}

/// The month as a grid that always fits `width`: every cell is placed at an
/// exact position, so nothing runs past the page on any window size.
fn month_grid(
    ui: &mut Ui,
    width: f32,
    today: i64,
    offset: i64,
    by_day: &BTreeMap<i64, Vec<&UpcomingView>>,
    actions: &mut Vec<Action>,
) {
    let (year, month) = shifted_month(today, offset);
    let first_day = month_start(year, month, today);
    let days_in_m = i64::from(days_in_month(year, month));
    // Monday = 0 .. Sunday = 6 (1970-01-01 was Thursday = 3).
    let lead = (first_day + 3).rem_euclid(7);
    let rows = (lead + days_in_m + 6) / 7;
    let col_w = width / 7.0;
    let cell_h = (col_w * 0.74).clamp(92.0, 136.0);
    let head_h = 40.0;
    #[expect(clippy::cast_precision_loss, reason = "at most 6 rows")]
    let rows_f = rows as f32;
    let (frame, _) =
        ui.allocate_exact_size(vec2(width, rows_f.mul_add(cell_h, head_h)), Sense::hover());
    let painter = ui.painter().clone();
    painter.rect_filled(frame, MONTH_RADIUS, theme::surface());
    let column_x = |col: i64| {
        #[expect(clippy::cast_precision_loss, reason = "a column index under 7")]
        let col = col as f32;
        col.mul_add(col_w, frame.left())
    };
    let short = col_w < 70.0;
    for (col, name) in (0_i64..).zip([
        t("Mon"),
        t("Tue"),
        t("Wed"),
        t("Thu"),
        t("Fri"),
        t("Sat"),
        t("Sun"),
    ]) {
        painter.text(
            pos2(column_x(col) + 12.0, frame.top() + head_h / 2.0),
            egui::Align2::LEFT_CENTER,
            if short { &name[..1] } else { name },
            FontId::new(12.0, theme::semibold()),
            theme::muted(),
        );
    }
    let grid_top = frame.top() + head_h;
    let line = Stroke::new(1.0, theme::border());
    painter.hline(frame.x_range(), grid_top, line);
    for row in 1..rows {
        #[expect(clippy::cast_precision_loss, reason = "at most 6 rows")]
        let y = (row as f32).mul_add(cell_h, grid_top);
        painter.hline(frame.x_range(), y, line);
    }
    for col in 1..7 {
        painter.vline(column_x(col), grid_top..=frame.bottom(), line);
    }
    for row in 0..rows {
        for col in 0..7_i64 {
            let day = first_day + row * 7 + col - lead;
            #[expect(clippy::cast_precision_loss, reason = "at most 6 rows")]
            let top = (row as f32).mul_add(cell_h, grid_top);
            let cell = Rect::from_min_size(pos2(column_x(col), top), vec2(col_w, cell_h));
            let in_month = (first_day..first_day + days_in_m).contains(&day);
            let items = if in_month {
                by_day.get(&day).map_or(&[][..], Vec::as_slice)
            } else {
                &[][..]
            };
            day_cell(ui, cell, (day, today), in_month, items, actions);
        }
    }
    painter.rect_stroke(frame, MONTH_RADIUS, line, egui::StrokeKind::Inside);
}

const MONTH_RADIUS: u8 = theme::RADIUS_LG;

/// One day of the month in `rect`: its number (today in an accent disc),
/// then its episodes as small poster rows, with "+N more" when they don't
/// all fit. Days of the months either side show faintly, without episodes.
fn day_cell(
    ui: &Ui,
    rect: Rect,
    (day, today): (i64, i64),
    in_month: bool,
    items: &[&UpcomingView],
    actions: &mut Vec<Action>,
) {
    let painter = ui.painter();
    if day < today && in_month {
        // Gone by: a touch darker, so the weeks ahead read first.
        painter.rect_filled(rect.shrink(0.5), 0, theme::bg().gamma_multiply(0.35));
    }
    let (_, _, date) = calendar::ymd(day);
    let number_at = pos2(rect.left() + 22.0, rect.top() + 20.0);
    let ink = if day == today {
        painter.circle_filled(number_at, 13.0, ACCENT);
        Color32::WHITE
    } else if !in_month {
        theme::muted().gamma_multiply(0.45)
    } else if day < today {
        theme::muted()
    } else {
        theme::text()
    };
    painter.text(
        number_at,
        egui::Align2::CENTER_CENTER,
        date.to_string(),
        FontId::new(13.0, theme::semibold()),
        ink,
    );
    if items.is_empty() {
        return;
    }
    let pad = if rect.width() < 110.0 { 5.0 } else { 8.0 };
    let inner = Rect::from_min_max(
        pos2(rect.left() + pad, rect.top() + 40.0),
        rect.max - vec2(pad, pad),
    );
    let row_h = 24.0;
    let gap = 4.0;
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a small count of rows that fit"
    )]
    let fits = ((inner.height() + gap) / (row_h + gap)).floor().max(0.0) as usize;
    let shown = if items.len() > fits {
        fits.saturating_sub(1)
    } else {
        items.len()
    };
    let mut y = inner.top();
    for ep in &items[..shown] {
        let row = Rect::from_min_size(pos2(inner.left(), y), vec2(inner.width(), row_h));
        y += row_h + gap;
        let response = ui
            .interact(
                row,
                ui.scope_id()
                    .with(("month-ep", day, &ep.title_id, &ep.label)),
                Sense::click(),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(hover_text(ep));
        let response = crate::ui::access::button(response, &ep.title);
        let painter = ui.painter();
        let news = matches!(tag_for(ep), Some((_, true)));
        let fill = if response.hovered() {
            theme::wash(22)
        } else {
            theme::wash(10)
        };
        painter.rect_filled(row, theme::RADIUS_XS, fill);
        if news {
            painter.rect_filled(
                Rect::from_min_size(row.min + vec2(0.0, 5.0), vec2(2.5, row_h - 10.0)),
                1,
                ACCENT,
            );
        }
        let thumb = Rect::from_min_size(row.min + vec2(4.0, 3.0), vec2(12.0, 18.0));
        artwork(ui, ep, thumb, 3);
        let text_left = thumb.right() + 6.0;
        let room = row.right() - text_left - 6.0;
        let code = episode_code(&ep.label);
        let code_galley =
            ui.painter()
                .layout_no_wrap(code, FontId::proportional(11.0), theme::muted());
        let show_code = room - code_galley.size().x > 56.0;
        let name_room = if show_code {
            room - code_galley.size().x - 6.0
        } else {
            room
        };
        if let Some(name) = super::home::fit(
            ui,
            &ep.title,
            FontId::new(12.0, theme::semibold()),
            theme::text(),
            name_room,
        ) {
            ui.painter().galley(
                pos2(text_left, row.center().y - name.size().y / 2.0),
                name,
                theme::text(),
            );
        }
        if show_code {
            ui.painter().galley(
                pos2(
                    row.right() - 6.0 - code_galley.size().x,
                    row.center().y - code_galley.size().y / 2.0,
                ),
                code_galley,
                theme::muted(),
            );
        }
        if response.clicked() {
            actions.push(open(ep));
        }
    }
    let hidden = &items[shown..];
    if !hidden.is_empty() {
        let names: Vec<String> = hidden.iter().map(|ep| hover_text(ep)).collect();
        let at = Rect::from_min_size(pos2(inner.left() + 4.0, y), vec2(inner.width(), 16.0));
        let more = ui.painter().text(
            at.left_center(),
            egui::Align2::LEFT_CENTER,
            tf(format!("+{} more", hidden.len())),
            FontId::proportional(11.5),
            theme::muted(),
        );
        let _ = ui
            .interact(
                more,
                ui.scope_id().with(("month-more", day)),
                Sense::hover(),
            )
            .on_hover_text(names.join("\n"));
    }
}

/// The tag on an episode: out and not here yet, a new season, or nothing.
/// The tag for an episode on this computer, drawn as a check mark.
const READY: &str = "Ready";

fn tag_for(ep: &UpcomingView) -> Option<(&'static str, bool)> {
    if ep.aired && !ep.have && !ep.watched {
        Some((t("Out now"), true))
    } else if ep.have && !ep.watched {
        Some((READY, false))
    } else if is_premiere(&ep.label) {
        Some((t("Premiere"), true))
    } else {
        None
    }
}

/// A season's first episode, past the first season.
fn is_premiere(label: &str) -> bool {
    label.ends_with("E01") && !label.starts_with("S01")
}

/// A day inside what's on show: the week, the agenda's first week, or the month.
fn focus_day(mode: CalendarMode, today: i64, offset: i64) -> i64 {
    match mode {
        CalendarMode::Month => {
            let (y, m) = shifted_month(today, offset);
            month_start(y, m, today)
        }
        CalendarMode::Week => week_start(today) + offset * 7,
        CalendarMode::Agenda => agenda_start(today, offset),
    }
}

/// The agenda starts today, or on the Monday of a later or earlier week.
const fn agenda_start(today: i64, offset: i64) -> i64 {
    if offset == 0 {
        today
    } else {
        week_start(today) + offset * 7
    }
}

/// Episodes from `from` on, in air order.
fn agenda_items(upcoming: &[UpcomingView], from: i64) -> Vec<&UpcomingView> {
    let mut items: Vec<&UpcomingView> = upcoming.iter().filter(|e| e.day >= from).collect();
    items.sort_by_key(|e| (e.day, e.airstamp.unwrap_or(i64::MAX)));
    items.truncate(80);
    items
}

fn weekday_short(day: i64) -> &'static str {
    [
        t("Mon"),
        t("Tue"),
        t("Wed"),
        t("Thu"),
        t("Fri"),
        t("Sat"),
        t("Sun"),
    ][usize::try_from((day + 3).rem_euclid(7)).unwrap_or(0)]
}

fn month_start(year: i64, month: u32, fallback: i64) -> i64 {
    calendar::day_of(&format!("{year:04}-{month:02}-01")).unwrap_or(fallback)
}

const fn week_start(day: i64) -> i64 {
    // 1970-01-01 was Thursday (offset 3 from Monday).
    day - (day + 3).rem_euclid(7)
}

fn shifted_month(today: i64, offset: i64) -> (i64, u32) {
    let (y, m, _) = calendar::ymd(today);
    let total = y * 12 + i64::from(m - 1) + offset;
    let new_y = total.div_euclid(12);
    let new_m = u32::try_from(total.rem_euclid(12) + 1).unwrap_or(1);
    (new_y, new_m)
}

const fn days_in_month(year: i64, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        2 => {
            let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
            if leap { 29 } else { 28 }
        }
        _ => 30,
    }
}

const fn month_name(month: u32) -> &'static str {
    match month {
        1 => "January",
        2 => "February",
        3 => "March",
        4 => "April",
        5 => "May",
        6 => "June",
        7 => "July",
        8 => "August",
        9 => "September",
        10 => "October",
        11 => "November",
        12 => "December",
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ep(day: i64, label: &str) -> UpcomingView {
        UpcomingView {
            title_id: "t".to_owned(),
            day,
            label: label.to_owned(),
            ..UpcomingView::default()
        }
    }

    #[test]
    fn weeks_start_on_monday() {
        // 1970-01-01 was a Thursday; the Monday before is day -3.
        assert_eq!(week_start(0), -3);
        assert_eq!(week_start(4), 4);
        assert_eq!(week_start(10), 4);
        assert_eq!(weekday_short(4), "Mon");
        assert_eq!(weekday_short(0), "Thu");
    }

    #[test]
    fn months_shift_across_years() {
        let dec_2026 = calendar::day_of("2026-12-13").unwrap_or_default();
        assert_eq!(shifted_month(dec_2026, 1), (2027, 1));
        assert_eq!(shifted_month(dec_2026, -12), (2025, 12));
        assert_eq!(days_in_month(2028, 2), 29);
        assert_eq!(days_in_month(2100, 2), 28);
    }

    #[test]
    fn agenda_starts_today_then_on_mondays() {
        assert_eq!(agenda_start(10, 0), 10);
        assert_eq!(agenda_start(10, 1), 11);
        let list = vec![ep(12, "S01E02"), ep(9, "S01E01"), ep(10, "S02E01")];
        let items = agenda_items(&list, 10);
        assert_eq!(
            items.iter().map(|e| e.day).collect::<Vec<_>>(),
            vec![10, 12]
        );
    }

    #[test]
    fn premieres_and_tags() {
        assert!(is_premiere("S02E01"));
        assert!(!is_premiere("S01E01"));
        assert!(!is_premiere("S02E10"));
        let mut out = ep(0, "S01E03");
        out.aired = true;
        assert_eq!(tag_for(&out), Some(("Out now", true)));
        out.have = true;
        assert_eq!(tag_for(&out), Some((READY, false)));
        out.watched = true;
        assert_eq!(tag_for(&out), None);
        assert_eq!(tag_for(&ep(0, "S03E01")), Some(("Premiere", true)));
    }
}
