//! Stats: what the active profile watched in the last days, in a year or in
//! all, the main part of which can be saved as a picture.

use crate::ui::i18n::{t, tf};
use eframe::egui::{self, Align2, FontId, Rect, RichText, Sense, Ui, pos2, vec2};
use torrent::controller::{Command, Snapshot};
use torrent::review::{Period, Review, Step, TopTitle};

use super::Action;
use super::icons::{self, Icon};
use super::theme::{self, ACCENT, MARGIN};

const GAP: f32 = 16.0;
const PAD: f32 = 20.0;
const RADIUS: u8 = theme::RADIUS_LG;
const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

const WEEKDAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

pub fn show(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    let review = &*snap.review;
    let width = 2.0f32.mul_add(-MARGIN, ui.available_width()).max(320.0);
    ui.add_space(28.0);
    ui.horizontal(|ui| {
        ui.add_space(MARGIN);
        ui.vertical(|ui| {
            ui.set_width(width);
            if review.years.is_empty() {
                nothing(ui, actions);
                return;
            }
            let save = header(ui, review, actions);
            ui.add_space(20.0);
            if review.secs == 0 {
                ui.label(
                    RichText::new(t("Nothing watched in this time."))
                        .size(15.0)
                        .color(theme::muted()),
                );
                return;
            }
            let card = card(ui, review, &snap.active_profile.name, width);
            picture(ui, card, review.period, save);
            ui.add_space(30.0);
            rest(ui, review, width);
        });
    });
    ui.add_space(48.0);
}

fn nothing(ui: &mut Ui, actions: &mut Vec<Action>) {
    theme::two_tone(
        ui,
        t("Your stats"),
        "will show here once you watch something",
        30.0,
    );
    ui.add_space(18.0);
    if theme::primary_button(ui, t("Find something to watch")).clicked() {
        actions.push(Action::Home);
    }
}

/// The times to choose from, and Save as picture. True when that is pressed.
fn header(ui: &mut Ui, review: &Review, actions: &mut Vec<Action>) -> bool {
    let choices = [Period::Days(7), Period::Days(30)]
        .into_iter()
        .chain(review.years.iter().map(|year| Period::Year(*year)))
        .chain([Period::All]);
    let mut pills = |ui: &mut Ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        for period in choices.clone() {
            if theme::control_pill(ui, &period_name(period), period == review.period).clicked() {
                actions.push(Action::Send(Command::Review(Some(period))));
            }
        }
    };
    let save = |ui: &mut Ui| {
        review.secs > 0
            && theme::control_pill(
                ui,
                &icons::with_label(Icon::Download, t("Save as picture")),
                false,
            )
            .clicked()
    };
    if ui.available_width() < 700.0 {
        ui.horizontal_wrapped(&mut pills);
        ui.add_space(12.0);
        return save(ui);
    }
    ui.allocate_ui_with_layout(
        vec2(ui.available_width(), theme::CONTROL_H),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            pills(ui);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), save)
                .inner
        },
    )
    .inner
}

fn period_name(period: Period) -> String {
    match period {
        Period::Days(n) => tf(format!("Last {n} days")),
        Period::Year(year) => year.to_string(),
        Period::All => t("All time").to_owned(),
    }
}

/// `3 h`, or minutes under an hour.
fn hours(secs: u64) -> String {
    if secs < 3600 {
        tf(format!("{} min", secs / 60))
    } else {
        tf(format!("{} h", (secs + 1800) / 3600))
    }
}

/// The part that is saved as a picture: the headline over the art of the title
/// watched most, and the numbers.
fn card(ui: &mut Ui, review: &Review, name: &str, width: f32) -> Rect {
    let top = hero(ui, review, name, width);
    ui.add_space(GAP);
    let tiles = tiles(ui, review, width);
    top.union(tiles)
}

/// How many of `parts` go in each row, so that every row is full.
const fn in_rows(parts: usize, width: f32) -> usize {
    if width < 760.0 {
        1
    } else if parts == 3 && width >= 1100.0 {
        3
    } else {
        2
    }
}

/// Lays `parts` side by side where there is room; a last one alone fills its row.
fn beside(ui: &mut Ui, width: f32, height: f32, parts: &mut [&mut dyn FnMut(&mut Ui, Rect)]) {
    let columns = in_rows(parts.len(), width);
    for row in parts.chunks_mut(columns) {
        #[expect(clippy::cast_precision_loss, reason = "up to three")]
        let across = row.len() as f32;
        let each = GAP.mul_add(-(across - 1.0), width) / across;
        let (area, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
        let mut left = area.left();
        for part in row {
            panel(
                ui,
                Rect::from_min_size(pos2(left, area.top()), vec2(each, height)),
                *part,
            );
            left += each + GAP;
        }
        ui.add_space(GAP);
    }
}

/// A card with `add` in it, given the room inside.
fn panel(ui: &mut Ui, rect: Rect, add: &mut dyn FnMut(&mut Ui, Rect)) {
    ui.painter().rect_filled(rect, RADIUS, theme::surface());
    let inner = rect.shrink(PAD);
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(("review-panel", rect.left().to_bits(), rect.top().to_bits()))
            .max_rect(inner)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    add(&mut child, inner);
}

/// Everything under the picture part.
fn rest(ui: &mut Ui, review: &Review, width: f32) {
    let mut kinds = |ui: &mut Ui, room: Rect| {
        title(ui, t("Genres"));
        genres(ui, review, room.width());
    };
    let mut kinds_shown = review.genres.is_empty();
    if !review.top.is_empty() {
        section(ui, t("Watched most"));
        let (each, posters) = poster_room(review.top.len(), width);
        let left = width - posters - GAP;
        // The genres fill what the posters leave of the row.
        if left >= 320.0 && !kinds_shown {
            let height = each.mul_add(1.5, 46.0);
            let (area, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
            let mut row = ui.new_child(egui::UiBuilder::new().max_rect(area));
            top(&mut row, &review.top, each);
            let beside = Rect::from_min_max(
                pos2(area.right() - left, area.top()),
                pos2(area.right(), each.mul_add(1.5, area.top())),
            );
            panel(ui, beside, &mut kinds);
            kinds_shown = true;
        } else {
            top(ui, &review.top, each);
        }
        ui.add_space(26.0);
    }
    section(ui, t("Your habits"));
    let mut by_hour = |ui: &mut Ui, room: Rect| {
        title(ui, t("When you watch"));
        let name = |hour: usize| o_clock(hour);
        let label = |hour: usize| hour.is_multiple_of(6).then(|| o_clock(hour));
        bars(ui, "review-hour", &review.hours, room, &name, &label);
    };
    // One month has nothing to be compared with.
    let several = review.steps.iter().filter(|(_, secs)| *secs > 0).count() > 1;
    let mut over_time = |ui: &mut Ui, room: Rect| {
        let (heading, values) = (
            match review.steps.first() {
                Some((Step::Day(_), _)) => t("Day by day"),
                Some((Step::Year(_), _)) => t("Year by year"),
                _ => t("Month by month"),
            },
            review.steps.iter().map(|(_, s)| *s).collect::<Vec<_>>(),
        );
        title(ui, heading);
        let step = |i: usize| review.steps.get(i).map(|(step, _)| *step);
        let name = |i: usize| step(i).map_or_else(String::new, step_name);
        let label = |i: usize| step_label(step(i)?, i, values.len());
        bars(ui, "review-step", &values, room, &name, &label);
    };
    let mut moments = |ui: &mut Ui, _: Rect| {
        title(ui, t("Worth a mention"));
        for (icon, line) in mentions(review) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                let (tile, _) = ui.allocate_exact_size(vec2(32.0, 32.0), Sense::hover());
                ui.painter()
                    .rect_filled(tile, theme::RADIUS_SM, ACCENT.gamma_multiply(0.14));
                ui.painter().text(
                    tile.center(),
                    Align2::CENTER_CENTER,
                    icons::icon(icon),
                    FontId::proportional(15.0),
                    ACCENT,
                );
                ui.add(
                    egui::Label::new(RichText::new(line).size(14.0).color(theme::text_soft()))
                        .truncate(),
                );
            });
            ui.add_space(6.0);
        }
    };
    let mut parts: Vec<&mut dyn FnMut(&mut Ui, Rect)> = vec![&mut by_hour];
    if several {
        parts.push(&mut over_time);
    }
    if !kinds_shown {
        parts.push(&mut kinds);
    }
    if !mentions(review).is_empty() {
        parts.push(&mut moments);
    }
    beside(ui, width, 230.0, &mut parts);
}

/// The full name of a bar.
fn step_name(step: Step) -> String {
    match step {
        Step::Day(day) => {
            let (_, month, day) = torrent::calendar::ymd(day);
            format!("{day} {}", t(month_name(month)))
        }
        Step::Month(month) => t(month_name(month)).to_owned(),
        Step::Year(year) => year.to_string(),
    }
}

/// What is written under bar `i` of `count`, if it fits.
fn step_label(step: Step, i: usize, count: usize) -> Option<String> {
    match step {
        // 1 January 1970 was a Thursday.
        Step::Day(day) if count <= 7 => usize::try_from((day + 3).rem_euclid(7))
            .ok()
            .and_then(|d| WEEKDAYS.get(d))
            .map(|d| t(d).to_owned()),
        // Counted from today, the last.
        Step::Day(day) => (count - 1 - i)
            .is_multiple_of(7)
            .then(|| torrent::calendar::ymd(day).2.to_string()),
        Step::Month(month) => month_name(month).get(..1).map(str::to_owned),
        Step::Year(year) => (count <= 12).then(|| year.to_string()),
    }
}

/// The name of month 1 to 12.
fn month_name(month: u32) -> &'static str {
    usize::try_from(month)
        .ok()
        .and_then(|m| MONTHS.get(m.checked_sub(1)?))
        .copied()
        .unwrap_or_default()
}

fn section(ui: &mut Ui, text: &str) {
    ui.label(theme::display(text, 22.0, theme::semibold()).color(theme::text()));
    ui.add_space(12.0);
}

fn title(ui: &mut Ui, text: &str) {
    ui.label(
        RichText::new(text)
            .size(15.0)
            .family(theme::semibold())
            .color(theme::text()),
    );
    ui.add_space(10.0);
}

/// The hours, large, over the faded art of the title watched most, with its
/// poster beside them.
fn hero(ui: &mut Ui, review: &Review, name: &str, width: f32) -> Rect {
    const HEIGHT: f32 = 300.0;
    let (rect, _) = ui.allocate_exact_size(vec2(width, HEIGHT), Sense::hover());
    let first = review.top.first();
    let (light, dark) = theme::title_colors(first.map_or("Sajilo", |f| f.name.as_str()));
    theme::rounded_gradient(ui, rect, RADIUS, light, dark);
    if let Some(url) = first.and_then(|f| f.poster_url.as_deref()) {
        theme::paint_cover(ui, url, rect, 2.0 / 3.0, RADIUS);
    }
    // Faded towards the page, so its text reads over any poster.
    ui.painter().rect_filled(rect, RADIUS, theme::veil(110));
    theme::rounded_sideways(ui, rect, RADIUS, theme::veil(235), theme::veil(60));
    let strong = theme::ink(255);
    let soft = theme::ink(190);
    let inner = rect.shrink(32.0);
    let poster_w = 157.0;
    let beside = width >= 640.0 && first.is_some();
    let text_w = if beside {
        inner.width() - poster_w - 32.0
    } else {
        inner.width()
    };
    let line = |text: String, font: FontId, color| {
        let mut job = egui::text::LayoutJob::simple_singleline(text, font, color);
        job.wrap = egui::text::TextWrapping::truncate_at_width(text_w);
        ui.painter().layout_job(job)
    };
    let whose = match review.period {
        Period::Year(year) if name.is_empty() || name == "Default" => tf(format!("Your {year}")),
        period if name.is_empty() || name == "Default" => period_name(period),
        period => format!("{name} · {}", period_name(period)),
    };
    let whose = line(whose, FontId::new(20.0, theme::semibold()), strong);
    let (amount, unit) = if review.secs < 3600 {
        (review.secs / 60, t("minutes watched"))
    } else if review.secs < 5400 {
        (1, t("hour watched"))
    } else {
        ((review.secs + 1800) / 3600, t("hours watched"))
    };
    let amount = line(
        amount.to_string(),
        FontId::new(92.0, theme::semibold()),
        strong,
    );
    let unit = line(
        unit.to_owned(),
        FontId::new(22.0, theme::semibold()),
        strong,
    );
    let in_films = aside(review).map(|said| line(said, FontId::proportional(15.0), soft));
    let painter = ui.painter();
    painter.galley(inner.min, whose, strong);
    let mut y = inner.bottom();
    if let Some(like) = in_films {
        y -= like.size().y;
        painter.galley(pos2(inner.left(), y), like, soft);
        y -= 4.0;
    }
    y -= unit.size().y;
    painter.galley(pos2(inner.left(), y), unit, strong);
    y -= amount.size().y - 8.0;
    painter.galley(pos2(inner.left() - 4.0, y), amount, strong);
    if let Some(first) = first.filter(|_| beside) {
        let poster = Rect::from_min_size(
            pos2(inner.right() - poster_w, inner.top()),
            vec2(poster_w, inner.height()),
        );
        theme::cover_or_colors(
            ui,
            first.poster_url.as_deref(),
            poster,
            2.0 / 3.0,
            theme::RADIUS_MD,
            (light, dark),
        );
        rank(ui, poster, 1);
    }
    rect
}

/// What the hours compare to: the days before, or films.
fn aside(review: &Review) -> Option<String> {
    if let (Period::Days(n), Some(before)) = (review.period, review.before) {
        let (more, less) = (
            review.secs.saturating_sub(before),
            before.saturating_sub(review.secs),
        );
        return Some(if more >= 60 {
            tf(format!("{} more than the {n} days before", hours(more)))
        } else if less >= 60 {
            tf(format!("{} less than the {n} days before", hours(less)))
        } else {
            tf(format!("As much as the {n} days before"))
        });
    }
    // Two hours is a film's length.
    let films = review.secs / 7200;
    (films > 1).then(|| tf(format!("Like {films} films back to back")))
}

/// A title's place in the list, on its poster's corner.
fn rank(ui: &Ui, poster: Rect, place: usize) {
    let at = poster.min + vec2(20.0, 20.0);
    let fill = if place == 1 {
        ACCENT
    } else {
        egui::Color32::from_black_alpha(190)
    };
    ui.painter().circle_filled(at, 13.0, fill);
    ui.painter().text(
        at,
        Align2::CENTER_CENTER,
        place,
        FontId::new(13.0, theme::semibold()),
        egui::Color32::WHITE,
    );
}

/// Films, episodes, days and the longest run, each on its own card.
fn tiles(ui: &mut Ui, review: &Review, width: f32) -> Rect {
    const HEIGHT: f32 = 92.0;
    let tiles = [
        (
            Icon::Film,
            review.films,
            one(review.films, "film finished", "films finished"),
        ),
        (
            Icon::Tv,
            review.episodes,
            one(review.episodes, "episode finished", "episodes finished"),
        ),
        (
            Icon::Calendar,
            review.days,
            one(
                review.days,
                "day with something on",
                "days with something on",
            ),
        ),
        (
            Icon::Flame,
            review.streak,
            one(
                review.streak,
                "day in a row at most",
                "days in a row at most",
            ),
        ),
    ];
    let columns = if width >= 760.0 { 4 } else { 2 };
    let rows = tiles.len().div_ceil(columns);
    #[expect(clippy::cast_precision_loss, reason = "a few tiles")]
    let (across, down) = (columns as f32, rows as f32);
    let each = GAP.mul_add(-(across - 1.0), width) / across;
    let (area, _) = ui.allocate_exact_size(
        vec2(width, GAP.mul_add(down - 1.0, HEIGHT * down)),
        Sense::hover(),
    );
    for (i, (icon, value, label)) in tiles.into_iter().enumerate() {
        #[expect(clippy::cast_precision_loss, reason = "a few tiles")]
        let (col, row) = ((i % columns) as f32, (i / columns) as f32);
        let rect = Rect::from_min_size(
            area.min + vec2((each + GAP) * col, (HEIGHT + GAP) * row),
            vec2(each, HEIGHT),
        );
        let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
        painter.rect_filled(rect, RADIUS, theme::surface());
        let inner = rect.shrink2(vec2(18.0, 16.0));
        painter.text(
            inner.left_top(),
            Align2::LEFT_TOP,
            value,
            FontId::new(32.0, theme::semibold()),
            theme::text(),
        );
        painter.text(
            inner.left_bottom(),
            Align2::LEFT_BOTTOM,
            t(label),
            FontId::proportional(13.0),
            theme::muted(),
        );
        painter.text(
            inner.right_top() + vec2(0.0, 4.0),
            Align2::RIGHT_TOP,
            icons::icon(icon),
            FontId::proportional(18.0),
            theme::muted(),
        );
    }
    area
}

const fn one(n: usize, single: &'static str, many: &'static str) -> &'static str {
    if n == 1 { single } else { many }
}

/// A bar for each of `values` in what is left of `room`; the longest carries its
/// value, the others tell it under the pointer.
fn bars(
    ui: &Ui,
    id: &str,
    values: &[u64],
    room: Rect,
    name: &dyn Fn(usize) -> String,
    label: &dyn Fn(usize) -> Option<String>,
) {
    let area = Rect::from_min_max(pos2(room.left(), ui.cursor().top()), room.max);
    let base = area.bottom() - 20.0;
    let most = values.iter().copied().max().unwrap_or(0);
    #[expect(clippy::cast_precision_loss, reason = "12 or 24 bars")]
    let step = area.width() / values.len().max(1) as f32;
    let bar = (step * 0.62).min(24.0);
    ui.painter().hline(
        area.x_range(),
        base,
        egui::Stroke::new(1.0, theme::border()),
    );
    let mut labelled = false;
    let mut x = step.mul_add(0.5, area.left());
    for (i, secs) in values.iter().enumerate() {
        let said = format!("{}: {}", name(i), hours(*secs));
        let hit = Rect::from_x_y_ranges(x - step / 2.0..=x + step / 2.0, area.y_range());
        let response = super::access::name(
            ui.interact(hit, ui.scope_id().with((id, i)), Sense::hover()),
            egui::Role::Label,
            &said,
        );
        let height = theme::ratio(*secs, most) * (base - area.top() - 22.0);
        let mark = Rect::from_min_max(
            pos2(x - bar / 2.0, base - height.max(3.0)),
            pos2(x + bar / 2.0, base),
        );
        let round = egui::CornerRadius {
            nw: 4,
            ne: 4,
            sw: 0,
            se: 0,
        };
        let top = *secs == most && most > 0 && !labelled;
        let color = if *secs == 0 {
            theme::border()
        } else if top || response.hovered() {
            ACCENT
        } else {
            ACCENT.gamma_multiply(0.55)
        };
        ui.painter().rect_filled(mark, round, color);
        if top {
            labelled = true;
            ui.painter().text(
                mark.center_top() - vec2(0.0, 4.0),
                Align2::CENTER_BOTTOM,
                hours(*secs),
                FontId::new(12.0, theme::semibold()),
                theme::text(),
            );
        }
        if let Some(label) = label(i) {
            // The first of the day starts at the edge, not half outside it.
            let (at, align) = if i == 0 && values.len() > 12 {
                (area.left(), Align2::LEFT_BOTTOM)
            } else {
                (x, Align2::CENTER_BOTTOM)
            };
            ui.painter().text(
                pos2(at, area.bottom()),
                align,
                label,
                FontId::proportional(12.0),
                theme::muted(),
            );
        }
        response.on_hover_text(said);
        x += step;
    }
}

/// How wide each of `count` posters is in `width`, and all of them with the
/// space between.
fn poster_room(count: usize, width: f32) -> (f32, f32) {
    #[expect(clippy::cast_precision_loss, reason = "up to five")]
    let count = count as f32;
    let each = (GAP.mul_add(-4.0, width) / 5.0).clamp(96.0, 190.0);
    (each, GAP.mul_add(count - 1.0, each * count))
}

/// The titles watched most, as ranked posters `each` wide.
fn top(ui: &mut Ui, top: &[TopTitle], each: f32) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(GAP, GAP);
        for (i, entry) in top.iter().enumerate() {
            let (cell, response) =
                ui.allocate_exact_size(vec2(each, each.mul_add(1.5, 46.0)), Sense::hover());
            let poster = Rect::from_min_size(cell.min, vec2(each, each * 1.5));
            theme::cover_or_colors(
                ui,
                entry.poster_url.as_deref(),
                poster,
                2.0 / 3.0,
                theme::RADIUS_MD,
                theme::title_colors(&entry.name),
            );
            rank(ui, poster, i + 1);
            let said = format!("{}: {}", entry.name, hours(entry.secs));
            let lines = [
                (entry.name.clone(), 14.0, theme::text(), 8.0),
                (hours(entry.secs), 13.0, theme::muted(), 28.0),
            ];
            for (text, size, color, below) in lines {
                let mut job = egui::text::LayoutJob::simple_singleline(
                    text,
                    FontId::proportional(size),
                    color,
                );
                job.wrap = egui::text::TextWrapping::truncate_at_width(each);
                let galley = ui.painter().layout_job(job);
                ui.painter()
                    .galley(pos2(cell.left(), poster.bottom() + below), galley, color);
            }
            super::access::name(response, egui::Role::Label, &said).on_hover_text(said);
        }
    });
}

/// The genres by time. In hours: a title has several genres, so shares of the
/// whole would add up to more than all of it.
fn genres(ui: &mut Ui, review: &Review, width: f32) {
    let most = review
        .genres
        .first()
        .map_or(1.0, |(_, share)| share.max(0.01));
    for (name, share) in &review.genres {
        let (row, _) = ui.allocate_exact_size(vec2(width, 26.0), Sense::hover());
        ui.painter().text(
            row.left_center(),
            Align2::LEFT_CENTER,
            t(name),
            FontId::proportional(14.0),
            theme::text_soft(),
        );
        ui.painter().text(
            row.right_center(),
            Align2::RIGHT_CENTER,
            hours(part_of(review.secs, *share)),
            FontId::proportional(13.0),
            theme::muted(),
        );
        let track = Rect::from_min_max(
            pos2(row.left() + 130.0, row.center().y - 4.0),
            pos2(row.right() - 60.0, row.center().y + 4.0),
        );
        let mut bar = track;
        bar.set_width((track.width() * share / most).max(8.0));
        ui.painter().rect_filled(bar, 4, ACCENT);
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "a share of a year's seconds, shown in whole hours"
)]
fn part_of(secs: u64, share: f32) -> u64 {
    (secs as f64 * f64::from(share)) as u64
}

/// The longest day, the binge and the usual hour, where there is
/// something to say.
fn mentions(review: &Review) -> Vec<(Icon, String)> {
    let mut lines = Vec::new();
    if let Some((day, secs)) = review.busiest {
        let (_, month, day) = torrent::calendar::ymd(day);
        lines.push((
            Icon::Trophy,
            tf(format!(
                "{} on {day} {}, your longest day",
                hours(secs),
                t(month_name(month))
            )),
        ));
    }
    if let Some((title, count)) = &review.binge {
        lines.push((
            Icon::Zap,
            tf(format!("{count} episodes of {title} in one day")),
        ));
    }
    if let Some((hour, _)) = review
        .hours
        .iter()
        .enumerate()
        .max_by_key(|(hour, secs)| (**secs, std::cmp::Reverse(*hour)))
        .filter(|(_, secs)| **secs > 0)
    {
        let icon = if (6..18).contains(&hour) {
            Icon::Sun
        } else {
            Icon::Moon
        };
        lines.push((icon, tf(format!("Mostly around {}", o_clock(hour)))));
    }
    lines
}

/// `9 PM`.
fn o_clock(hour: usize) -> String {
    let half = if hour < 12 { "AM" } else { "PM" };
    let twelve = if hour.is_multiple_of(12) {
        12
    } else {
        hour % 12
    };
    format!("{twelve} {half}")
}

/// Takes the picture of `card` when `save` was pressed, and keeps it where the
/// viewer says once it is there.
fn picture(ui: &Ui, card: Rect, period: Period, save: bool) {
    let taken = egui::Id::NULL.with("review-picture");
    if save {
        if ui.clip_rect().contains_rect(card) {
            let ctx = ui.ctx().clone();
            ui.ctx().request_screenshot(move |image| {
                ctx.data_mut(|d| d.insert_temp(taken, image));
                ctx.request_repaint();
            });
        } else {
            // Part of the card is off the page.
            ui.scroll_to_rect(card, Some(egui::Align::Min));
            super::notices::say(
                ui.ctx(),
                t("Make the window taller so the whole card fits, then save it."),
            );
        }
    }
    let Some(image) = ui.data_mut(|d| d.remove_temp::<std::sync::Arc<egui::ColorImage>>(taken))
    else {
        return;
    };
    let part = image.region(&card, Some(ui.ctx().pixels_per_point()));
    if let Some(path) = rfd::FileDialog::new()
        .add_filter(t("Picture"), &["png"])
        .set_file_name(match period {
            Period::Days(n) => format!("sajilo-{n}-days.png"),
            Period::Year(year) => format!("sajilo-{year}.png"),
            Period::All => "sajilo.png".to_owned(),
        })
        .save_file()
        && let Err(e) = write_png(&part, &path)
    {
        super::notices::say(ui.ctx(), &tf(format!("Couldn't save the picture: {e:#}")));
    }
}

fn write_png(picture: &egui::ColorImage, path: &std::path::Path) -> anyhow::Result<()> {
    use anyhow::Context as _;
    let [width, height] = picture.resolution();
    let pixels: Vec<u8> = picture
        .pixels()
        .iter()
        .flat_map(|p| [p.r(), p.g(), p.b()])
        .collect();
    image::RgbImage::from_raw(u32::try_from(width)?, u32::try_from(height)?, pixels)
        .context("the picture is incomplete")?
        .save_with_format(path, image::ImageFormat::Png)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_times_in_words() {
        assert_eq!(hours(0), "0 min");
        assert_eq!(hours(3000), "50 min");
        assert_eq!(hours(5400), "2 h");
        assert_eq!(o_clock(0), "12 AM");
        assert_eq!(o_clock(12), "12 PM");
        assert_eq!(o_clock(21), "9 PM");
    }

    #[test]
    fn compares_with_the_days_before() {
        let mut review = Review {
            period: Period::Days(7),
            secs: 5 * 3600,
            before: Some(3 * 3600),
            ..Review::default()
        };
        let said = |review: &Review| aside(review).unwrap_or_default();
        assert_eq!(said(&review), "2 h more than the 7 days before");
        review.before = Some(6 * 3600);
        assert_eq!(said(&review), "1 h less than the 7 days before");
        review.before = None;
        assert_eq!(said(&review), "Like 2 films back to back");
    }

    #[test]
    fn bars_are_labelled_where_there_is_room() {
        // 26 December 2026, a Saturday.
        let day = Step::Day(20_813);
        assert_eq!(step_name(day), "26 December");
        assert_eq!(step_label(day, 6, 7).as_deref(), Some("Sat"));
        assert_eq!(step_label(day, 29, 30).as_deref(), Some("26"));
        assert_eq!(step_label(day, 28, 30), None);
        assert_eq!(step_label(Step::Month(3), 2, 12).as_deref(), Some("M"));
    }

    #[test]
    fn mentions_only_what_there_is() {
        assert!(mentions(&Review::default()).is_empty());
        let mut review = Review {
            busiest: Some((20_456, 3 * 3600)),
            binge: Some(("Caminandes".to_owned(), 3)),
            ..Review::default()
        };
        review.hours[21] = 60;
        let lines: Vec<String> = mentions(&review)
            .into_iter()
            .map(|(_, line)| line)
            .collect();
        assert_eq!(
            lines,
            [
                "3 h on 3 January, your longest day",
                "3 episodes of Caminandes in one day",
                "Mostly around 9 PM",
            ]
        );
    }

    #[test]
    fn writes_a_picture_that_opens() -> anyhow::Result<()> {
        let path = std::env::temp_dir().join(format!("sajilo-review-{}.png", std::process::id()));
        let picture = egui::ColorImage::filled([4, 3], egui::Color32::RED);
        write_png(&picture, &path)?;
        let read = image::open(&path)?.to_rgb8();
        std::fs::remove_file(&path)?;
        assert_eq!(read.dimensions(), (4, 3));
        assert_eq!(read.get_pixel(3, 2).0, [255, 0, 0]);
        Ok(())
    }
}
