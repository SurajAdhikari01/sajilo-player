//! Home screen: the numbers that matter, a Continue card beside the next
//! episode to air, Up next, one card per followed show, the watchlist, then
//! rows to browse from TMDB and your add-ons.

use crate::ui::access::Named as _;
use crate::ui::i18n::{t, tf};
use eframe::egui::{self, Color32, FontId, Label, Rect, RichText, Sense, Ui, pos2, vec2};
use torrent::controller::{ShowView, Snapshot, TitleView, UpcomingView};

use super::Action;
use super::icons::{self, Icon};
use super::theme::{self, ACCENT, MARGIN};
use super::widgets;

mod adding;
mod panels;
pub(super) use adding::adding;
use panels::up_next_and_coming;

pub fn show(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    let offline = snap.settings.offline_mode || snap.auto_offline;
    if offline {
        indented(ui, |ui| {
            ui.add_space(16.0);
            egui::Frame::new()
                .fill(theme::surface())
                .corner_radius(theme::RADIUS_MD)
                .inner_margin(vec2(14.0, 10.0))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(icons::with_label(
                            Icon::HardDrive,
                            if snap.settings.offline_mode {
                                t("Offline Mode — showing titles ready on this device.")
                            } else {
                                t("No internet connection detected — showing titles ready offline.")
                            },
                        ))
                        .size(13.0)
                        .color(theme::muted()),
                    );
                });
        });
    }
    ui.add_space(28.0);

    // What to watch next, part-way through or the next episode, latest first.
    let mut going: Vec<&TitleView> = snap
        .titles
        .iter()
        .filter(|t| {
            t.up_next.is_some() && !t.hidden_from_continue && (!offline || t.bytes_on_disk > 0)
        })
        .collect();
    going.sort_by_key(|t| std::cmp::Reverse(t.last_watched_at));
    let today = torrent::calendar::today();
    let now = i64::try_from(torrent::library::now_secs()).unwrap_or(i64::MAX);
    let upcoming: &[UpcomingView] = if offline { &[] } else { &snap.upcoming };

    theme::publish_bar_stats(ui.ctx(), bar_numbers(snap, upcoming, today));
    hero(
        ui,
        going.first().copied(),
        next_to_air(upcoming, now),
        upcoming,
        (today, now),
        actions,
    );
    if torrent::linked::CARRY_ON && snap.linked.devices.iter().any(|d| d.playing.is_some()) {
        indented(ui, |ui| {
            ui.set_max_width(content_width(ui) - MARGIN);
            super::settings::playing_elsewhere(ui, snap, actions);
        });
    }
    up_next_and_coming(
        ui,
        going.get(1..).unwrap_or_default(),
        upcoming,
        &snap.titles,
        actions,
    );

    let mut watchlist: Vec<&TitleView> = snap
        .titles
        .iter()
        .filter(|t| {
            t.watchlist
                && (t.total == 0 || t.watched < t.total)
                && (!offline || t.bytes_on_disk > 0)
        })
        .collect();
    watchlist.sort_by_key(|t| std::cmp::Reverse(t.added_at));
    poster_row(ui, t("Your watchlist"), &watchlist, actions);
    let again = watch_again(&snap.titles, torrent::library::now_secs(), offline);
    poster_row(ui, t("Watch again"), &again, actions);

    if !snap.adding.is_empty() {
        let width = content_width(ui);
        indented(ui, |ui| ui.vertical(|ui| adding(ui, snap, width, actions)));
        ui.add_space(32.0);
    }
    // Then things to browse: recommendations, trending, add-on catalogs.
    if !offline {
        let shelves_loading = snap.discover.loading
            && snap.discover.shelves.is_empty()
            && snap.addon_shelves.is_empty();
        let real_alpha = ui.ctx().animate_bool_with_time(
            ui.scope_id().with("home-shelves-ready"),
            !shelves_loading,
            0.22,
        );
        if shelves_loading {
            startup_skeleton(ui);
        } else if real_alpha < 1.0 {
            ui.scope(|ui| {
                ui.multiply_opacity(real_alpha);
                super::discover::rows(ui, snap, actions);
            });
        } else {
            super::discover::rows(ui, snap, actions);
        }
    }
    storage_strip(ui, snap);
    ui.add_space(48.0);
}

/// Titles seen to the end a month or more ago: favorites first, then those not
/// seen for longest.
fn watch_again(titles: &[TitleView], now: u64, offline: bool) -> Vec<&TitleView> {
    const LONG_AGO: u64 = 30 * 24 * 3600;
    const MOST: usize = 15;
    let mut seen: Vec<&TitleView> = titles
        .iter()
        .filter(|t| t.total > 0 && t.watched >= t.total && t.last_watched_at > 0)
        .filter(|t| now.saturating_sub(t.last_watched_at) >= LONG_AGO)
        .filter(|t| !offline || t.bytes_on_disk > 0)
        .collect();
    seen.sort_by_key(|t| (!t.favorite, t.last_watched_at));
    seen.truncate(MOST);
    seen
}

fn storage_strip_text(
    used_bytes: u64,
    limit_gb: u32,
    bytes_freed: u64,
    free_space: Option<u64>,
) -> Option<String> {
    if used_bytes == 0 && bytes_freed == 0 && limit_gb == 0 {
        return None;
    }
    let mut parts = Vec::new();
    let used = theme::format_bytes(used_bytes);
    if limit_gb > 0 {
        parts.push(tf(format!(
            "Sajilo is using {used} of your {limit_gb} GB limit"
        )));
    } else {
        parts.push(tf(format!("Sajilo is using {used}")));
    }
    if bytes_freed > 0 {
        parts.push(tf(format!(
            "saved {} by deleting watched episodes",
            theme::format_bytes(bytes_freed)
        )));
    }
    if let Some(free) = free_space {
        parts.push(tf(format!("{} free on disk", theme::format_bytes(free))));
    }
    Some(format!("{}.", parts.join(" · ")))
}

fn storage_strip(ui: &mut Ui, snap: &Snapshot) {
    let used_bytes: u64 =
        snap.titles.iter().map(|t| t.bytes_on_disk).sum::<u64>() + snap.whisper.models_bytes;
    let Some(text) = storage_strip_text(
        used_bytes,
        snap.settings.cache_limit_gb,
        snap.bytes_freed,
        snap.free_space,
    ) else {
        return;
    };
    ui.add_space(16.0);
    indented(ui, |ui| {
        ui.label(
            RichText::new(icons::with_label(Icon::HardDrive, &text))
                .size(12.5)
                .color(theme::muted()),
        );
    });
}

fn startup_skeleton(ui: &mut Ui) {
    indented(ui, |ui| {
        let w = (ui.available_width() - MARGIN).max(240.0);
        let (hero, _) = ui.allocate_exact_size(vec2(w, 200.0), Sense::hover());
        theme::shimmer_rect(ui, hero, 12);
        ui.add_space(26.0);

        let card_w = super::posters::WIDTH;
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a small, positive number of cards"
        )]
        let count = ((w + 18.0) / (card_w + 18.0)).floor().max(2.0) as usize;
        for row in 0..2 {
            let (title_bar, _) = ui.allocate_exact_size(vec2(160.0, 18.0), Sense::hover());
            theme::shimmer_rect_staggered(ui, title_bar, 6, row as f32 * 0.15);
            ui.add_space(12.0);
            theme::skeleton_poster_row(ui, count, 18.0, row);
            ui.add_space(28.0);
        }
    });
}

/// Filtered Series / Movies screen driven by the sidebar navigation.
pub fn show_kind(
    ui: &mut Ui,
    snap: &Snapshot,
    kind: torrent::library::TitleKind,
    actions: &mut Vec<Action>,
) {
    ui.add_space(24.0);
    let offline = snap.settings.offline_mode || snap.auto_offline;
    if !offline {
        let trending: Vec<&torrent::discovery::TitleCard> = snap
            .discover
            .shelves
            .iter()
            .chain(&snap.addon_shelves)
            .flat_map(|(_, cards)| cards.iter())
            .filter(|c| c.kind == kind && !snap.titles.iter().any(|t| t.id == c.id))
            .filter(|c| !snap.not_interested(c))
            .collect();
        spotlight(ui, kind, &trending, actions);
    }
    let heading = match kind {
        torrent::library::TitleKind::Series => t("Your series"),
        torrent::library::TitleKind::Movie => t("Your movies"),
    };
    let mut owned: Vec<&TitleView> = snap
        .titles
        .iter()
        .filter(|t| t.kind == kind && (!offline || t.bytes_on_disk > 0))
        .collect();
    owned.sort_by_key(|t| std::cmp::Reverse(t.last_watched_at.max(t.added_at)));
    poster_row(ui, heading, &owned, actions);

    if !offline {
        let width = super::posters::row_width(ui.available_width(), 20.0);
        for (title, cards) in snap.addon_shelves.iter().chain(&snap.discover.shelves) {
            let matching: Vec<&torrent::discovery::TitleCard> = cards
                .iter()
                .filter(|c| c.kind == kind && !snap.not_interested(c))
                .collect();
            if matching.is_empty() {
                continue;
            }
            widgets::section_header(ui, title, None);
            super::carousel::show(ui, ("kind-row", title), 20.0, width * 0.75, |ui| {
                for card in matching {
                    let response = super::posters::sized(ui, title, card, width);
                    super::detail::card_clicks(ui, &response, card, actions);
                }
            });
            ui.add_space(28.0);
        }
    }
    ui.add_space(48.0);
}

/// How many trending titles the spotlight turns through.
const SPOTLIGHT_COUNT: usize = 5;
/// Seconds each spotlight title stays before the next.
const SPOTLIGHT_SECS: f64 = 9.0;

/// The top of Movies or Series: a wide card for what's trending, its poster
/// melting into the card behind the name, the facts and synopsis, Play and
/// Details, turning to the next of five every few seconds (dots pick one).
fn spotlight(
    ui: &mut Ui,
    kind: torrent::library::TitleKind,
    cards: &[&torrent::discovery::TitleCard],
    actions: &mut Vec<Action>,
) {
    let cards: Vec<&torrent::discovery::TitleCard> = cards
        .iter()
        .copied()
        .filter(|c| c.poster.is_some() && !c.overview.trim().is_empty())
        .take(SPOTLIGHT_COUNT)
        .collect();
    if cards.is_empty() {
        return;
    }
    let width = content_width(ui);
    let height = if width < 720.0 { 300.0 } else { 380.0 };
    let id = ui
        .scope_id()
        .with(("spotlight", kind == torrent::library::TitleKind::Movie));
    let now = ui.input(|i| i.time);
    // (picked index, when it was picked): the pointer resting on the card holds it.
    let (mut index, mut since): (usize, f64) = ui.data(|d| d.get_temp(id)).unwrap_or((0, now));
    let mut card_rect = Rect::NOTHING;
    indented(ui, |ui| {
        let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click());
        card_rect = rect;
        if response.hovered() {
            since = now - (now - since).min(SPOTLIGHT_SECS - 1.0);
        } else if now - since >= SPOTLIGHT_SECS {
            index = (index + 1) % cards.len();
            since = now;
        }
        index %= cards.len();
        let card = cards[index];
        let radius = CARD_RADIUS;
        let painter = ui.painter();
        painter.rect_filled(rect, radius, theme::surface());
        // The poster across the card, faint, cropped from its upper part.
        let (top, bottom) = theme::title_colors(&card.name);
        theme::rounded_gradient(
            ui,
            rect,
            radius,
            top.gamma_multiply(0.5),
            bottom.gamma_multiply(0.5),
        );
        if let Some(url) = &card.poster {
            theme::paint_cover(ui, url, rect, 2.0 / 3.0, radius);
        }
        let surface = theme::surface();
        ui.painter()
            .rect_filled(rect, radius, surface.gamma_multiply(0.55));
        let melt = Rect::from_min_size(rect.min, vec2(rect.width() * 0.7, rect.height()));
        theme::horizontal_gradient(ui, melt, surface, Color32::TRANSPARENT);
        let below = Rect::from_min_max(
            pos2(rect.left(), rect.height().mul_add(-0.35, rect.bottom())),
            rect.max,
        );
        theme::vertical_gradient(ui, below, Color32::TRANSPARENT, surface.gamma_multiply(0.8));
        // The poster itself, sharp, on the right.
        let inset: f32 = 28.0;
        let poster_h = inset.mul_add(-2.0, rect.height());
        let poster = Rect::from_min_size(
            pos2(
                rect.right() - inset - poster_h * 2.0 / 3.0,
                rect.top() + inset,
            ),
            vec2(poster_h * 2.0 / 3.0, poster_h),
        );
        let show_poster = width >= 720.0;
        if show_poster {
            let shadow = egui::Shadow {
                offset: [0, 14],
                blur: 36,
                spread: 0,
                color: Color32::from_black_alpha(120),
            };
            ui.painter().add(shadow.as_shape(poster, 12));
            if let Some(url) = &card.poster {
                theme::paint_cover(ui, url, poster, 2.0 / 3.0, 12);
            }
        }
        ui.painter().rect_stroke(
            rect,
            radius,
            egui::Stroke::new(1.0, theme::border()),
            egui::StrokeKind::Inside,
        );
        let text_right = if show_poster {
            poster.left() - 40.0
        } else {
            rect.right() - 36.0
        };
        let text = Rect::from_min_max(
            rect.min + vec2(40.0, 40.0),
            pos2(text_right, rect.bottom() - 36.0),
        );
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(text)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        child.label(
            RichText::new(tf(format!("TRENDING NOW · {}", index + 1)))
                .size(12.0)
                .family(theme::semibold())
                .extra_letter_spacing(1.2)
                .color(ACCENT),
        );
        child.add_space(10.0);
        child.add(
            Label::new(
                theme::display(
                    &card.name,
                    if width < 720.0 { 28.0 } else { 40.0 },
                    theme::bold(),
                )
                .color(theme::text()),
            )
            .wrap()
            .truncate(),
        );
        child.add_space(8.0);
        let mut facts = Vec::new();
        if let Some(year) = card.year {
            facts.push(year.to_string());
        }
        facts.push(
            match card.kind {
                torrent::library::TitleKind::Movie => t("Movie"),
                torrent::library::TitleKind::Series => t("Series"),
            }
            .to_owned(),
        );
        child.horizontal(|ui| {
            ui.label(
                RichText::new(facts.join("  ·  "))
                    .size(14.0)
                    .color(theme::text_soft()),
            );
            if let Some(rating) = card.rating {
                ui.label(RichText::new("  ·  ").size(14.0).color(theme::muted()));
                ui.label(
                    RichText::new(format!("★ {}.{}", rating / 10, rating % 10))
                        .size(14.0)
                        .family(theme::semibold())
                        .color(theme::warn()),
                );
            }
        });
        child.add_space(14.0);
        let mut job = egui::text::LayoutJob::single_section(
            card.overview.trim().to_owned(),
            egui::TextFormat {
                line_height: Some(22.0),
                ..egui::TextFormat::simple(FontId::proportional(15.0), theme::text_soft())
            },
        );
        job.wrap = egui::text::TextWrapping {
            max_rows: if height < 340.0 { 2 } else { 3 },
            break_anywhere: false,
            ..egui::text::TextWrapping::truncate_at_width(text.width().min(620.0))
        };
        child.label(job);
        // Buttons and dots sit on the card's bottom edge.
        let buttons = Rect::from_min_max(pos2(text.left(), text.bottom() - 44.0), text.max);
        let mut row = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(buttons)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        row.spacing_mut().item_spacing.x = 10.0;
        if theme::primary_button(&mut row, &icons::with_label(Icon::Play, t("Play")))
            .on_hover_text(t("Play the best stream"))
            .clicked()
        {
            actions.push(Action::QuickPlay(Box::new(card.clone())));
        }
        if theme::secondary_button(&mut row, &icons::with_label(Icon::Info, t("Details"))).clicked()
        {
            actions.push(Action::OpenTitle(Box::new(card.clone())));
        }
        if cards.len() > 1 {
            row.add_space(18.0);
            for (i, shown) in cards.iter().enumerate() {
                let on = i == index;
                let (dot, response) =
                    row.allocate_exact_size(vec2(if on { 22.0 } else { 8.0 }, 8.0), Sense::click());
                let response = crate::ui::access::button(response, &shown.name);
                row.painter().rect_filled(
                    dot,
                    dot.height() / 2.0,
                    if on {
                        theme::text()
                    } else if response.hovered() {
                        theme::muted()
                    } else {
                        theme::wash(40)
                    },
                );
                if response
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    index = i;
                    since = now;
                }
            }
        }
        if response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
        {
            actions.push(Action::OpenTitle(Box::new(card.clone())));
        }
    });
    ui.data_mut(|d| d.insert_temp(id, (index, since)));
    if ui.is_rect_visible(card_rect) {
        let left = (SPOTLIGHT_SECS - (now - since)).max(0.1);
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs_f64(left));
    }
    ui.add_space(36.0);
}

fn indented<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.horizontal(|ui| {
        ui.add_space(MARGIN);
        ui.vertical(add).inner
    })
    .inner
}

/// Backdrop image (or generated colours) with fades, used behind the title page banner.
pub fn backdrop(ui: &Ui, show: &ShowView, rect: Rect) {
    let (top, bottom) = theme::title_colors(&show.title);
    if let Some(url) = &show.backdrop_url {
        theme::paint_cover(ui, url, rect, 16.0 / 9.0, 0);
    } else {
        theme::vertical_gradient(
            ui,
            rect,
            top.gamma_multiply(0.7),
            bottom.gamma_multiply(0.5),
        );
        ui.painter().text(
            pos2(rect.right() - MARGIN, rect.center().y),
            egui::Align2::RIGHT_CENTER,
            show.title.to_uppercase(),
            FontId::proportional((rect.height() * 0.3).min(140.0)),
            Color32::from_white_alpha(14),
        );
    }
    let left = Rect::from_min_max(
        rect.min,
        pos2(rect.width().mul_add(0.75, rect.left()), rect.bottom()),
    );
    theme::horizontal_gradient(
        ui,
        left,
        Color32::from_black_alpha(235),
        Color32::TRANSPARENT,
    );
    let fade = Rect::from_min_max(
        pos2(rect.left(), rect.height().mul_add(-0.4, rect.bottom())),
        rect.max,
    );
    theme::vertical_gradient(ui, fade, Color32::TRANSPARENT, theme::bg());
}

/// Display title, details line and description.
pub fn banner_text(ui: &mut Ui, show: &ShowView, overview_lines: usize, title_size: f32) {
    ui.add(Label::new(RichText::new(&show.title).size(title_size).strong()).wrap());
    let meta = theme::meta_line(show);
    if !meta.is_empty() {
        ui.add_space(4.0);
        ui.label(RichText::new(meta).size(15.0).color(theme::text_soft()));
    }
    if !show.overview.is_empty() {
        ui.add_space(10.0);
        let mut job = egui::text::LayoutJob::simple(
            show.overview.clone(),
            FontId::proportional(16.0),
            theme::text_soft(),
            ui.available_width(),
        );
        job.wrap.max_rows = overview_lines;
        ui.add(egui::Label::new(job).show_tooltip_when_elided(false));
    }
}

const CARD_RADIUS: u8 = theme::RADIUS_PANEL;

/// `max` scaled by an animation's 0–1 progress, as an alpha.
pub(super) fn fade(max: f32, t: f32) -> u8 {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to 0..=255"
    )]
    let alpha = (max * t).clamp(0.0, 255.0) as u8;
    alpha
}

/// Width of the page between its margins.
fn content_width(ui: &Ui) -> f32 {
    2.0f32.mul_add(-MARGIN, ui.available_width()).max(280.0)
}

/// How many columns of at least `min` fit in `width` with `gap` between them,
/// and how wide each is: CSS `repeat(auto-fill, minmax(min, 1fr))`.
fn auto_fill(width: f32, min: f32, gap: f32, max: usize) -> (usize, f32) {
    let columns = columns_for(width + gap, min + gap, max);
    #[expect(clippy::cast_precision_loss, reason = "a few columns")]
    let each = gap.mul_add(-(columns as f32 - 1.0), width) / columns as f32;
    (columns, each)
}

/// Left edge of column `i`.
fn column_left(left: f32, i: usize, each: f32, gap: f32) -> f32 {
    #[expect(clippy::cast_precision_loss, reason = "a few columns")]
    let i = i as f32;
    (each + gap).mul_add(i, left)
}

/// One line of text in `font`, cut to `width` with an ellipsis.
pub(super) fn fit(
    ui: &Ui,
    text: &str,
    font: FontId,
    color: Color32,
    width: f32,
) -> Option<std::sync::Arc<egui::Galley>> {
    if text.is_empty() {
        return None;
    }
    let mut job = egui::text::LayoutJob::single_section(
        text.to_owned(),
        egui::TextFormat::simple(font, color),
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(width);
    Some(ui.painter().layout_job(job))
}

/// One line of regular text cut to `width` with an ellipsis.
pub(super) fn truncated(
    ui: &Ui,
    text: &str,
    size: f32,
    color: Color32,
    width: f32,
) -> Option<std::sync::Arc<egui::Galley>> {
    fit(ui, text, FontId::proportional(size), color, width)
}

/// A two-tone heading painted at `at`: bold `top` over semibold `bottom`.
fn paint_two_tone(
    ui: &Ui,
    at: egui::Pos2,
    (top, bottom): (&str, &str),
    size: f32,
    ink: (Color32, Color32),
    width: f32,
) -> f32 {
    let line = size * 1.15;
    // Said as one, since another language may put the words the other way round.
    let both = format!("{top}|{bottom}");
    let (top, bottom) = t(&both).split_once('|').unwrap_or((top, bottom));
    if let Some(g) = fit(ui, top, FontId::new(size, theme::bold()), ink.0, width) {
        ui.painter().galley(at, g, ink.0);
    }
    if let Some(g) = fit(
        ui,
        bottom,
        FontId::new(size, theme::semibold()),
        ink.1,
        width,
    ) {
        ui.painter().galley(at + vec2(0.0, line), g, ink.1);
    }
    line * 2.0
}

/// The numbers that matter, for the top bar beside "Home": new episodes,
/// airing this week, ready offline and free space. A number that is zero and
/// says nothing is left out.
fn bar_numbers(snap: &Snapshot, upcoming: &[UpcomingView], today: i64) -> Vec<(String, String)> {
    let new_episodes = upcoming.iter().filter(|e| e.aired && !e.watched).count();
    let this_week = upcoming
        .iter()
        .filter(|e| (today..today + 7).contains(&e.day))
        .count();
    let ready = snap.titles.iter().filter(|t| t.bytes_on_disk > 0).count();
    let mut items = Vec::new();
    if new_episodes > 0 {
        items.push((new_episodes.to_string(), "new".to_owned()));
    }
    if !upcoming.is_empty() {
        items.push((this_week.to_string(), "airing this week".to_owned()));
    }
    if ready > 0 {
        items.push((ready.to_string(), "offline".to_owned()));
    }
    if let Some(free) = snap.free_space {
        items.push((theme::format_bytes(free), "free".to_owned()));
    }
    items
}

/// The hero: what to continue beside the next episode to air, as one block
/// (stacked on a narrow window).
fn hero(
    ui: &mut Ui,
    going: Option<&TitleView>,
    next: Option<&UpcomingView>,
    upcoming: &[UpcomingView],
    (today, now): (i64, i64),
    actions: &mut Vec<Action>,
) {
    if going.is_none() && next.is_none() {
        return;
    }
    let width = content_width(ui);
    let side_by_side = width >= 900.0;
    let height: f32 = 340.0;
    let both = going.is_some() && next.is_some();
    let r = CARD_RADIUS;
    indented(ui, |ui| {
        let total = if both && !side_by_side {
            height.mul_add(2.0, 24.0)
        } else {
            height
        };
        let (rect, _) = ui.allocate_exact_size(vec2(width, total), Sense::hover());
        let all = egui::CornerRadius::same(r);
        // Two shows, two cards: a gap between them so they never read as one
        // banner.
        let gap = 24.0;
        let (left, right) = match (going.is_some(), next.is_some(), side_by_side) {
            (true, true, true) => {
                let split = ((width - gap) * 0.6).round();
                (
                    Some((Rect::from_min_size(rect.min, vec2(split, height)), all)),
                    Some((
                        Rect::from_min_max(pos2(rect.left() + split + gap, rect.top()), rect.max),
                        all,
                    )),
                )
            }
            (true, true, false) => (
                Some((Rect::from_min_size(rect.min, vec2(width, height)), all)),
                Some((
                    Rect::from_min_size(
                        pos2(rect.left(), rect.top() + height + gap),
                        vec2(width, height),
                    ),
                    all,
                )),
            ),
            (true, false, _) => (Some((rect, all)), None),
            _ => (
                None,
                Some((
                    Rect::from_min_size(rect.min, vec2(width.min(480.0), height)),
                    all,
                )),
            ),
        };
        if let (Some(title), Some((area, corners))) = (going, left) {
            continue_card(ui, title, area, corners, actions);
        }
        if let (Some(episode), Some((area, corners))) = (next, right) {
            next_card(ui, episode, upcoming, area, corners, (today, now), actions);
        }
    });
    ui.add_space(40.0);
}

/// The Continue half: heading, then the show, episode, how far, and the
/// buttons at the bottom, with the episode's still on the right.
fn continue_card(
    ui: &mut Ui,
    title: &TitleView,
    rect: Rect,
    corners: egui::CornerRadius,
    actions: &mut Vec<Action>,
) {
    let Some(next) = &title.up_next else {
        return;
    };
    ui.painter().rect_filled(rect, corners, theme::surface());
    let inner = rect.shrink(32.0);
    // The still only when the text and buttons keep room beside it.
    let text_right = if inner.width() >= 640.0 {
        // Full bleed: the still runs to the card's top, bottom and right edges,
        // its corners following the card's there, and melts into the card on
        // its left instead of sitting in a framed box.
        let still_w = (rect.width() * 0.48).min(620.0);
        let still = Rect::from_min_max(pos2(rect.right() - still_w, rect.top()), rect.max);
        let still_radius = corners.ne.max(corners.se);
        let (top, bottom) = theme::title_colors(&title.name);
        theme::cover_or_colors(
            ui,
            next.still_url
                .as_ref()
                .or(title.backdrop_url.as_ref())
                .map(String::as_str),
            still,
            16.0 / 9.0,
            still_radius,
            (top, bottom),
        );
        let melt = Rect::from_min_size(still.min, vec2(still_w * 0.45, still.height()));
        theme::horizontal_gradient(ui, melt, theme::surface(), Color32::TRANSPARENT);
        // The still's soft edge reaches a pixel to its left, and showed as a line.
        ui.painter().rect_filled(
            Rect::from_x_y_ranges(still.left() - 1.0..=still.left() + 1.0, still.y_range()),
            0,
            theme::surface(),
        );
        still.left() + 8.0
    } else {
        inner.right()
    };
    let text = Rect::from_min_max(inner.min, pos2(text_right, inner.bottom()));
    let soft = (theme::text(), theme::muted());
    paint_two_tone(
        ui,
        text.min,
        ("Continue", "watching"),
        22.0,
        soft,
        text.width(),
    );

    // From the bottom up: buttons, time left, line, episode, name.
    let buttons = Rect::from_min_max(pos2(text.left(), text.bottom() - 52.0), text.max);
    let time_y = buttons.top() - 20.0 - 16.0;
    let line = Rect::from_min_size(
        pos2(text.left(), time_y - 20.0),
        vec2(text.width().min(360.0), 14.0),
    );
    let episode_y = line.top() - 10.0 - 19.0;
    let name_font = FontId::new(34.0, theme::bold());
    let mut job = egui::text::LayoutJob::single_section(
        title.name.clone(),
        egui::TextFormat {
            font_id: name_font,
            color: theme::text(),
            extra_letter_spacing: -1.0,
            line_height: Some(37.0),
            ..Default::default()
        },
    );
    job.wrap.max_width = text.width();
    job.wrap.max_rows = 2;
    let name = ui.painter().layout_job(job);
    let name_y = episode_y - 8.0 - name.size().y;
    ui.painter()
        .galley(pos2(text.left(), name_y), name, theme::text());
    let episode = continue_episode(next);
    if let Some(g) = fit(
        ui,
        &episode,
        FontId::proportional(15.0),
        theme::text_soft(),
        text.width(),
    ) {
        ui.painter()
            .galley(pos2(text.left(), episode_y), g, theme::text_soft());
    }
    theme::dot_line(ui, line, resume_fraction(next), theme::text());
    let time = continue_time(next);
    if !time.is_empty() {
        theme::play_mark(
            ui.painter(),
            pos2(text.left(), time_y),
            13.0,
            theme::muted(),
        );
        ui.painter().text(
            pos2(text.left() + theme::play_room(13.0), time_y),
            egui::Align2::LEFT_TOP,
            t(&time),
            FontId::proportional(13.0),
            theme::muted(),
        );
    }
    let mut row = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(buttons)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    row.spacing_mut().item_spacing.x = 8.0;
    let label = format!("▶  {}", t(if next.resume { "Resume" } else { "Play" }));
    if theme::Btn::new(&label, theme::Kind::Primary)
        .size(theme::Size::Hero)
        .min_width(140.0)
        .show(&mut row)
        .clicked()
    {
        actions.push(Action::ResumeTitle(title.id.clone()));
    }
    if row
        .add(
            egui::Button::new(
                RichText::new(t(more_label(title.kind)))
                    .size(15.0)
                    .family(theme::semibold())
                    .color(theme::text()),
            )
            .fill(theme::sunken())
            .stroke(egui::Stroke::NONE)
            .corner_radius(theme::RADIUS_MD)
            .min_size(vec2(0.0, 52.0)),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
    {
        actions.push(Action::OpenLibraryTitle(title.id.clone()));
    }
    if row
        .add(
            egui::Button::new(
                RichText::new(icons::icon(Icon::X))
                    .size(18.0)
                    .color(theme::muted()),
            )
            .fill(theme::sunken())
            .stroke(egui::Stroke::NONE)
            .corner_radius(theme::RADIUS_MD)
            .min_size(vec2(52.0, 52.0)),
        )
        .on_hover_text(t(
            "Remove from Continue watching (comes back when you play it)",
        ))
        .pipe_name("Remove from Continue watching")
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
    {
        actions.push(hide_from_continue(title));
    }
}

/// The red half: the next episode to air, a countdown, and this week's days.
fn next_card(
    ui: &mut Ui,
    episode: &UpcomingView,
    upcoming: &[UpcomingView],
    rect: Rect,
    corners: egui::CornerRadius,
    (today, now): (i64, i64),
    actions: &mut Vec<Action>,
) {
    let white = Color32::WHITE;
    let soft = Color32::from_white_alpha(178);
    let response = ui
        .interact(
            rect,
            ui.scope_id().with(("next-air", &episode.key)),
            Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(t("Open this episode"));
    let response = crate::ui::access::button(response, t("Open this episode"));
    let lift = ui
        .ctx()
        .animate_bool_with_time(response.id, response.hovered(), 0.12);
    ui.painter().rect_filled(rect, corners, ACCENT);
    if lift > 0.0 {
        ui.painter()
            .rect_filled(rect, corners, Color32::from_white_alpha(fade(14.0, lift)));
    }
    // Keep the countdown honest.
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_secs(30));
    if response.clicked() {
        actions.push(Action::OpenEpisode {
            title: episode.title_id.clone(),
            key: episode.key.clone(),
        });
    }
    let inner = rect.shrink(32.0);
    paint_two_tone(
        ui,
        inner.min,
        ("Next", "to air"),
        22.0,
        (white, soft),
        inner.width() - 60.0,
    );
    let cal = Rect::from_min_size(pos2(inner.right() - 52.0, inner.top()), vec2(52.0, 52.0));
    if ui
        .put(
            cal,
            egui::Button::new(
                RichText::new(icons::icon(Icon::Calendar))
                    .size(18.0)
                    .color(white),
            )
            .fill(Color32::from_white_alpha(41))
            .stroke(egui::Stroke::NONE)
            .corner_radius(theme::RADIUS_MD),
        )
        .on_hover_text(t("Open the calendar"))
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
    {
        actions.push(Action::Go(super::Screen::Calendar));
    }

    let big = episode
        .airstamp
        .map_or_else(|| episode.when.clone(), |stamp| countdown(stamp - now));
    let mut job = egui::text::LayoutJob::single_section(
        big,
        egui::TextFormat {
            font_id: FontId::new(64.0, theme::semibold()),
            color: white,
            extra_letter_spacing: -2.5,
            ..Default::default()
        },
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(inner.width());
    let big = ui.painter().layout_job(job);
    let big_top = inner.top() + 52.0 + 18.0;
    let big_h = big.size().y;
    ui.painter().galley(pos2(inner.left(), big_top), big, white);

    let mut y = big_top + big_h + 14.0;
    if let Some(g) = fit(
        ui,
        &episode.title,
        FontId::new(15.0, theme::bold()),
        white,
        inner.width(),
    ) {
        ui.painter().galley(pos2(inner.left(), y), g, white);
    }
    y += 21.0;
    let mut line = episode_code(&episode.label);
    if let Some(name) = &episode.name {
        line = format!("{line}  {name}");
    }
    let when = episode
        .time
        .as_ref()
        .map_or_else(|| episode.when.clone(), |t| format!("{} {t}", episode.when));
    line = format!("{line} · {when}");
    if let Some(g) = fit(ui, &line, FontId::proportional(15.0), soft, inner.width()) {
        ui.painter().galley(pos2(inner.left(), y), g, soft);
    }

    // This week, today first, a dot under days something airs.
    let strip = Rect::from_min_max(pos2(inner.left(), inner.bottom() - 66.0), inner.max);
    let painter = ui.painter();
    painter.rect_filled(strip, theme::RADIUS_LG, Color32::from_white_alpha(36));
    let cell = (strip.width() - 12.0) / 7.0;
    for i in 0..7 {
        let day = today + i;
        #[expect(clippy::cast_precision_loss, reason = "0..7")]
        let x = cell.mul_add(i as f32 + 0.5, strip.left() + 6.0);
        painter.text(
            pos2(x, strip.top() + 15.0),
            egui::Align2::CENTER_CENTER,
            weekday_letter(day),
            FontId::proportional(11.0),
            Color32::from_white_alpha(166),
        );
        let center = pos2(x, strip.top() + 36.0);
        let is_today = i == 0;
        if is_today {
            painter.circle_filled(center, 13.0, white);
        }
        painter.text(
            center,
            egui::Align2::CENTER_CENTER,
            torrent::calendar::ymd(day).2.to_string(),
            FontId::new(
                14.0,
                if is_today {
                    theme::bold()
                } else {
                    theme::medium()
                },
            ),
            if is_today { ACCENT } else { white },
        );
        if upcoming.iter().any(|e| e.day == day) {
            painter.circle_filled(pos2(x, strip.top() + 56.0), 2.0, white);
        }
    }
}

/// How many cards of at least `min` fit in `width`, from 1 to `max`.
pub(super) fn columns_for(width: f32, min: f32, max: usize) -> usize {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a small positive count"
    )]
    let fit = (width / min).floor().max(1.0) as usize;
    fit.min(max)
}

/// Each show's first episode not yet watched, in calendar order, with how
/// many more of its episodes follow in the window.
fn per_show(upcoming: &[UpcomingView]) -> Vec<(&UpcomingView, usize)> {
    let mut shows: Vec<(&UpcomingView, usize)> = Vec::new();
    for episode in upcoming.iter().filter(|e| !e.watched) {
        if let Some(entry) = shows
            .iter_mut()
            .find(|(e, _)| e.title_id == episode.title_id)
        {
            entry.1 += 1;
        } else {
            shows.push((episode, 0));
        }
    }
    shows
}

/// The soonest episode that hasn't aired yet.
pub(super) fn next_to_air(upcoming: &[UpcomingView], now: i64) -> Option<&UpcomingView> {
    upcoming
        .iter()
        .filter(|e| !e.aired && e.airstamp.is_none_or(|stamp| stamp > now))
        .min_by_key(|e| (e.day, e.airstamp.unwrap_or(i64::MAX)))
}

/// Time until something airs: `2h 14m`, `3d 4h`, `45m`.
pub(super) fn countdown(secs: i64) -> String {
    if secs <= 0 {
        return t("Now").to_owned();
    }
    let minutes = (secs + 59) / 60;
    let hours = minutes / 60;
    let days = hours / 24;
    if days > 0 {
        format!("{days}d {}h", hours % 24)
    } else if hours > 0 {
        format!("{hours}h {}m", minutes % 60)
    } else {
        format!("{minutes}m")
    }
}

/// `S`, `M`, `T`… for a day counted from 1970-01-01, a Thursday.
fn weekday_letter(day: i64) -> &'static str {
    ["S", "M", "T", "W", "T", "F", "S"][usize::try_from((day + 4).rem_euclid(7)).unwrap_or(0)]
}

pub(super) fn hide_from_continue(title: &TitleView) -> Action {
    Action::Send(torrent::controller::Command::HideFromContinue(
        title.id.clone(),
    ))
}

/// How far into the video it stopped, 0–1.
fn resume_fraction(next: &torrent::controller::VideoRef) -> f32 {
    if next.duration_secs <= 0.0 {
        return 0.0;
    }
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a 0–1 fraction for display"
    )]
    let f = (next.position_secs / next.duration_secs).clamp(0.0, 1.0) as f32;
    f
}

/// "S6 E13 · Teeth, Nose, Teeth"; empty for a film.
pub(super) fn continue_episode(next: &torrent::controller::VideoRef) -> String {
    let code = episode_code(&next.label);
    match (code.is_empty(), next.name.as_deref()) {
        (true, _) => String::new(),
        (false, Some(name)) if !name.is_empty() => format!("{code}  ·  {name}"),
        (false, _) => code,
    }
}

/// The button beside Resume: a series has episodes to pick from, a movie a page.
const fn more_label(kind: torrent::library::TitleKind) -> &'static str {
    match kind {
        torrent::library::TitleKind::Series => "Episodes",
        torrent::library::TitleKind::Movie => "Details",
    }
}

/// "32 min left" part-way through; the length of a next episode; else empty.
fn continue_time(next: &torrent::controller::VideoRef) -> String {
    if next.duration_secs <= 0.0 {
        return String::new();
    }
    if next.resume && next.position_secs > 0.0 {
        tf(format!(
            "{} left",
            super::player_view::format_minutes(next.duration_secs - next.position_secs)
        ))
    } else {
        super::player_view::format_minutes(next.duration_secs)
    }
}

/// `S06E13` as "S6 E13"; anything else as it is.
pub(super) fn episode_code(label: &str) -> String {
    let parse = || -> Option<String> {
        let rest = label.strip_prefix('S')?;
        let (season, episode) = rest.split_once('E')?;
        let season: u32 = season.parse().ok()?;
        let episode: u32 = episode.parse().ok()?;
        Some(format!("S{season} E{episode}"))
    };
    parse().unwrap_or_else(|| label.to_owned())
}

/// A row of posters.
fn poster_row(ui: &mut Ui, heading: &str, titles: &[&TitleView], actions: &mut Vec<Action>) {
    if titles.is_empty() {
        return;
    }
    widgets::section_header(ui, heading, None);
    let width = super::posters::row_width(ui.available_width(), 20.0);
    super::carousel::show(ui, heading, 20.0, width * 0.75, |ui| {
        for title in titles {
            let card = super::library::card_of(title);
            let response = super::posters::sized(ui, heading, &card, width);
            progress_under(ui, title, response.rect);
            response.context_menu(|ui| super::library::menu(ui, title, actions));
            if response.clicked() {
                // Resume where it left off; else open it.
                actions.push(if title.up_next.is_some() {
                    Action::ResumeTitle(title.id.clone())
                } else {
                    Action::OpenLibraryTitle(title.id.clone())
                });
            }
        }
    });
    ui.add_space(28.0);
}

/// A thin crimson bar under a poster: how far into the episode or film, else how
/// much of the series is watched.
fn progress_under(ui: &Ui, title: &TitleView, card: Rect) {
    let fraction = match &title.up_next {
        Some(next) if next.resume && next.duration_secs > 0.0 => {
            #[expect(
                clippy::cast_possible_truncation,
                reason = "a 0–1 fraction for display"
            )]
            let f = (next.position_secs / next.duration_secs).clamp(0.0, 1.0) as f32;
            f
        }
        _ if title.total > 0 => {
            #[expect(clippy::cast_precision_loss, reason = "episode counts")]
            let f = title.watched as f32 / title.total as f32;
            f
        }
        _ => 0.0,
    };
    if fraction <= 0.0 {
        return;
    }
    let image_bottom = card.width().mul_add(1.5, card.top());
    let line = Rect::from_min_max(
        pos2(card.left(), image_bottom + 3.0),
        pos2(card.right(), image_bottom + 6.0),
    );
    theme::progress_line(ui, line, fraction, ACCENT);
}

#[cfg(test)]
mod tests {
    use super::panels::badge_for;
    use super::*;
    use torrent::controller::VideoRef;

    #[test]
    fn storage_strip_formats_cleanly() {
        assert_eq!(storage_strip_text(0, 0, 0, None), None);
        let text = storage_strip_text(12_400_000_000, 30, 41_000_000_000, Some(210_000_000_000));
        assert!(text.as_deref().is_some_and(|s| s.contains("30 GB limit")
            && s.contains("by deleting watched episodes")
            && s.contains("free on disk")));
    }

    #[test]
    fn says_which_episode_and_how_long() {
        let mut next = VideoRef {
            label: "S06E13".to_owned(),
            name: Some("Teeth, Nose, Teeth".to_owned()),
            position_secs: 600.0,
            duration_secs: 2640.0,
            resume: true,
            ..VideoRef::default()
        };
        assert_eq!(continue_episode(&next), "S6 E13  ·  Teeth, Nose, Teeth");
        assert_eq!(continue_time(&next), "34 min left");
        next.resume = false;
        next.position_secs = 0.0;
        assert_eq!(continue_time(&next), "44 min");
        next.name = None;
        assert_eq!(continue_episode(&next), "S6 E13");
        // A film has no episode line.
        next.label = String::new();
        assert_eq!(continue_episode(&next), "");
        assert_eq!(episode_code("Special"), "Special");
    }

    fn episode(title_id: &str, day: i64, airstamp: Option<i64>) -> UpcomingView {
        UpcomingView {
            title_id: title_id.to_owned(),
            label: "S02E05".to_owned(),
            day,
            when: "Fri 12 Dec".to_owned(),
            airstamp,
            ..UpcomingView::default()
        }
    }

    #[test]
    fn one_card_per_show_counting_the_rest() {
        let mut watched = episode("a", 0, None);
        watched.watched = true;
        let list = vec![
            watched,
            episode("a", 1, None),
            episode("b", 1, None),
            episode("a", 2, None),
        ];
        let shows = per_show(&list);
        assert_eq!(shows.len(), 2);
        assert_eq!(
            (shows[0].0.title_id.as_str(), shows[0].0.day, shows[0].1),
            ("a", 1, 1)
        );
        assert_eq!((shows[1].0.title_id.as_str(), shows[1].1), ("b", 0));
    }

    #[test]
    fn next_to_air_skips_what_already_aired() {
        let mut aired = episode("a", 0, Some(50));
        aired.aired = true;
        let list = vec![
            aired,
            episode("b", 0, Some(90)),
            episode("c", 0, Some(200)),
            episode("d", 1, None),
        ];
        assert_eq!(
            next_to_air(&list, 100).map(|e| e.title_id.as_str()),
            Some("c")
        );
        assert_eq!(
            next_to_air(&list, 300).map(|e| e.title_id.as_str()),
            Some("d")
        );
        assert!(next_to_air(&[], 0).is_none());
    }

    #[test]
    fn countdown_reads_naturally() {
        assert_eq!(countdown(0), "Now");
        assert_eq!(countdown(-5), "Now");
        assert_eq!(countdown(45 * 60), "45m");
        assert_eq!(countdown(30), "1m");
        assert_eq!(countdown(2 * 3600 + 14 * 60), "2h 14m");
        assert_eq!(countdown(3 * 86_400 + 4 * 3600), "3d 4h");
    }

    #[test]
    fn weekdays_line_up() {
        assert_eq!(weekday_letter(0), "T"); // 1970-01-01, a Thursday
        assert_eq!(weekday_letter(3), "S"); // Sunday
        assert_eq!(weekday_letter(4), "M");
        assert_eq!(weekday_letter(-1), "W");
    }

    #[test]
    fn badges_and_columns() {
        let mut out = episode("a", 0, None);
        out.aired = true;
        assert_eq!(badge_for(&out), ("Out now".to_owned(), true));
        out.have = true;
        assert_eq!(badge_for(&out).0, "Ready");
        let mut premiere = episode("a", 3, None);
        premiere.label = "S03E01".to_owned();
        assert_eq!(badge_for(&premiere).0, "New season");
        assert_eq!(badge_for(&episode("a", 3, None)).0, "Fri 12 Dec");
        assert_eq!(columns_for(100.0, 300.0, 3), 1);
        assert_eq!(columns_for(700.0, 300.0, 3), 2);
        assert_eq!(columns_for(5000.0, 300.0, 3), 3);
    }
}
