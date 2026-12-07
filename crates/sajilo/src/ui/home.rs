//! Home screen: a banner, then your own rows (Continue watching,
//! Upcoming, Watchlist), then rows to browse from TMDB and your add-ons.

use eframe::egui::{self, Color32, FontId, Label, Rect, RichText, Sense, Ui, pos2, vec2};
use torrent::controller::{ShowView, Snapshot, TitleView, UpcomingView};

use super::Action;
use super::icons::{self, Icon};
use super::theme::{self, ACCENT, BG, MARGIN, MUTED};
use super::widgets;

pub fn show(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    let offline = snap.settings.offline_mode || snap.auto_offline;
    if offline {
        indented(ui, |ui| {
            ui.add_space(16.0);
            egui::Frame::new()
                .fill(theme::SURFACE)
                .corner_radius(10.0)
                .inner_margin(vec2(14.0, 10.0))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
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
                            .color(MUTED),
                        );
                    });
                });
        });
    } else {
        ui.add_space(20.0);
    }

    // One row for what to watch next, part-way through or the next episode,
    // the latest first, as streaming apps do.
    let mut going: Vec<&TitleView> = snap
        .titles
        .iter()
        .filter(|t| {
            t.up_next.is_some() && !t.hidden_from_continue && (!offline || t.bytes_on_disk > 0)
        })
        .collect();
    going.sort_by_key(|t| std::cmp::Reverse(t.last_watched_at));
    continue_row(ui, &going, actions);
    if !offline {
        upcoming(ui, &snap.upcoming, actions);
    }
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
                ui.label(RichText::new(format!("Adding {name}…")).color(MUTED));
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
                .color(MUTED),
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
    theme::vertical_gradient(ui, fade, Color32::TRANSPARENT, BG);
}

/// Display title, details line and description.
pub fn banner_text(ui: &mut Ui, show: &ShowView, overview_lines: usize, title_size: f32) {
    ui.add(Label::new(RichText::new(&show.title).size(title_size).strong()).wrap());
    let meta = theme::meta_line(show);
    if !meta.is_empty() {
        ui.add_space(4.0);
        ui.label(RichText::new(meta).size(15.0).color(theme::TEXT_SOFT));
    }
    if !show.overview.is_empty() {
        ui.add_space(10.0);
        let mut job = egui::text::LayoutJob::simple(
            show.overview.clone(),
            FontId::proportional(16.0),
            theme::TEXT_SOFT,
            ui.available_width(),
        );
        job.wrap.max_rows = overview_lines;
        ui.add(egui::Label::new(job).show_tooltip_when_elided(false));
    }
}

/// The followed series' calendar: a card per episode, from the last few days
/// to the coming weeks, each with its poster, day and whether it's out.
/// Episodes already watched drop out.
fn upcoming(ui: &mut Ui, episodes: &[UpcomingView], actions: &mut Vec<Action>) {
    let list: Vec<&UpcomingView> = episodes.iter().filter(|e| !e.watched).take(20).collect();
    if list.is_empty() {
        return;
    }
    widgets::section_header(ui, "Upcoming", None);
    super::carousel::show(ui, "upcoming", 14.0, UPCOMING_SIZE.y / 2.0, |ui| {
        for episode in list {
            if upcoming_card(ui, episode).clicked() {
                actions.push(Action::OpenEpisode {
                    title: episode.title_id.clone(),
                    key: episode.key.clone(),
                });
            }
        }
    });
    ui.add_space(28.0);
}

const UPCOMING_SIZE: egui::Vec2 = egui::vec2(300.0, 104.0);

/// One upcoming episode: poster on the left, then day, series, episode and
/// whether it's out or already here.
fn upcoming_card(ui: &mut Ui, episode: &UpcomingView) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(UPCOMING_SIZE, Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let hover = ui.ctx().animate_bool_with_time(
        ui.scope_id()
            .with(("upcoming", &episode.title_id, &episode.key)),
        response.hovered(),
        theme::HOVER_SECS,
    );
    let painter = ui.painter();
    painter.rect_filled(
        rect,
        10.0,
        theme::SURFACE.lerp_to_gamma(theme::SURFACE_HIGHEST, hover),
    );
    let poster = egui::Rect::from_min_size(
        rect.min,
        egui::vec2(UPCOMING_SIZE.y * 2.0 / 3.0, UPCOMING_SIZE.y),
    );
    if let Some(url) = &episode.poster_url {
        theme::paint_cover(ui, url, poster, 2.0 / 3.0, 10);
    } else {
        let (top, bottom) = theme::title_colors(&episode.title);
        theme::vertical_gradient(ui, poster.shrink(4.0), top, bottom);
    }
    let left = poster.right() + 14.0;
    let text_width = rect.right() - 14.0 - left;
    let today = episode.when == "Today";
    let (status, status_color) = if episode.have {
        (
            Some(icons::with_label(Icon::Download, "In your library")),
            theme::GOOD,
        )
    } else if episode.aired {
        (Some(icons::with_label(Icon::Search, "Out now")), ACCENT)
    } else {
        (None, MUTED)
    };
    let line = episode.name.as_ref().map_or_else(
        || episode.label.clone(),
        |name| format!("{}  ·  {name}", episode.label),
    );
    let rows: [(String, f32, egui::Color32); 3] = [
        (
            episode.time.as_ref().map_or_else(
                || episode.when.clone(),
                |t| format!("{}  ·  {t}", episode.when),
            ),
            12.0,
            if today { ACCENT } else { theme::TEXT_SOFT },
        ),
        (episode.title.clone(), 14.5, theme::TEXT),
        (line, 12.5, MUTED),
    ];
    let mut y = rect.top() + 12.0;
    for (text, size, color) in rows {
        let galley = ui.fonts_mut(|f| {
            let mut job = egui::text::LayoutJob::single_section(
                text,
                egui::TextFormat::simple(egui::FontId::proportional(size), color),
            );
            job.wrap = egui::text::TextWrapping::truncate_at_width(text_width);
            f.layout_job(job)
        });
        let height = galley.size().y;
        ui.painter().galley(egui::pos2(left, y), galley, color);
        y += height + 4.0;
    }
    if let Some(status) = status {
        ui.painter().text(
            egui::pos2(left, rect.bottom() - 12.0),
            egui::Align2::LEFT_BOTTOM,
            status,
            egui::FontId::proportional(12.0),
            status_color,
        );
    }
    response
}

/// Continue watching: wide cards with the episode's own still, how far in, and
/// which episode, so the viewer knows what a click starts. A click plays it.
fn continue_row(ui: &mut Ui, titles: &[&TitleView], actions: &mut Vec<Action>) {
    const HEADING: &str = "Continue watching";
    if titles.is_empty() {
        return;
    }
    widgets::section_header(ui, HEADING, None);
    let width = (super::posters::row_width(ui.available_width(), 20.0) * 1.7).clamp(240.0, 360.0);
    super::carousel::show(ui, HEADING, 20.0, width * 9.0 / 32.0, |ui| {
        for title in titles {
            continue_card(ui, title, width, actions);
        }
    });
    ui.add_space(28.0);
}

/// One Continue watching card `width` wide.
fn continue_card(ui: &mut Ui, title: &TitleView, width: f32, actions: &mut Vec<Action>) {
    const RADIUS: u8 = 10;
    let Some(next) = &title.up_next else {
        return;
    };
    let image_h = width * 9.0 / 16.0;
    let (outer, response) = ui.allocate_exact_size(vec2(width, image_h + 52.0), Sense::click());
    let response = super::access::button(response, &title.name)
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let card = super::library::card_of(title);
    // The ✕ on top takes the hover from the card, so count the pointer
    // anywhere over the card: else the ✕ hides, the card is hovered again,
    // and the ✕ flickers.
    let pointer_over = response.hovered() || response.contains_pointer();
    if pointer_over {
        super::posters::note_hover(ui, &card);
    }
    let hover = ui.ctx().animate_bool_with_time(
        ui.scope_id().with(("continue", &title.id)),
        pointer_over,
        theme::HOVER_SECS,
    );
    let painter = ui.painter();

    // The episode's still, else the show's backdrop, else its colours.
    let image = Rect::from_min_size(outer.min, vec2(width, image_h));
    let (top, bottom) = theme::title_colors(&title.name);
    painter.rect_filled(image, RADIUS, bottom);
    match next.still_url.as_ref().or(title.backdrop_url.as_ref()) {
        Some(url) => theme::paint_cover(ui, url, image, 16.0 / 9.0, RADIUS),
        None => theme::vertical_gradient(ui, image.shrink(f32::from(RADIUS)), top, bottom),
    }
    // A shade along the bottom so the bar reads on any picture.
    let shade = Rect::from_min_max(pos2(image.left(), image.bottom() - 44.0), image.max);
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(shade.left_top(), Color32::TRANSPARENT);
    mesh.colored_vertex(shade.right_top(), Color32::TRANSPARENT);
    mesh.colored_vertex(shade.right_bottom(), Color32::from_black_alpha(150));
    mesh.colored_vertex(shade.left_bottom(), Color32::from_black_alpha(150));
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(mesh);
    if hover > 0.0 {
        painter.rect_filled(
            image,
            RADIUS,
            Color32::from_black_alpha(90).gamma_multiply(hover),
        );
        let circle = image.center();
        painter.circle_filled(
            circle,
            24.0,
            Color32::from_black_alpha(150).gamma_multiply(hover),
        );
        painter.circle_stroke(
            circle,
            24.0,
            egui::Stroke::new(1.5, Color32::WHITE.gamma_multiply(hover * 0.8)),
        );
        painter.text(
            circle + vec2(1.5, 0.0),
            egui::Align2::CENTER_CENTER,
            icons::icon(Icon::Play),
            FontId::proportional(20.0),
            Color32::WHITE.gamma_multiply(hover),
        );
        painter.rect_stroke(
            image,
            RADIUS,
            egui::Stroke::new(1.5, Color32::WHITE.gamma_multiply(hover * 0.35)),
            egui::StrokeKind::Inside,
        );
    }
    // How far in; the next episode, not started, says so instead.
    let fraction = resume_fraction(next);
    if next.resume && fraction > 0.0 {
        let bar = Rect::from_min_max(
            pos2(image.left() + 12.0, image.bottom() - 12.0),
            pos2(image.right() - 12.0, image.bottom() - 8.0),
        );
        painter.rect_filled(bar, 2, Color32::from_white_alpha(70));
        painter.rect_filled(
            Rect::from_min_size(bar.min, vec2(bar.width() * fraction, bar.height())),
            2,
            ACCENT,
        );
    } else if !next.resume {
        let galley = painter.layout_no_wrap(
            "Next episode".to_owned(),
            FontId::proportional(11.5),
            Color32::WHITE,
        );
        let pill = Rect::from_min_size(
            pos2(
                image.left() + 10.0,
                image.bottom() - 10.0 - galley.size().y - 6.0,
            ),
            galley.size() + vec2(14.0, 6.0),
        );
        painter.rect_filled(pill, 6, Color32::from_black_alpha(170));
        painter.galley(pill.min + vec2(7.0, 3.0), galley, Color32::WHITE);
    }
    // Remove it from the row, as on the right-click menu.
    if hover > 0.5 {
        let close = Rect::from_center_size(
            pos2(image.right() - 20.0, image.top() + 20.0),
            vec2(26.0, 26.0),
        );
        let x = ui
            .interact(
                close,
                ui.scope_id().with(("continue-hide", &title.id)),
                Sense::click(),
            )
            .on_hover_text("Remove from Continue watching")
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let fill = if x.hovered() { 220 } else { 150 };
        ui.painter()
            .circle_filled(close.center(), 13.0, Color32::from_black_alpha(fill));
        ui.painter().text(
            close.center(),
            egui::Align2::CENTER_CENTER,
            icons::icon(Icon::X),
            FontId::proportional(14.0),
            Color32::WHITE,
        );
        if x.clicked() {
            actions.push(hide_from_continue(title));
        }
    }

    // The show, then which episode and how long is left.
    let text = Rect::from_min_size(pos2(outer.left(), image.bottom() + 8.0), vec2(width, 44.0));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(text));
    child.add(Label::new(RichText::new(&title.name).size(14.0).color(theme::TEXT)).truncate());
    let time = continue_time(next);
    let time_w = if time.is_empty() {
        0.0
    } else {
        let galley = ui
            .painter()
            .layout_no_wrap(time, FontId::proportional(12.0), MUTED);
        let w = galley.size().x;
        ui.painter()
            .galley(pos2(text.right() - w, text.top() + 24.0), galley, MUTED);
        w + 12.0
    };
    let episode = continue_episode(next);
    if !episode.is_empty() {
        let mut job = egui::text::LayoutJob::single_section(
            episode,
            egui::TextFormat::simple(FontId::proportional(12.0), MUTED),
        );
        job.wrap.max_width = (width - time_w).max(40.0);
        job.wrap.max_rows = 1;
        job.wrap.break_anywhere = true;
        let galley = ui.painter().layout_job(job);
        ui.painter()
            .galley(pos2(text.left(), text.top() + 24.0), galley, MUTED);
    }

    response.context_menu(|ui| {
        if ui
            .button(icons::with_label(
                Icon::EyeOff,
                "Remove from Continue watching",
            ))
            .on_hover_text("It comes back when you play it again")
            .clicked()
        {
            actions.push(hide_from_continue(title));
            ui.close();
        }
        if ui
            .button(icons::with_label(Icon::Check, "Mark as watched"))
            .on_hover_text("Counts this one as watched and moves on to the next")
            .clicked()
        {
            actions.push(Action::Send(
                torrent::controller::Command::SetVideoWatched {
                    title: title.id.clone(),
                    video_key: Some(next.key.clone()),
                    watched: true,
                },
            ));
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
}
