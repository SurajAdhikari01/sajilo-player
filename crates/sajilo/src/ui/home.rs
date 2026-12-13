//! Home screen: the numbers that matter, a Continue card beside the next
//! episode to air, Up next, one card per followed show, the watchlist, then
//! rows to browse from TMDB and your add-ons.

use eframe::egui::{self, Color32, FontId, Label, Rect, RichText, Sense, Ui, pos2, vec2};
use torrent::controller::{ShowView, Snapshot, TitleView, UpcomingView};

use super::Action;
use super::icons::{self, Icon};
use super::theme::{self, ACCENT, MARGIN};
use super::widgets;

pub fn show(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    let offline = snap.settings.offline_mode || snap.auto_offline;
    if offline {
        indented(ui, |ui| {
            ui.add_space(16.0);
            egui::Frame::new()
                .fill(theme::surface())
                .corner_radius(10.0)
                .inner_margin(vec2(14.0, 10.0))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(icons::with_label(
                            Icon::HardDrive,
                            if snap.settings.offline_mode {
                                "Offline Mode — showing titles ready on this device."
                            } else {
                                "No internet connection detected — showing titles ready offline."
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

    stats(ui, snap, upcoming, today);
    ui.add_space(28.0);
    hero(
        ui,
        going.first().copied(),
        next_to_air(upcoming, now),
        upcoming,
        (today, now),
        actions,
    );
    up_next(ui, going.get(1..).unwrap_or_default(), actions);
    coming_up(ui, upcoming, actions);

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
    poster_row(ui, "Your watchlist", &watchlist, actions);

    for name in &snap.adding {
        indented(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(RichText::new(format!("Adding {name}…")).color(theme::muted()));
            });
        });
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
        parts.push(format!(
            "Sajilo is using {used} of your {limit_gb} GB limit"
        ));
    } else {
        parts.push(format!("Sajilo is using {used}"));
    }
    if bytes_freed > 0 {
        parts.push(format!(
            "saved {} by deleting watched episodes",
            theme::format_bytes(bytes_freed)
        ));
    }
    if let Some(free) = free_space {
        parts.push(format!("{} free on disk", theme::format_bytes(free)));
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
    ui.add_space(20.0);
    let offline = snap.settings.offline_mode || snap.auto_offline;
    let heading = match kind {
        torrent::library::TitleKind::Series => "In your library · Series",
        torrent::library::TitleKind::Movie => "In your library · Movies",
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
            let matching: Vec<&torrent::discovery::TitleCard> =
                cards.iter().filter(|c| c.kind == kind).collect();
            if matching.is_empty() {
                continue;
            }
            widgets::section_header(ui, title, None);
            super::carousel::show(ui, ("kind-row", title), 20.0, width * 0.75, |ui| {
                for card in matching {
                    if super::posters::sized(ui, title, card, width).clicked() {
                        actions.push(Action::OpenTitle(Box::new(card.clone())));
                    }
                }
            });
            ui.add_space(28.0);
        }
    }
    ui.add_space(48.0);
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

/// Corner radius of Home's cards: nearly square, as in the design.
const CARD_RADIUS: u8 = 6;
/// `max` scaled by an animation's 0–1 progress, as an alpha.
fn fade(max: f32, t: f32) -> u8 {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to 0..=255"
    )]
    let alpha = (max * t).clamp(0.0, 255.0) as u8;
    alpha
}

/// Space between the two hero cards.
const HERO_GAP: f32 = 16.0;

/// Width of the page between its margins.
fn content_width(ui: &Ui) -> f32 {
    2.0f32.mul_add(-MARGIN, ui.available_width()).max(280.0)
}

/// The numbers that matter, big: new episodes, airing this week, ready
/// offline and free space. A number that is zero and says nothing is left out.
fn stats(ui: &mut Ui, snap: &Snapshot, upcoming: &[UpcomingView], today: i64) {
    let new_episodes = upcoming.iter().filter(|e| e.aired && !e.watched).count();
    let this_week = upcoming
        .iter()
        .filter(|e| (today..today + 7).contains(&e.day))
        .count();
    let ready = snap.titles.iter().filter(|t| t.bytes_on_disk > 0).count();
    let mut items: Vec<(&str, &str, String)> = Vec::new();
    if new_episodes > 0 {
        items.push(("New", "episodes", new_episodes.to_string()));
    }
    if !upcoming.is_empty() {
        items.push(("Airing", "this week", this_week.to_string()));
    }
    if ready > 0 {
        items.push(("Ready", "offline", ready.to_string()));
    }
    if let Some(free) = snap.free_space {
        items.push(("Free", "space", theme::format_bytes(free)));
    }
    if items.is_empty() {
        return;
    }
    indented(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 52.0;
            for (top, bottom, number) in &items {
                ui.vertical(|ui| {
                    theme::two_tone(ui, top, bottom, 14.0);
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new(number)
                            .size(44.0)
                            .color(theme::text())
                            .strong(),
                    );
                });
            }
        });
    });
}

/// The two big cards: what to continue, and the next episode to air.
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
    let height = 320.0;
    indented(ui, |ui| {
        let (rect, _) = ui.allocate_exact_size(
            vec2(
                width,
                if side_by_side || going.is_none() || next.is_none() {
                    height
                } else {
                    height.mul_add(2.0, HERO_GAP)
                },
            ),
            Sense::hover(),
        );
        let (left, right) = match (going.is_some(), next.is_some(), side_by_side) {
            (true, true, true) => {
                let split = (width * 0.62).round();
                (
                    Some(Rect::from_min_size(rect.min, vec2(split, height))),
                    Some(Rect::from_min_max(
                        pos2(rect.left() + split + HERO_GAP, rect.top()),
                        rect.max,
                    )),
                )
            }
            (true, true, false) => (
                Some(Rect::from_min_size(rect.min, vec2(width, height))),
                Some(Rect::from_min_size(
                    pos2(rect.left(), rect.top() + height + HERO_GAP),
                    vec2(width, height),
                )),
            ),
            (true, false, _) => (Some(rect), None),
            _ => (
                None,
                Some(Rect::from_min_size(
                    rect.min,
                    vec2(width.min(460.0), height),
                )),
            ),
        };
        if let (Some(title), Some(area)) = (going, left) {
            continue_card(ui, title, area, actions);
        }
        if let (Some(episode), Some(area)) = (next, right) {
            next_card(ui, episode, upcoming, area, (today, now), actions);
        }
    });
    ui.add_space(36.0);
}

/// The big Continue card: heading, show, episode, how far, and the buttons,
/// with the episode's still on the right.
fn continue_card(ui: &mut Ui, title: &TitleView, rect: Rect, actions: &mut Vec<Action>) {
    let Some(next) = &title.up_next else {
        return;
    };
    let painter = ui.painter();
    painter.rect_filled(rect, CARD_RADIUS, theme::surface());
    let inner = rect.shrink(28.0);
    // The still only when the text and buttons keep room beside it.
    let text_right = if inner.width() >= 680.0 {
        let still_w = (inner.width() * 0.42).min(420.0);
        let still = Rect::from_min_max(pos2(inner.right() - still_w, inner.top()), inner.max);
        let (top, bottom) = theme::title_colors(&title.name);
        painter.rect_filled(still, 4, bottom);
        match next.still_url.as_ref().or(title.backdrop_url.as_ref()) {
            Some(url) => theme::paint_cover(ui, url, still, 16.0 / 9.0, 4),
            None => theme::vertical_gradient(ui, still.shrink(4.0), top, bottom),
        }
        let still_click = ui
            .interact(
                still,
                ui.scope_id().with(("hero-still", &title.id)),
                Sense::click(),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(if next.resume { "Resume" } else { "Play" });
        let hover = ui
            .ctx()
            .animate_bool_with_time(still_click.id, still_click.hovered(), 0.12);
        if hover > 0.0 {
            let painter = ui.painter();
            painter.rect_filled(still, 4, Color32::from_black_alpha(fade(90.0, hover)));
            painter.circle_filled(
                still.center(),
                30.0,
                Color32::from_white_alpha(fade(235.0, hover)),
            );
            painter.text(
                still.center() + vec2(2.0, 0.0),
                egui::Align2::CENTER_CENTER,
                "▶",
                FontId::proportional(22.0),
                Color32::from_black_alpha(fade(220.0, hover)),
            );
        }
        if still_click.clicked() {
            actions.push(Action::ResumeTitle(title.id.clone()));
        }
        still.left() - 28.0
    } else {
        inner.right()
    };

    let text = Rect::from_min_max(inner.min, pos2(text_right, inner.bottom()));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(text));
    let ui = &mut child;
    ui.vertical(|ui| theme::two_tone(ui, "Continue", "watching", 20.0));
    // The buttons sit at the bottom; the show and episode just above.
    let buttons_h = 52.0;
    let block_h = 138.0; // two title lines of 30, episode, line, time, gap
    let gap = (text.bottom() - buttons_h - ui.cursor().top() - block_h).max(8.0);
    ui.add_space(gap);
    let mut job = egui::text::LayoutJob::single_section(
        title.name.clone(),
        egui::TextFormat::simple(FontId::proportional(30.0), theme::text()),
    );
    job.wrap.max_width = text.width();
    job.wrap.max_rows = 2;
    ui.add(Label::new(job));
    let episode = continue_episode(next);
    if !episode.is_empty() {
        ui.add(Label::new(RichText::new(episode).size(15.0).color(theme::text_soft())).truncate());
    }
    ui.add_space(6.0);
    let line_w = text.width().min(360.0);
    let (line, _) = ui.allocate_exact_size(vec2(line_w, 14.0), Sense::hover());
    theme::dot_line(ui, line, resume_fraction(next), theme::text());
    let time = continue_time(next);
    if !time.is_empty() {
        ui.label(
            RichText::new(format!("▸ {time}"))
                .size(12.5)
                .color(theme::muted()),
        );
    }
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let label = if next.resume {
            "▶  Resume"
        } else {
            "▶  Play"
        };
        if theme::Btn::new(label, theme::Kind::Primary)
            .size(theme::Size::Hero)
            .min_width(150.0)
            .show(ui)
            .clicked()
        {
            actions.push(Action::ResumeTitle(title.id.clone()));
        }
        if theme::Btn::new("Episodes", theme::Kind::Secondary)
            .size(theme::Size::Hero)
            .show(ui)
            .clicked()
        {
            actions.push(Action::OpenLibraryTitle(title.id.clone()));
        }
        let close = ui
            .add(
                egui::Button::new(
                    RichText::new(icons::icon(Icon::X))
                        .size(18.0)
                        .color(theme::text_soft()),
                )
                .fill(theme::wash(14))
                .stroke(egui::Stroke::NONE)
                .corner_radius(12)
                .min_size(vec2(52.0, 52.0)),
            )
            .on_hover_text("Remove from Continue watching (comes back when you play it)")
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if close.clicked() {
            actions.push(hide_from_continue(title));
        }
    });
}

/// The red card: the next episode to air, a countdown, and this week's days.
fn next_card(
    ui: &mut Ui,
    episode: &UpcomingView,
    upcoming: &[UpcomingView],
    rect: Rect,
    (today, now): (i64, i64),
    actions: &mut Vec<Action>,
) {
    let white = Color32::WHITE;
    let soft = Color32::from_white_alpha(170);
    ui.painter().rect_filled(rect, CARD_RADIUS, ACCENT);
    let inner = rect.shrink(28.0);
    let response = ui
        .interact(
            rect,
            ui.scope_id().with(("next-air", &episode.key)),
            Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let lift = ui
        .ctx()
        .animate_bool_with_time(response.id, response.hovered(), 0.12);
    if lift > 0.0 {
        ui.painter().rect_filled(
            rect,
            CARD_RADIUS,
            Color32::from_white_alpha(fade(18.0, lift)),
        );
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
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner));
    let ui = &mut child;
    ui.horizontal(|ui| {
        ui.vertical(|ui| theme::two_tone_in(ui, "Next", "to air", 20.0, white, soft));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
            if ui
                .add(
                    egui::Button::new(
                        RichText::new(icons::icon(Icon::Calendar))
                            .size(18.0)
                            .color(white),
                    )
                    .fill(Color32::from_white_alpha(40))
                    .stroke(egui::Stroke::NONE)
                    .corner_radius(12)
                    .min_size(vec2(48.0, 48.0)),
                )
                .on_hover_text("Open the calendar")
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                actions.push(Action::Go(super::Screen::Calendar));
            }
        });
    });
    ui.add_space(8.0);
    let big = episode
        .airstamp
        .map_or_else(|| episode.when.clone(), |stamp| countdown(stamp - now));
    ui.label(RichText::new(big).size(52.0).strong().color(white));
    ui.add_space(6.0);
    ui.add(
        Label::new(
            RichText::new(&episode.title)
                .size(15.0)
                .strong()
                .color(white),
        )
        .truncate(),
    );
    let mut line = episode_code(&episode.label);
    if let Some(name) = &episode.name {
        line = format!("{line}  ·  {name}");
    }
    let when = episode
        .time
        .as_ref()
        .map_or_else(|| episode.when.clone(), |t| format!("{} {t}", episode.when));
    ui.add(Label::new(RichText::new(line).size(13.5).color(soft)).truncate());
    ui.add(Label::new(RichText::new(when).size(13.5).color(soft)).truncate());

    // This week, today first, a dot under days something airs.
    let strip = Rect::from_min_max(pos2(inner.left(), inner.bottom() - 64.0), inner.max);
    let painter = ui.painter();
    painter.rect_filled(strip, 10, Color32::from_white_alpha(36));
    let cell = strip.width() / 7.0;
    for i in 0..7 {
        let day = today + i;
        #[expect(clippy::cast_precision_loss, reason = "0..7")]
        let x = cell.mul_add(i as f32 + 0.5, strip.left());
        painter.text(
            pos2(x, strip.top() + 13.0),
            egui::Align2::CENTER_CENTER,
            weekday_letter(day),
            FontId::proportional(11.0),
            soft,
        );
        let center = pos2(x, strip.top() + 34.0);
        let is_today = i == 0;
        if is_today {
            painter.circle_filled(center, 13.0, white);
        }
        painter.text(
            center,
            egui::Align2::CENTER_CENTER,
            torrent::calendar::ymd(day).2.to_string(),
            FontId::proportional(14.0),
            if is_today { ACCENT } else { white },
        );
        if upcoming.iter().any(|e| e.day == day) {
            painter.circle_filled(pos2(x, strip.top() + 54.0), 2.0, white);
        }
    }
}

/// The rest of Continue watching as a soft panel of rows, up to six.
fn up_next(ui: &mut Ui, titles: &[&TitleView], actions: &mut Vec<Action>) {
    if titles.is_empty() {
        return;
    }
    let titles = &titles[..titles.len().min(6)];
    let width = content_width(ui);
    let columns = columns_for(width - 56.0, 300.0, 3);
    let rows = titles.len().div_ceil(columns);
    #[expect(clippy::cast_precision_loss, reason = "a few rows")]
    let height = (rows as f32).mul_add(78.0, 28.0f32.mul_add(2.0, 50.0));
    indented(ui, |ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
        theme::rose_panel(ui, rect);
        let inner = rect.shrink(28.0);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner));
        child.vertical(|ui| theme::two_tone(ui, "Up", "next", 20.0));
        #[expect(clippy::cast_precision_loss, reason = "1–3 columns")]
        let col_w = 40.0f32.mul_add(-(columns as f32 - 1.0), inner.width()) / columns as f32;
        for (i, title) in titles.iter().enumerate() {
            #[expect(clippy::cast_precision_loss, reason = "a few cells")]
            let (col, row) = ((i % columns) as f32, (i / columns) as f32);
            let cell = Rect::from_min_size(
                pos2(
                    (col_w + 40.0).mul_add(col, inner.left()),
                    78.0f32.mul_add(row, inner.top() + 66.0),
                ),
                vec2(col_w, 62.0),
            );
            up_next_row(ui, title, cell, actions);
        }
    });
    ui.add_space(36.0);
}

/// One row of Up next: a still, the show, a progress line, what's next.
fn up_next_row(ui: &Ui, title: &TitleView, cell: Rect, actions: &mut Vec<Action>) {
    let Some(next) = &title.up_next else {
        return;
    };
    let response = ui
        .interact(
            cell,
            ui.scope_id().with(("up-next", &title.id)),
            Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let response = super::access::button(response, &title.name);
    if response.hovered() {
        ui.painter()
            .rect_filled(cell.expand(6.0), 6, theme::wash(10));
    }
    let thumb = Rect::from_min_size(cell.min + vec2(0.0, 4.0), vec2(96.0, 54.0));
    let (top, bottom) = theme::title_colors(&title.name);
    ui.painter().rect_filled(thumb, 4, bottom);
    match next.still_url.as_ref().or(title.backdrop_url.as_ref()) {
        Some(url) => theme::paint_cover(ui, url, thumb, 16.0 / 9.0, 4),
        None => theme::vertical_gradient(ui, thumb.shrink(2.0), top, bottom),
    }
    let left = thumb.right() + 14.0;
    let text_w = (cell.right() - left).max(40.0);
    if let Some(name) = truncated(ui, &title.name, 15.0, theme::text(), text_w) {
        ui.painter()
            .galley(pos2(left, cell.top() + 2.0), name, theme::text());
    }
    let line = Rect::from_min_size(pos2(left, cell.top() + 22.0), vec2(text_w, 14.0));
    let fraction = if next.resume {
        resume_fraction(next)
    } else {
        0.0
    };
    theme::dot_line(ui, line, fraction, theme::text());
    let mut detail = continue_episode(next);
    let time = continue_time(next);
    if !time.is_empty() {
        detail = if detail.is_empty() {
            time
        } else {
            format!("{detail} · {time}")
        };
    }
    if let Some(galley) = truncated(ui, &format!("▸ {detail}"), 12.5, theme::muted(), text_w) {
        ui.painter()
            .galley(pos2(left, cell.top() + 40.0), galley, theme::muted());
    }
    response.context_menu(|ui| {
        if ui
            .button(icons::with_label(
                Icon::EyeOff,
                "Remove from Continue watching",
            ))
            .clicked()
        {
            actions.push(hide_from_continue(title));
            ui.close();
        }
        if ui
            .button(icons::with_label(Icon::Info, "Go to show"))
            .clicked()
        {
            actions.push(Action::OpenLibraryTitle(title.id.clone()));
            ui.close();
        }
    });
    if response.clicked() {
        actions.push(Action::ResumeTitle(title.id.clone()));
    }
}

/// One line of text cut to `width` with an ellipsis.
fn truncated(
    ui: &Ui,
    text: &str,
    size: f32,
    color: Color32,
    width: f32,
) -> Option<std::sync::Arc<egui::Galley>> {
    if text.is_empty() {
        return None;
    }
    let mut job = egui::text::LayoutJob::single_section(
        text.to_owned(),
        egui::TextFormat::simple(FontId::proportional(size), color),
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(width);
    Some(ui.painter().layout_job(job))
}

/// Coming up on your shows: one card per show, never one per episode.
fn coming_up(ui: &mut Ui, upcoming: &[UpcomingView], actions: &mut Vec<Action>) {
    let shows = per_show(upcoming);
    if shows.is_empty() {
        return;
    }
    let width = content_width(ui);
    let columns = columns_for(width, 340.0, 3);
    let shows = &shows[..shows.len().min(columns * 2)];
    indented(ui, |ui| {
        ui.horizontal(|ui| {
            ui.vertical(|ui| theme::two_tone(ui, "Coming up", "on your shows", 20.0));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Max), |ui| {
                ui.add_space(MARGIN);
                if theme::Btn::new("Full calendar →", theme::Kind::Quiet)
                    .show(ui)
                    .clicked()
                {
                    actions.push(Action::Go(super::Screen::Calendar));
                }
            });
        });
        ui.add_space(16.0);
        let rows = shows.len().div_ceil(columns);
        #[expect(clippy::cast_precision_loss, reason = "a few rows")]
        let (rect, _) = ui.allocate_exact_size(
            vec2(width, (rows as f32).mul_add(160.0, -16.0)),
            Sense::hover(),
        );
        #[expect(clippy::cast_precision_loss, reason = "1–3 columns")]
        let card_w = 16.0f32.mul_add(-(columns as f32 - 1.0), width) / columns as f32;
        for (i, (episode, more)) in shows.iter().enumerate() {
            #[expect(clippy::cast_precision_loss, reason = "a few cells")]
            let (col, row) = ((i % columns) as f32, (i / columns) as f32);
            let card = Rect::from_min_size(
                pos2(
                    (card_w + 16.0).mul_add(col, rect.left()),
                    160.0f32.mul_add(row, rect.top()),
                ),
                vec2(card_w, 144.0),
            );
            if show_card(ui, episode, *more, card).clicked() {
                actions.push(Action::OpenEpisode {
                    title: episode.title_id.clone(),
                    key: episode.key.clone(),
                });
            }
        }
    });
    ui.add_space(36.0);
}

/// One show's card: poster, a badge for when, the show and its next
/// episode, and how many more are coming.
fn show_card(ui: &Ui, episode: &UpcomingView, more: usize, rect: Rect) -> egui::Response {
    let response = ui
        .interact(
            rect,
            ui.scope_id().with(("coming-up", &episode.title_id)),
            Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let hover = ui.ctx().animate_bool_with_time(
        response.id.with("hover"),
        response.hovered(),
        theme::HOVER_SECS,
    );
    let painter = ui.painter();
    painter.rect_filled(
        rect,
        CARD_RADIUS,
        theme::surface().lerp_to_gamma(theme::surface_hover(), hover),
    );
    let inner = rect.shrink(18.0);
    let poster = Rect::from_min_size(inner.min, vec2(74.0, 108.0));
    if let Some(url) = &episode.poster_url {
        theme::paint_cover(ui, url, poster, 2.0 / 3.0, 4);
    } else {
        let (top, bottom) = theme::title_colors(&episode.title);
        theme::vertical_gradient(ui, poster, top, bottom);
    }
    let left = poster.right() + 16.0;
    let text_w = (inner.right() - left).max(40.0);
    let (badge, red) = badge_for(episode);
    let galley = painter.layout_no_wrap(
        badge,
        FontId::proportional(11.0),
        if red {
            Color32::WHITE
        } else {
            theme::text_soft()
        },
    );
    let pill = Rect::from_min_size(pos2(left, inner.top()), galley.size() + vec2(14.0, 8.0));
    painter.rect_filled(pill, 5, if red { ACCENT } else { theme::wash(14) });
    painter.galley(pill.min + vec2(7.0, 4.0), galley, theme::text());
    let mut y = pill.bottom() + 10.0;
    if let Some(name) = truncated(ui, &episode.title, 16.5, theme::text(), text_w) {
        let h = name.size().y;
        ui.painter().galley(pos2(left, y), name, theme::text());
        y += h + 2.0;
    }
    let mut line = episode_code(&episode.label);
    if let Some(name) = &episode.name {
        line = format!("{line}  ·  {name}");
    }
    if let Some(galley) = truncated(ui, &line, 13.5, theme::muted(), text_w) {
        ui.painter().galley(pos2(left, y), galley, theme::muted());
    }
    let when = episode
        .time
        .as_ref()
        .map_or_else(|| episode.when.clone(), |t| format!("{} {t}", episode.when));
    let footer = match (episode.have, more) {
        (true, _) => format!("▸ {when} · in your library"),
        (false, 0) => format!("▸ {when}"),
        (false, n) => format!("▸ {when} · then {n} more"),
    };
    if let Some(galley) = truncated(ui, &footer, 12.5, theme::muted(), text_w) {
        ui.painter().galley(
            pos2(left, poster.bottom() - galley.size().y),
            galley,
            theme::muted(),
        );
    }
    response
}

/// The badge on a show's card, and whether it's the red kind.
fn badge_for(episode: &UpcomingView) -> (String, bool) {
    if episode.aired && !episode.have {
        ("OUT NOW".to_owned(), true)
    } else if episode.aired {
        ("READY".to_owned(), false)
    } else if episode.label.ends_with("E01") && !episode.label.starts_with("S01") {
        ("NEW SEASON".to_owned(), true)
    } else if episode.when == "Today" {
        ("TODAY".to_owned(), true)
    } else {
        (episode.when.to_uppercase(), false)
    }
}

/// How many cards of at least `min` fit in `width`, from 1 to `max`.
fn columns_for(width: f32, min: f32, max: usize) -> usize {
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
fn next_to_air(upcoming: &[UpcomingView], now: i64) -> Option<&UpcomingView> {
    upcoming
        .iter()
        .filter(|e| !e.aired && e.airstamp.is_none_or(|stamp| stamp > now))
        .min_by_key(|e| (e.day, e.airstamp.unwrap_or(i64::MAX)))
}

/// Time until something airs: `2h 14m`, `3d 4h`, `45m`.
fn countdown(secs: i64) -> String {
    if secs <= 0 {
        return "Now".to_owned();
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

fn hide_from_continue(title: &TitleView) -> Action {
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
fn continue_episode(next: &torrent::controller::VideoRef) -> String {
    let code = episode_code(&next.label);
    match (code.is_empty(), next.name.as_deref()) {
        (true, _) => String::new(),
        (false, Some(name)) if !name.is_empty() => format!("{code}  ·  {name}"),
        (false, _) => code,
    }
}

/// "32 min left" part-way through; the length of a next episode; else empty.
fn continue_time(next: &torrent::controller::VideoRef) -> String {
    if next.duration_secs <= 0.0 {
        return String::new();
    }
    if next.resume && next.position_secs > 0.0 {
        format!(
            "{} left",
            super::player_view::format_minutes(next.duration_secs - next.position_secs)
        )
    } else {
        super::player_view::format_minutes(next.duration_secs)
    }
}

/// `S06E13` as "S6 E13"; anything else as it is.
fn episode_code(label: &str) -> String {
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
        assert_eq!(badge_for(&out), ("OUT NOW".to_owned(), true));
        out.have = true;
        assert_eq!(badge_for(&out).0, "READY");
        let mut premiere = episode("a", 3, None);
        premiere.label = "S03E01".to_owned();
        assert_eq!(badge_for(&premiere).0, "NEW SEASON");
        assert_eq!(badge_for(&episode("a", 3, None)).0, "FRI 12 DEC");
        assert_eq!(columns_for(100.0, 300.0, 3), 1);
        assert_eq!(columns_for(700.0, 300.0, 3), 2);
        assert_eq!(columns_for(5000.0, 300.0, 3), 3);
    }
}
