//! Calendar page (`B5`): Week and Month views of followed series air dates.

use std::collections::BTreeMap;

use eframe::egui::{self, Color32, RichText, Sense, Ui, vec2};
use torrent::calendar;
use torrent::controller::{Snapshot, UpcomingView};

use super::Action;
use super::icons::{self, Icon};
use super::theme::{self, ACCENT, GOOD, MARGIN, MUTED, SURFACE, TEXT, TEXT_SOFT};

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
        ui.label(RichText::new(title).size(15.0).strong().color(TEXT));
    });
}

fn empty_state(ui: &mut Ui) {
    egui::Frame::new()
        .fill(SURFACE)
        .corner_radius(12.0)
        .inner_margin(24.0)
        .show(ui, |ui| {
            ui.label(
                RichText::new("No upcoming episodes yet")
                    .size(16.0)
                    .strong()
                    .color(TEXT),
            );
            ui.add_space(6.0);
            ui.label(
                RichText::new("Follow a series to see its airing schedule here.")
                    .size(13.5)
                    .color(MUTED),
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

fn week_grid(
    ui: &mut Ui,
    width: f32,
    today: i64,
    offset: i64,
    by_day: &BTreeMap<i64, Vec<&UpcomingView>>,
    actions: &mut Vec<Action>,
) {
    let start = week_start(today) + offset * 7;
    let gap = 10.0_f32;
    let cols = if width >= 980.0 { 7 } else { 2 };
    #[expect(clippy::cast_precision_loss, reason = "column count is 2 or 7")]
    let col_w = (gap.mul_add(-((cols - 1) as f32), width) / cols as f32).max(120.0);

    for chunk in (0..7_i64).collect::<Vec<_>>().chunks(cols) {
        ui.horizontal_top(|ui| {
            for (idx, &d) in chunk.iter().enumerate() {
                if idx > 0 {
                    ui.add_space(gap);
                }
                let day = start + d;
                let items = by_day.get(&day).map_or(&[][..], Vec::as_slice);
                day_cell(ui, col_w, 160.0, day, today, items, actions);
            }
        });
        ui.add_space(gap);
    }
}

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
    let days_in_m = days_in_month(year, month);
    // Monday = 0 .. Sunday = 6 (1970-01-01 was Thursday = 3).
    let lead = (first_day + 3).rem_euclid(7);
    let total_cells = lead + i64::from(days_in_m);
    let rows = (total_cells + 6) / 7;
    let gap = 8.0_f32;
    let col_w = (gap.mul_add(-6.0, width) / 7.0).max(95.0);

    ui.horizontal(|ui| {
        for (idx, name) in ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]
            .iter()
            .enumerate()
        {
            if idx > 0 {
                ui.add_space(gap);
            }
            ui.allocate_ui(vec2(col_w, 22.0), |ui| {
                ui.label(RichText::new(*name).size(12.0).strong().color(MUTED));
            });
        }
    });
    ui.add_space(6.0);

    for row in 0..rows {
        ui.horizontal_top(|ui| {
            for col in 0..7_i64 {
                if col > 0 {
                    ui.add_space(gap);
                }
                let cell_idx = row * 7 + col;
                let day_num = cell_idx - lead + 1;
                if day_num >= 1 && day_num <= i64::from(days_in_m) {
                    let day = first_day + (day_num - 1);
                    let items = by_day.get(&day).map_or(&[][..], Vec::as_slice);
                    day_cell(ui, col_w, 108.0, day, today, items, actions);
                } else {
                    ui.allocate_exact_size(vec2(col_w, 108.0), Sense::hover());
                }
            }
        });
        ui.add_space(gap);
    }
}

fn day_cell(
    ui: &mut Ui,
    width: f32,
    min_h: f32,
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
    egui::Frame::new()
        .fill(SURFACE)
        .stroke(stroke)
        .corner_radius(10.0)
        .inner_margin(10.0)
        .show(ui, |ui| {
            ui.set_min_size(vec2(width - 20.0, min_h - 20.0));
            ui.set_max_width(width - 20.0);
            let (_, _, date) = calendar::ymd(day);
            let header = if is_today {
                format!("Today · {date}")
            } else {
                calendar::label(day, today)
            };
            ui.label(
                RichText::new(header)
                    .size(12.5)
                    .strong()
                    .color(if is_today { ACCENT } else { TEXT_SOFT }),
            );
            ui.add_space(6.0);
            for ep in items {
                let chip_color = if ep.have {
                    GOOD
                } else if ep.aired {
                    ACCENT
                } else {
                    MUTED
                };
                let label = format!("{} · {}", ep.title, ep.label);
                let resp = ui
                    .add(
                        egui::Button::new(RichText::new(label).size(11.5).color(TEXT))
                            .fill(chip_color.gamma_multiply(0.18))
                            .corner_radius(6.0),
                    )
                    .on_hover_text(ep.name.as_deref().unwrap_or(&ep.label));
                if resp.clicked() {
                    actions.push(Action::OpenLibraryTitle(ep.title_id.clone()));
                }
            }
        });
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
