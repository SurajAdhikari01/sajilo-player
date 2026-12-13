//! Calendar page (`B5`): Week and Month views of followed series air dates.

use std::collections::BTreeMap;

use eframe::egui::{self, Color32, RichText, Sense, Ui, vec2};
use torrent::calendar;
use torrent::controller::{Snapshot, UpcomingView};

use super::Action;
use super::icons::{self, Icon};
use super::theme::{self, ACCENT, MARGIN};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum CalendarMode {
    #[default]
    Week,
    Month,
}

pub fn show(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    let today = calendar::today();
    let mode_id = ui.make_persistent_id("calendar_mode");
    let offset_id = ui.make_persistent_id("calendar_offset");
    let mut mode = ui.data_mut(|d| d.get_temp::<CalendarMode>(mode_id).unwrap_or_default());
    let mut offset = ui.data_mut(|d| d.get_temp::<i64>(offset_id).unwrap_or(0));

    let width = 2.0f32.mul_add(-MARGIN, ui.available_width()).max(320.0);
    ui.add_space(20.0);
    ui.horizontal(|ui| {
        ui.add_space(MARGIN);
        ui.vertical(|ui| {
            ui.set_width(width);
            header_bar(ui, today, &mut mode, &mut offset);
            ui.add_space(16.0);
            if snap.upcoming.is_empty() {
                empty_state(ui);
            } else {
                let by_day = group_by_day(&snap.upcoming);
                match mode {
                    CalendarMode::Week => week_grid(ui, width, today, offset, &by_day, actions),
                    CalendarMode::Month => {
                        month_grid(ui, width, today, offset, &by_day, actions);
                    }
                }
            }
        });
    });

    ui.data_mut(|d| {
        d.insert_temp(mode_id, mode);
        d.insert_temp(offset_id, offset);
    });
    ui.add_space(32.0);
}

fn header_bar(ui: &mut Ui, today: i64, mode: &mut CalendarMode, offset: &mut i64) {
    ui.horizontal_wrapped(|ui| {
        let selected = usize::from(*mode == CalendarMode::Month);
        if let Some(idx) = theme::segmented_tabs(
            ui,
            ui.make_persistent_id("calendar_mode_tabs"),
            &["Week".to_owned(), "Month".to_owned()],
            selected,
            false,
            true,
            0.0,
            28.0,
        ) {
            *mode = if idx == 0 {
                CalendarMode::Week
            } else {
                CalendarMode::Month
            };
            *offset = 0;
        }
        ui.add_space(16.0);
        if theme::Btn::new(&icons::icon(Icon::ChevronLeft), theme::Kind::Secondary)
            .size(theme::Size::Small)
            .show(ui)
            .clicked()
        {
            *offset -= 1;
        }
        if theme::Btn::new("Today", theme::Kind::Secondary)
            .size(theme::Size::Small)
            .show(ui)
            .clicked()
        {
            *offset = 0;
        }
        if theme::Btn::new(&icons::icon(Icon::ChevronRight), theme::Kind::Secondary)
            .size(theme::Size::Small)
            .show(ui)
            .clicked()
        {
            *offset += 1;
        }
        ui.add_space(12.0);
        let title = match *mode {
            CalendarMode::Week => {
                let start = week_start(today) + *offset * 7;
                format!(
                    "{} – {}",
                    calendar::label(start, today),
                    calendar::label(start + 6, today)
                )
            }
            CalendarMode::Month => {
                let (y, m) = shifted_month(today, *offset);
                format!("{} {y}", month_name(m))
            }
        };
        ui.label(
            RichText::new(title)
                .size(15.0)
                .strong()
                .color(theme::text()),
        );
    });
}

fn empty_state(ui: &mut Ui) {
    egui::Frame::new()
        .fill(theme::surface())
        .corner_radius(12.0)
        .inner_margin(24.0)
        .show(ui, |ui| {
            ui.label(
                RichText::new("No upcoming episodes yet")
                    .size(16.0)
                    .strong()
                    .color(theme::text()),
            );
            ui.add_space(6.0);
            ui.label(
                RichText::new("Follow a series to see its airing schedule here.")
                    .size(13.5)
                    .color(theme::muted()),
            );
        });
}

fn group_by_day(upcoming: &[UpcomingView]) -> BTreeMap<i64, Vec<&UpcomingView>> {
    let mut map: BTreeMap<i64, Vec<&UpcomingView>> = BTreeMap::new();
    for item in upcoming {
        map.entry(item.day).or_default().push(item);
    }
    map
}

/// The week as an agenda: a row per day, the date on the left and that day's
/// episodes as cards beside it; days with nothing airing stay slim.
fn week_grid(
    ui: &mut Ui,
    width: f32,
    today: i64,
    offset: i64,
    by_day: &BTreeMap<i64, Vec<&UpcomingView>>,
    actions: &mut Vec<Action>,
) {
    let start = week_start(today) + offset * 7;
    for d in 0..7_i64 {
        let day = start + d;
        let items = by_day.get(&day).map_or(&[][..], Vec::as_slice);
        ui.horizontal_top(|ui| {
            date_badge(ui, day, today);
            ui.add_space(18.0);
            ui.vertical(|ui| {
                ui.set_width(width - DATE_WIDTH - 18.0);
                if items.is_empty() {
                    ui.add_space(14.0);
                    ui.label(
                        RichText::new("Nothing airs")
                            .size(12.5)
                            .color(theme::muted()),
                    );
                } else {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(12.0, 12.0);
                        for ep in items {
                            if episode_card(ui, ep).clicked() {
                                actions.push(Action::OpenEpisode {
                                    title: ep.title_id.clone(),
                                    key: ep.key.clone(),
                                });
                            }
                        }
                    });
                }
            });
        });
        ui.add_space(10.0);
        let (line, _) = ui.allocate_exact_size(vec2(width, 1.0), Sense::hover());
        ui.painter()
            .rect_filled(line, 0.0, Color32::from_white_alpha(10));
        ui.add_space(10.0);
    }
}

const DATE_WIDTH: f32 = 64.0;
const CARD: egui::Vec2 = egui::vec2(280.0, 78.0);

/// Weekday over a large day number; today in the accent colour.
fn date_badge(ui: &mut Ui, day: i64, today: i64) {
    let (rect, _) = ui.allocate_exact_size(vec2(DATE_WIDTH, 52.0), Sense::hover());
    let is_today = day == today;
    let (_, _, date) = calendar::ymd(day);
    let weekday = ["MON", "TUE", "WED", "THU", "FRI", "SAT", "SUN"]
        [usize::try_from((day + 3).rem_euclid(7)).unwrap_or(0)];
    let painter = ui.painter();
    painter.text(
        rect.left_top(),
        egui::Align2::LEFT_TOP,
        if is_today { "TODAY" } else { weekday },
        egui::FontId::proportional(11.5),
        if is_today { ACCENT } else { theme::muted() },
    );
    let color = if is_today {
        ACCENT
    } else if day < today {
        theme::text_soft()
    } else {
        theme::text()
    };
    painter.text(
        egui::pos2(rect.left(), rect.top() + 16.0),
        egui::Align2::LEFT_TOP,
        date.to_string(),
        egui::FontId::proportional(26.0),
        color,
    );
}

/// The colour and words for where an episode stands: here, out, or when it
/// airs.
fn status_of(ep: &UpcomingView) -> (Color32, String) {
    let at = |word: &str| {
        ep.time
            .as_ref()
            .map_or_else(|| word.to_owned(), |t| format!("{word} · {t}"))
    };
    if ep.have {
        (theme::good(), "In your library".to_owned())
    } else if ep.aired {
        (ACCENT, at("Out now"))
    } else {
        (
            theme::muted(),
            ep.time
                .as_ref()
                .map_or_else(|| "Airs this day".to_owned(), |t| format!("Airs at {t}")),
        )
    }
}

/// One episode: poster, series, episode and its status.
fn episode_card(ui: &mut Ui, ep: &UpcomingView) -> egui::Response {
    let size = vec2(CARD.x.min(ui.available_width()), CARD.y);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let response = response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(ep.name.as_deref().unwrap_or(&ep.label));
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let hover = ui.ctx().animate_bool_with_time(
        ui.scope_id().with(("calendar-ep", &ep.title_id, &ep.key)),
        response.hovered(),
        theme::HOVER_SECS,
    );
    ui.painter().rect_filled(
        rect,
        10.0,
        theme::surface().lerp_to_gamma(theme::surface_highest(), hover),
    );
    let poster = egui::Rect::from_min_size(rect.min, vec2(CARD.y * 2.0 / 3.0, CARD.y));
    if let Some(url) = &ep.poster_url {
        theme::paint_cover(ui, url, poster, 2.0 / 3.0, 10);
    } else {
        let (top, bottom) = theme::title_colors(&ep.title);
        theme::vertical_gradient(ui, poster.shrink(4.0), top, bottom);
    }
    let left = poster.right() + 12.0;
    let text_width = rect.right() - 12.0 - left;
    let line = ep.name.as_ref().map_or_else(
        || ep.label.clone(),
        |name| format!("{}  ·  {name}", ep.label),
    );
    let mut y = rect.top() + 10.0;
    for (text, size, tint) in [
        (ep.title.clone(), 14.0, theme::text()),
        (line, 12.0, theme::muted()),
    ] {
        let galley = ui.fonts_mut(|f| {
            let mut job = egui::text::LayoutJob::single_section(
                text,
                egui::TextFormat::simple(egui::FontId::proportional(size), tint),
            );
            job.wrap = egui::text::TextWrapping::truncate_at_width(text_width);
            f.layout_job(job)
        });
        let height = galley.size().y;
        ui.painter().galley(egui::pos2(left, y), galley, tint);
        y += height + 3.0;
    }
    let (color, word) = status_of(ep);
    let dot = egui::pos2(left + 4.0, rect.bottom() - 15.0);
    ui.painter().circle_filled(dot, 3.5, color);
    ui.painter().text(
        egui::pos2(left + 13.0, dot.y),
        egui::Align2::LEFT_CENTER,
        word,
        egui::FontId::proportional(11.5),
        color,
    );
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
    let first_day = calendar::day_of(&format!("{year:04}-{month:02}-01")).unwrap_or(today);
    let days_in_m = i64::from(days_in_month(year, month));
    // Monday = 0 .. Sunday = 6 (1970-01-01 was Thursday = 3).
    let lead = (first_day + 3).rem_euclid(7);
    let rows = (lead + days_in_m + 6) / 7;
    let gap: f32 = if width < 700.0 { 4.0 } else { 8.0 };
    let col_w = gap.mul_add(-6.0, width) / 7.0;
    let cell_h = (col_w * 0.7).clamp(72.0, 124.0);
    let column_x = |left: f32, col: i64| {
        #[expect(clippy::cast_precision_loss, reason = "a column index under 7")]
        let col = col as f32;
        col.mul_add(col_w + gap, left)
    };

    let (names, _) = ui.allocate_exact_size(vec2(width, 22.0), Sense::hover());
    let short = col_w < 60.0;
    for (col, name) in (0_i64..).zip(["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]) {
        ui.painter().text(
            egui::pos2(column_x(names.left(), col) + 4.0, names.center().y),
            egui::Align2::LEFT_CENTER,
            if short { &name[..1] } else { name },
            egui::FontId::proportional(12.0),
            theme::muted(),
        );
    }
    ui.add_space(6.0);

    #[expect(clippy::cast_precision_loss, reason = "at most 6 rows")]
    let rows_f = rows as f32;
    let (grid, _) = ui.allocate_exact_size(
        vec2(width, rows_f.mul_add(cell_h + gap, -gap)),
        Sense::hover(),
    );
    for row in 0..rows {
        for col in 0..7_i64 {
            let day_num = row * 7 + col - lead + 1;
            if day_num < 1 || day_num > days_in_m {
                continue;
            }
            #[expect(clippy::cast_precision_loss, reason = "at most 6 rows")]
            let top = (row as f32).mul_add(cell_h + gap, grid.top());
            let cell = egui::Rect::from_min_size(
                egui::pos2(column_x(grid.left(), col), top),
                vec2(col_w, cell_h),
            );
            let day = first_day + day_num - 1;
            let items = by_day.get(&day).map_or(&[][..], Vec::as_slice);
            day_cell(ui, cell, day, today, items, actions);
        }
    }
}

/// One day of the month in `rect`: its number, then its episodes as chips,
/// with "+N more" when they don't all fit.
fn day_cell(
    ui: &mut Ui,
    rect: egui::Rect,
    day: i64,
    today: i64,
    items: &[&UpcomingView],
    actions: &mut Vec<Action>,
) {
    let is_today = day == today;
    let stroke = if is_today {
        egui::Stroke::new(1.5, ACCENT)
    } else {
        egui::Stroke::new(1.0, Color32::from_white_alpha(12))
    };
    ui.painter().rect_filled(rect, 10.0, theme::surface());
    ui.painter()
        .rect_stroke(rect, 10.0, stroke, egui::StrokeKind::Inside);
    let pad = if rect.width() < 80.0 { 5.0 } else { 8.0 };
    let inner = rect.shrink(pad);
    let mut cell = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    cell.set_clip_rect(inner.intersect(ui.clip_rect()));
    cell.spacing_mut().item_spacing.y = 4.0;
    let (_, _, date) = calendar::ymd(day);
    let color = if is_today {
        ACCENT
    } else if day < today {
        theme::muted()
    } else {
        theme::text_soft()
    };
    cell.label(
        RichText::new(date.to_string())
            .size(13.0)
            .strong()
            .color(color),
    );
    let chip_h = 20.0;
    let room = cell.available_height();
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a small count of chips that fit"
    )]
    let fits = ((room + 4.0) / (chip_h + 4.0)).floor().max(0.0) as usize;
    let shown = if items.len() > fits {
        fits.saturating_sub(1)
    } else {
        items.len()
    };
    for ep in &items[..shown] {
        let (chip_color, _) = status_of(ep);
        let resp = cell
            .add_sized(
                vec2(inner.width(), chip_h),
                egui::Button::new(
                    RichText::new(
                        ep.time
                            .as_ref()
                            .map_or_else(|| ep.title.clone(), |t| format!("{t}  {}", ep.title)),
                    )
                    .size(11.5)
                    .color(theme::text()),
                )
                .truncate()
                .fill(chip_color.gamma_multiply(0.18))
                .corner_radius(6.0),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(format!(
                "{} · {}{}",
                ep.title,
                ep.label,
                ep.name
                    .as_ref()
                    .map_or_else(String::new, |n| format!(" · {n}"))
            ));
        if resp.clicked() {
            actions.push(Action::OpenEpisode {
                title: ep.title_id.clone(),
                key: ep.key.clone(),
            });
        }
    }
    let hidden = &items[shown..];
    if !hidden.is_empty() {
        let names: Vec<String> = hidden
            .iter()
            .map(|ep| format!("{} · {}", ep.title, ep.label))
            .collect();
        cell.label(
            RichText::new(format!("+{} more", hidden.len()))
                .size(11.5)
                .color(theme::muted()),
        )
        .on_hover_text(names.join("\n"));
    }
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
