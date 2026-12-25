//! Year in review: what the active profile watched in a year, on one card
//! that can be saved as a picture.

use crate::ui::i18n::{t, tf};
use eframe::egui::{self, Align2, FontId, Rect, RichText, Sense, Ui, pos2, vec2};
use torrent::controller::{Command, Snapshot};
use torrent::review::{Review, TopTitle};

use super::Action;
use super::icons::{self, Icon};
use super::theme::{self, ACCENT, MARGIN};

const CARD_W: f32 = 940.0;
const GAP: f32 = 18.0;
const RADIUS: u8 = 14;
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

pub fn show(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    let review = &*snap.review;
    let width = 2.0f32
        .mul_add(-MARGIN, ui.available_width())
        .clamp(320.0, CARD_W);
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
            let card = card(ui, review, &snap.active_profile.name, width);
            picture(ui, card, review.year, save);
        });
    });
    ui.add_space(48.0);
}

fn nothing(ui: &mut Ui, actions: &mut Vec<Action>) {
    theme::two_tone(
        ui,
        t("Your year"),
        "will show here once you watch something",
        30.0,
    );
    ui.add_space(18.0);
    if theme::primary_button(ui, t("Find something to watch")).clicked() {
        actions.push(Action::Home);
    }
}

/// The year, the other years, and Save as picture. True when that is pressed.
fn header(ui: &mut Ui, review: &Review, actions: &mut Vec<Action>) -> bool {
    let mut save = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        for year in &review.years {
            if theme::pill(ui, &year.to_string(), *year == review.year).clicked() {
                actions.push(Action::Send(Command::ReviewYear(Some(*year))));
            }
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            save = theme::secondary_button(
                ui,
                &icons::with_label(Icon::Download, t("Save as picture")),
            )
            .clicked();
        });
    });
    save
}

/// `3 h`, or minutes under an hour.
fn hours(secs: u64) -> String {
    if secs < 3600 {
        tf(format!("{} min", secs / 60))
    } else {
        format!("{} h", (secs + 1800) / 3600)
    }
}

fn card(ui: &mut Ui, review: &Review, name: &str, width: f32) -> Rect {
    egui::Frame::new()
        .fill(theme::surface())
        .corner_radius(RADIUS)
        .inner_margin(26.0)
        .show(ui, |ui| {
            let inner = width - 52.0;
            ui.set_width(inner);
            let whose = if name.is_empty() {
                "in films and series".to_owned()
            } else {
                tf(format!("in films and series, for {name}"))
            };
            theme::two_tone(ui, &tf(format!("Your {}", review.year)), &whose, 30.0);
            ui.add_space(20.0);
            tiles(ui, review, inner);
            ui.add_space(24.0);
            let half = (inner - GAP) / 2.0;
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = GAP;
                ui.vertical(|ui| {
                    ui.set_width(half);
                    title(ui, t("Hours by month"));
                    months(ui, &review.months, half);
                });
                ui.vertical(|ui| {
                    ui.set_width(half);
                    title(ui, t("Watched most"));
                    top(ui, &review.top, half);
                });
            });
            ui.add_space(20.0);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = GAP;
                ui.vertical(|ui| {
                    ui.set_width(half);
                    title(ui, t("Genres"));
                    genres(ui, &review.genres, half);
                });
                ui.vertical(|ui| {
                    ui.set_width(half);
                    title(ui, t("Worth a mention"));
                    for line in mentions(review) {
                        ui.label(RichText::new(line).size(14.0).color(theme::text_soft()));
                        ui.add_space(4.0);
                    }
                });
            });
            ui.add_space(8.0);
            ui.label(RichText::new(t("Sajilo")).size(12.0).color(theme::muted()));
        })
        .response
        .rect
}

fn title(ui: &mut Ui, text: &str) {
    ui.label(
        RichText::new(text)
            .size(15.0)
            .family(theme::semibold())
            .color(theme::text()),
    );
    ui.add_space(8.0);
}

fn tiles(ui: &mut Ui, review: &Review, width: f32) {
    let tiles = [
        (hours(review.secs), "watched"),
        (review.films.to_string(), one(review.films, "film", "films")),
        (
            review.episodes.to_string(),
            one(review.episodes, "episode", "episodes"),
        ),
        (review.days.to_string(), one(review.days, "day", "days")),
    ];
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = GAP;
        let each = GAP.mul_add(-3.0, width) / 4.0;
        for (value, label) in tiles {
            ui.vertical(|ui| {
                ui.set_width(each);
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(theme::display(value, 34.0, theme::semibold()).color(theme::text()));
                ui.label(RichText::new(label).size(13.0).color(theme::muted()));
            });
        }
    });
}

const fn one(n: usize, single: &'static str, many: &'static str) -> &'static str {
    if n == 1 { single } else { many }
}

/// A bar for each month; the longest carries its value, the others tell it
/// under the pointer.
fn months(ui: &mut Ui, months: &[u64; 12], width: f32) {
    const HEIGHT: f32 = 150.0;
    let (area, _) = ui.allocate_exact_size(vec2(width, HEIGHT), Sense::hover());
    let base = area.bottom() - 20.0;
    let most = months.iter().copied().max().unwrap_or(0);
    let step = width / 12.0;
    let bar = (step * 0.6).min(24.0);
    ui.painter().hline(
        area.x_range(),
        base,
        egui::Stroke::new(1.0, theme::border()),
    );
    let mut labelled = false;
    let mut x = step.mul_add(0.5, area.left());
    for (name, secs) in MONTHS.iter().zip(months) {
        let hit = Rect::from_x_y_ranges(x - step / 2.0..=x + step / 2.0, area.y_range());
        let response = super::access::name(
            ui.interact(
                hit,
                ui.scope_id().with(("review-month", name)),
                Sense::hover(),
            ),
            egui::Role::Label,
            &format!("{name}, {}", hours(*secs)),
        );
        let height = theme::ratio(*secs, most) * (HEIGHT - 44.0);
        let mark = Rect::from_min_max(
            pos2(x - bar / 2.0, base - height.max(2.0)),
            pos2(x + bar / 2.0, base),
        );
        if *secs > 0 {
            let top = egui::CornerRadius {
                nw: 4,
                ne: 4,
                sw: 0,
                se: 0,
            };
            let color = if response.hovered() {
                ACCENT.gamma_multiply(0.8)
            } else {
                ACCENT
            };
            ui.painter().rect_filled(mark, top, color);
        }
        if *secs == most && most > 0 && !labelled {
            labelled = true;
            ui.painter().text(
                mark.center_top() - vec2(0.0, 4.0),
                Align2::CENTER_BOTTOM,
                hours(*secs),
                FontId::proportional(12.0),
                theme::text(),
            );
        }
        ui.painter().text(
            pos2(x, area.bottom()),
            Align2::CENTER_BOTTOM,
            &name[..1],
            FontId::proportional(12.0),
            theme::muted(),
        );
        response.on_hover_text(format!("{name}: {}", hours(*secs)));
        x += step;
    }
}

fn top(ui: &mut Ui, top: &[TopTitle], width: f32) {
    let gap = 10.0_f32;
    let each = gap.mul_add(-4.0, width) / 5.0;
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for entry in top {
            ui.vertical(|ui| {
                ui.set_width(each);
                ui.spacing_mut().item_spacing.y = 3.0;
                let (poster, response) =
                    ui.allocate_exact_size(vec2(each, each * 1.5), Sense::hover());
                let colors = theme::title_colors(&entry.name);
                theme::cover_or_colors(
                    ui,
                    entry.poster_url.as_deref(),
                    poster,
                    2.0 / 3.0,
                    6,
                    colors,
                );
                response.on_hover_text(format!("{}: {}", entry.name, hours(entry.secs)));
                ui.add(
                    egui::Label::new(
                        RichText::new(&entry.name)
                            .size(12.0)
                            .color(theme::text_soft()),
                    )
                    .truncate(),
                );
                ui.label(
                    RichText::new(hours(entry.secs))
                        .size(12.0)
                        .color(theme::muted()),
                );
            });
        }
    });
}

fn genres(ui: &mut Ui, genres: &[(String, f32)], width: f32) {
    for (name, share) in genres {
        let (row, _) = ui.allocate_exact_size(vec2(width, 20.0), Sense::hover());
        ui.painter().text(
            row.left_center(),
            Align2::LEFT_CENTER,
            name,
            FontId::proportional(13.5),
            theme::text_soft(),
        );
        ui.painter().text(
            row.right_center(),
            Align2::RIGHT_CENTER,
            format!("{:.0}%", share * 100.0),
            FontId::proportional(13.0),
            theme::muted(),
        );
        let track = Rect::from_min_max(
            pos2(row.left() + 150.0, row.center().y - 3.0),
            pos2(row.right() - 48.0, row.center().y + 3.0),
        );
        ui.painter().rect_filled(track, 3, theme::sunken());
        let mut bar = track;
        bar.set_width((track.width() * share).max(4.0));
        ui.painter().rect_filled(bar, 3, ACCENT);
    }
}

/// The streak, the longest day, the binge and the usual hour, where there is
/// something to say.
fn mentions(review: &Review) -> Vec<String> {
    let mut lines = Vec::new();
    if review.streak > 1 {
        lines.push(tf(format!(
            "{} days in a row, your longest run",
            review.streak
        )));
    }
    if let Some((day, secs)) = review.busiest {
        let (_, month, day) = torrent::calendar::ymd(day);
        let month = usize::try_from(month)
            .ok()
            .and_then(|m| MONTHS.get(m.checked_sub(1)?))
            .copied()
            .unwrap_or_default();
        lines.push(format!(
            "{} on {day} {month}, your longest day",
            hours(secs)
        ));
    }
    if let Some((title, count)) = &review.binge {
        lines.push(tf(format!("{count} episodes of {title} in one day")));
    }
    if let Some((hour, _)) = review
        .hours
        .iter()
        .enumerate()
        .max_by_key(|(hour, secs)| (**secs, std::cmp::Reverse(*hour)))
        .filter(|(_, secs)| **secs > 0)
    {
        lines.push(tf(format!("Mostly around {}", o_clock(hour))));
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
fn picture(ui: &Ui, card: Rect, year: i64, save: bool) {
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
        .set_file_name(format!("sajilo-{year}.png"))
        .save_file()
        && let Err(e) = write_png(&part, &path)
    {
        super::notices::say(ui.ctx(), &tf(format!("Couldn't save the picture: {e:#}")));
    }
}

fn write_png(picture: &egui::ColorImage, path: &std::path::Path) -> anyhow::Result<()> {
    use anyhow::Context as _;
    let [width, height] = picture.size;
    let pixels: Vec<u8> = picture
        .pixels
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
    fn mentions_only_what_there_is() {
        assert_eq!(mentions(&Review::default()), Vec::<String>::new());
        let mut review = Review {
            streak: 4,
            busiest: Some((20_456, 3 * 3600)),
            binge: Some(("Caminandes".to_owned(), 3)),
            ..Review::default()
        };
        review.hours[21] = 60;
        assert_eq!(
            mentions(&review),
            [
                "4 days in a row, your longest run",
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
