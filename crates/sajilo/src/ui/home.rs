//! Home screen: a split banner (big title left, preview card right), then card rows.

use std::collections::HashSet;
use std::fmt::Write as _;

use eframe::egui::{
    self, Align, Color32, FontId, Label, Layout, Rect, RichText, ScrollArea, Sense, Ui, pos2, vec2,
};
use torrent::controller::{ShowView, Snapshot, TitleView};

use super::Action;
use super::icons::{self, Icon};
use super::theme::{self, ACCENT, BG, MARGIN, MUTED};
use super::widgets::{self, Card, CardImage};

pub fn show(
    ui: &mut Ui,
    snap: &Snapshot,
    search: &str,
    expanded: &mut HashSet<String>,
    actions: &mut Vec<Action>,
) {
    ui.data_mut(|d| d.insert_temp(previews_id(), snap.settings.hover_previews));
    let query = search.trim().to_lowercase();
    if !query.is_empty() {
        let hits: Vec<&ShowView> = snap
            .shows
            .iter()
            .filter(|s| s.title.to_lowercase().contains(&query))
            .collect();
        ui.add_space(28.0);
        widgets::section_header(ui, &format!("Results for “{}”", search.trim()), None);
        if hits.is_empty() {
            indented(ui, |ui| {
                ui.label(RichText::new("Nothing in your library matches.").color(MUTED));
            });
        }
        grid(ui, "search", &hits, actions);
        return;
    }

    if let Some(featured) = featured(snap) {
        hero(ui, featured, actions);
    }

    let mut resume: Vec<&TitleView> = snap
        .titles
        .iter()
        .filter(|t| t.up_next.as_ref().is_some_and(|n| n.resume))
        .collect();
    resume.sort_by_key(|t| std::cmp::Reverse(t.last_watched_at));
    up_next_row(ui, "Continue watching", &resume, actions);
    let mut next: Vec<&TitleView> = snap
        .titles
        .iter()
        .filter(|t| t.up_next.as_ref().is_some_and(|n| !n.resume))
        .collect();
    next.sort_by_key(|t| std::cmp::Reverse(t.last_watched_at));
    up_next_row(ui, "Next up", &next, actions);
    let mut watchlist: Vec<&TitleView> = snap
        .titles
        .iter()
        .filter(|t| t.watchlist && (t.total == 0 || t.watched < t.total))
        .collect();
    watchlist.sort_by_key(|t| std::cmp::Reverse(t.added_at));
    poster_row(ui, "Your watchlist", &watchlist, actions);

    let ready: Vec<&ShowView> = snap
        .shows
        .iter()
        .filter(|s| {
            theme::next_episode(s)
                .is_some_and(|e| e.size > 0 && e.downloaded >= e.size && !e.playing)
        })
        .collect();
    row(ui, "Ready to watch", &ready, expanded, actions);

    let mut all: Vec<&ShowView> = snap.shows.iter().collect();
    all.sort_by_key(|s| std::cmp::Reverse(s.added_at));
    for name in &snap.adding {
        indented(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(RichText::new(format!("Adding {name}…")).color(MUTED));
            });
        });
    }
    row(ui, "My library", &all, expanded, actions);
    ui.add_space(48.0);
}

/// The title the banner promotes: the one watched most recently, else the newest.
fn featured(snap: &Snapshot) -> Option<&ShowView> {
    snap.shows
        .iter()
        .filter(|s| s.last_watched_at > 0 && s.next_up.is_some())
        .max_by_key(|s| s.last_watched_at)
        .or_else(|| snap.shows.iter().max_by_key(|s| s.added_at))
}

fn indented<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.horizontal(|ui| {
        ui.add_space(MARGIN);
        ui.vertical(add).inner
    })
    .inner
}

/// Big uppercase title and actions on the left; a 16:9 preview of what plays next on the right.
fn hero(ui: &mut Ui, show: &ShowView, actions: &mut Vec<Action>) {
    let total = 2.0f32.mul_add(-MARGIN, ui.available_width());
    // The banner never takes more than about a third of the window, so the rows
    // below it stay in view.
    let max_height = ui.ctx().content_rect().height() * 0.36;
    let preview_width = (total * 0.46)
        .clamp(320.0, 760.0)
        .min(max_height * 16.0 / 9.0);
    let text_width = total - preview_width - 48.0;
    let preview_height = preview_width * 9.0 / 16.0;
    ui.add_space(24.0);
    ui.horizontal_top(|ui| {
        ui.add_space(MARGIN);
        ui.allocate_ui_with_layout(
            vec2(text_width, preview_height + 40.0),
            Layout::top_down(Align::Min),
            |ui| {
                ui.set_width(text_width);
                ui.add_space(8.0);
                banner_text(ui, show, 3, 60.0);
                ui.add_space(22.0);
                ui.horizontal(|ui| {
                    if theme::primary_button(ui, &theme::play_label(show)).clicked() {
                        actions.push(Action::OpenAndPlay(show.id.clone()));
                    }
                    if theme::secondary_button(ui, &icons::with_label(Icon::Info, "More info"))
                        .clicked()
                    {
                        actions.push(Action::Open(show.id.clone()));
                    }
                });
            },
        );
        ui.add_space(48.0);
        ui.vertical(|ui| {
            preview_card(ui, show, vec2(preview_width, preview_height), actions);
            ui.add_space(12.0);
            let caption = theme::next_episode(show)
                .filter(|_| show.is_series)
                .map_or_else(
                    || show.title.clone(),
                    |ep| format!("{} · {}", show.title, ep.label),
                );
            ui.label(RichText::new(caption).size(16.0));
        });
    });
    ui.add_space(36.0);
}

/// The right side of the banner: artwork with a player-style bar along the bottom.
fn preview_card(ui: &mut Ui, show: &ShowView, size: egui::Vec2, actions: &mut Vec<Action>) {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let radius = 22;
    let (top, bottom) = theme::title_colors(&show.title);
    ui.painter().rect_filled(rect, radius, bottom);
    match (&show.backdrop_url, &show.poster_url) {
        (Some(url), _) => theme::paint_cover(ui, url, rect, 16.0 / 9.0, radius),
        (None, Some(url)) => theme::paint_cover(ui, url, rect, 2.0 / 3.0, radius),
        (None, None) => {
            theme::vertical_gradient(ui, rect.shrink2(vec2(0.0, f32::from(radius))), top, bottom);
        }
    }
    let shade = Rect::from_min_max(
        pos2(
            rect.left(),
            f32::mul_add(rect.height(), -0.45, rect.bottom()),
        ),
        rect.max,
    );
    theme::vertical_gradient(
        ui,
        shade.shrink2(vec2(0.0, 0.0)),
        Color32::TRANSPARENT,
        Color32::from_black_alpha(200),
    );

    let ep = theme::next_episode(show).or_else(|| show.episodes.first());
    let (headline, big) = match ep {
        Some(ep) if ep.position_secs > 15.0 && !ep.watched && ep.duration_secs > 0.0 => (
            "Continue from".to_owned(),
            theme::format_time(ep.position_secs),
        ),
        Some(ep) if show.is_series => ("Up next".to_owned(), ep.label.clone()),
        _ => ("Ready when you are".to_owned(), "PLAY".to_owned()),
    };
    let center = rect.center() - vec2(0.0, rect.height() * 0.08);
    ui.painter().text(
        center - vec2(0.0, 38.0),
        egui::Align2::CENTER_CENTER,
        headline,
        FontId::proportional(20.0),
        Color32::from_white_alpha(220),
    );
    ui.painter().text(
        center + vec2(0.0, 14.0),
        egui::Align2::CENTER_CENTER,
        big,
        FontId::proportional(64.0),
        Color32::WHITE,
    );

    // Player-style bar: progress, controls glyphs, status pill and time.
    let bar_y = rect.bottom() - 54.0;
    let line = Rect::from_min_max(
        pos2(rect.left() + 24.0, bar_y),
        pos2(rect.right() - 24.0, bar_y + 3.0),
    );
    theme::progress_line(ui, line, ep.map_or(0.0, theme::episode_fraction), ACCENT);
    let controls_y = rect.bottom() - 28.0;
    let glyphs = [Icon::Play, Icon::SkipForward, Icon::Volume2]
        .map(icons::icon)
        .join("    ");
    ui.painter().text(
        pos2(rect.left() + 28.0, controls_y),
        egui::Align2::LEFT_CENTER,
        glyphs,
        FontId::proportional(18.0),
        Color32::WHITE,
    );
    if let Some((text, color)) = theme::show_badge(show) {
        theme::badge(
            ui,
            pos2(rect.left() + 130.0, controls_y - 12.0),
            &text,
            color,
        );
    }
    let time = ep.map_or_else(String::new, |ep| {
        if ep.duration_secs > 0.0 {
            format!(
                "{} / {}",
                theme::format_time(ep.position_secs),
                theme::format_time(ep.duration_secs)
            )
        } else {
            theme::format_bytes(ep.size)
        }
    });
    ui.painter().text(
        pos2(rect.right() - 28.0, controls_y),
        egui::Align2::RIGHT_CENTER,
        time,
        FontId::proportional(14.0),
        Color32::WHITE,
    );

    if response.clicked() && ep.is_some() {
        actions.push(Action::OpenAndPlay(show.id.clone()));
    }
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

fn card_for(ui: &mut Ui, row: &str, show: &ShowView, actions: &mut Vec<Action>) {
    let subtitle = match (show.is_series, theme::next_episode(show), show.year) {
        (true, Some(ep), _) => format!("{} · {} episodes", ep.label, show.episodes.len()),
        (true, None, _) => format!("{} episodes · all watched", show.episodes.len()),
        (false, _, Some(year)) => format!("Movie · {year}"),
        (false, _, None) => "Movie".to_owned(),
    };
    let image = match (&show.backdrop_url, &show.poster_url) {
        (Some(url), _) => CardImage {
            url: Some(url),
            aspect: 16.0 / 9.0,
        },
        (None, Some(url)) => CardImage {
            url: Some(url),
            aspect: 2.0 / 3.0,
        },
        (None, None) => CardImage {
            url: None,
            aspect: 16.0 / 9.0,
        },
    };
    let fraction = theme::watch_fraction(show);
    let card = Card {
        id: &show.id,
        title: &show.title,
        subtitle: &subtitle,
        image,
        badge: theme::show_badge(show),
        progress: (fraction > 0.0).then_some(fraction),
    };
    let (response, image) = widgets::card(ui, row, &card);
    if response.clicked() {
        actions.push(Action::OpenAndPlay(show.id.clone()));
    }
    if response.hovered() && ui.data_mut(|d| d.get_temp(previews_id()).unwrap_or(false)) {
        hover_preview(ui, show, image);
    }
    card_menu(ui, row, show, image, actions);
}

/// A ⋯ button on the card's picture (shown on hover or while open) with quick
/// options: open, play, how much to download ahead, and remove.
fn card_menu(ui: &Ui, row: &str, show: &ShowView, image: Rect, actions: &mut Vec<Action>) {
    let button = Rect::from_min_size(image.right_top() + vec2(-42.0, 10.0), vec2(32.0, 32.0));
    // The same show can sit in several rows, so the row is part of the id.
    let id = ui.scope_id().with(("card-menu", row, &show.id));
    let response = ui
        .interact(button, id, Sense::click())
        .on_hover_text("More options");
    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&response));
    if !(open || ui.rect_contains_pointer(image)) {
        return;
    }
    let hot = response.hovered() || open;
    ui.painter().circle_filled(
        button.center(),
        16.0,
        Color32::from_black_alpha(if hot { 210 } else { 150 }),
    );
    ui.painter().text(
        button.center(),
        egui::Align2::CENTER_CENTER,
        icons::icon(Icon::Ellipsis),
        FontId::proportional(18.0),
        Color32::WHITE,
    );

    egui::Popup::menu(&response)
        .align(egui::RectAlign::BOTTOM_END)
        .width(230.0)
        .show(|ui| {
            if ui.button(icons::with_label(Icon::Play, "Play")).clicked() {
                actions.push(Action::OpenAndPlay(show.id.clone()));
            }
            if ui
                .button(icons::with_label(Icon::Info, "Details"))
                .clicked()
            {
                actions.push(Action::Open(show.id.clone()));
            }
            if show.is_series {
                ui.separator();
                ui.label(RichText::new("Download ahead").size(12.0).color(MUTED));
                let choices: [(Option<usize>, &str); 6] = [
                    (None, "Default (Settings)"),
                    (Some(1), "Next episode"),
                    (Some(2), "Next 2 episodes"),
                    (Some(3), "Next 3 episodes"),
                    (Some(5), "Next 5 episodes"),
                    (Some(usize::MAX), "Whole show"),
                ];
                for (lookahead, label) in choices {
                    if ui
                        .selectable_label(show.lookahead == lookahead, label)
                        .clicked()
                    {
                        actions.push(Action::SetShowLookahead {
                            show: show.id.clone(),
                            lookahead,
                        });
                    }
                }
            }
            ui.separator();
            let remove = egui::Button::new(
                RichText::new(icons::with_label(Icon::Trash2, "Remove from library…"))
                    .color(theme::ERROR),
            );
            if ui.add(remove).clicked() {
                actions.push(Action::ConfirmRemove(show.id.clone()));
            }
        });
}

/// The episode and spot to preview: somewhere already on disk, so the preview
/// starts at once and does not pull pieces away from the real downloads. Prefers
/// the episode up next and, there, the resume point.
fn preview_source(show: &ShowView) -> Option<(&torrent::controller::EpisodeView, String)> {
    let next = theme::next_episode(show);
    let candidates = next
        .into_iter()
        .chain(show.episodes.iter())
        .filter(|e| !e.deleted && !e.pieces.is_empty());
    for ep in candidates {
        let cells = ep.pieces.len() as f32;
        let have = |at: f32| {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "cell index"
            )]
            let cell = ((at * cells) as usize).min(ep.pieces.len() - 1);
            ep.pieces[cell..].iter().take(2).all(|&p| p == u8::MAX)
        };
        if ep.position_secs > 30.0 && ep.duration_secs > 0.0 && !ep.watched {
            #[expect(clippy::cast_possible_truncation, reason = "a fraction")]
            let at = (ep.position_secs / ep.duration_secs) as f32;
            if have(at) {
                return Some((ep, format!("{:.0}", ep.position_secs)));
            }
        }
        // Skip the opening seconds (logos, black) when that part is there.
        if let Some(at) = [0.08, 0.15, 0.3, 0.02, 0.0, 0.5, 0.7]
            .into_iter()
            .find(|&at| have(at))
        {
            return Some((ep, format!("{:.1}%", at * 100.0)));
        }
    }
    None
}

/// Where Home keeps the "Preview on hover" setting for its cards this frame.
fn previews_id() -> egui::Id {
    egui::Id::NULL.with("home-hover-previews")
}

/// Plays the title muted inside its card while the pointer rests on it.
fn hover_preview(ui: &Ui, show: &ShowView, image: Rect) {
    let Some((ep, start)) = preview_source(show) else {
        return;
    };
    let ppp = ui.ctx().pixels_per_point();
    #[expect(clippy::cast_possible_truncation, reason = "card size in pixels")]
    let size = [
        (image.width() * ppp).round() as i32,
        (image.height() * ppp).round() as i32,
    ];
    let texture = crate::preview::ask(
        ui.ctx(),
        crate::preview::Request {
            url: ep.stream_url.clone(),
            start,
            size,
        },
    );
    let fade = ui.ctx().animate_bool_with_time(
        ui.scope_id().with(("preview", &show.id)),
        texture.is_some(),
        0.3,
    );
    if let Some(texture) = texture {
        egui::Image::new((texture, image.size()))
            .corner_radius(widgets::RADIUS)
            .tint(Color32::WHITE.gamma_multiply(fade))
            .paint_at(ui, image);
    }
}

/// A heading and a horizontally scrolling row; "View all" turns it into a grid.
fn row(
    ui: &mut Ui,
    title: &str,
    shows: &[&ShowView],
    expanded: &mut HashSet<String>,
    actions: &mut Vec<Action>,
) {
    if shows.is_empty() {
        return;
    }
    let is_expanded = expanded.contains(title);
    let fits =
        (2.0f32.mul_add(-MARGIN, ui.available_width()) / (widgets::CARD_WIDTH + 24.0)).floor();
    let button = (is_expanded || shows.len() as f32 > fits).then_some(if is_expanded {
        "Show less"
    } else {
        "View all"
    });
    if widgets::section_header(ui, title, button) {
        if is_expanded {
            expanded.remove(title);
        } else {
            expanded.insert(title.to_owned());
        }
    }
    if is_expanded {
        grid(ui, title, shows, actions);
    } else {
        ScrollArea::horizontal()
            .id_salt(title)
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 24.0;
                    ui.add_space(MARGIN - 24.0);
                    for show in shows {
                        card_for(ui, title, show, actions);
                    }
                    ui.add_space(MARGIN);
                });
            });
    }
    ui.add_space(28.0);
}

fn grid(ui: &mut Ui, row: &str, shows: &[&ShowView], actions: &mut Vec<Action>) {
    ui.horizontal(|ui| {
        ui.add_space(MARGIN);
        ui.set_max_width(ui.available_width() - MARGIN);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(24.0, 24.0);
            for show in shows {
                card_for(ui, row, show, actions);
            }
        });
    });
}

const UP_NEXT_WIDTH: f32 = 300.0;

/// A row of 16:9 cards for titles to resume or continue.
fn up_next_row(ui: &mut Ui, heading: &str, titles: &[&TitleView], actions: &mut Vec<Action>) {
    if titles.is_empty() {
        return;
    }
    widgets::section_header(ui, heading, None);
    ScrollArea::horizontal()
        .id_salt(heading)
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 20.0;
                ui.add_space(MARGIN - 20.0);
                for title in titles {
                    up_next_card(ui, heading, title, actions);
                }
                ui.add_space(MARGIN);
            });
        });
    ui.add_space(28.0);
}

fn up_next_card(ui: &mut Ui, row: &str, title: &TitleView, actions: &mut Vec<Action>) {
    let Some(next) = &title.up_next else {
        return;
    };
    let size = vec2(UP_NEXT_WIDTH, UP_NEXT_WIDTH * 9.0 / 16.0);
    let (outer, response) = ui.allocate_exact_size(size + vec2(0.0, 48.0), Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let hover = ui.ctx().animate_bool_with_time(
        ui.scope_id().with((row, &title.id)),
        response.hovered(),
        0.14,
    );
    let image = Rect::from_min_size(outer.min, size);
    let radius = 10;
    let (top, bottom) = theme::title_colors(&title.name);
    ui.painter().rect_filled(image, radius, bottom);
    match (&next.still_url, &title.backdrop_url, &title.poster_url) {
        (Some(url), _, _) | (None, Some(url), _) => {
            theme::paint_cover(ui, url, image, 16.0 / 9.0, radius);
        }
        (None, None, Some(url)) => theme::paint_cover(ui, url, image, 2.0 / 3.0, radius),
        (None, None, None) => {
            theme::vertical_gradient(ui, image.shrink(f32::from(radius)), top, bottom);
        }
    }
    // A play button fades in on hover; the progress sits along the bottom edge.
    ui.painter().rect_filled(
        image,
        radius,
        Color32::from_black_alpha(60).lerp_to_gamma(Color32::from_black_alpha(120), hover),
    );
    let center = image.center();
    ui.painter().circle_filled(
        center,
        24.0,
        Color32::from_black_alpha(150).lerp_to_gamma(ACCENT, hover),
    );
    ui.painter().text(
        center + vec2(2.0, 0.0),
        egui::Align2::CENTER_CENTER,
        icons::icon(Icon::Play),
        FontId::proportional(20.0),
        Color32::WHITE,
    );
    if next.resume && next.duration_secs > 0.0 {
        #[expect(
            clippy::cast_possible_truncation,
            reason = "a 0–1 fraction for display"
        )]
        let fraction = (next.position_secs / next.duration_secs).clamp(0.0, 1.0) as f32;
        let line = Rect::from_min_max(
            pos2(image.left(), image.bottom() - 4.0),
            pos2(image.right(), image.bottom()),
        );
        theme::progress_line(ui, line, fraction, ACCENT);
    }

    let text = Rect::from_min_size(
        pos2(outer.left(), image.bottom() + 8.0),
        vec2(UP_NEXT_WIDTH, 40.0),
    );
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(text)
            .layout(Layout::top_down(Align::Min)),
    );
    child.spacing_mut().item_spacing.y = 2.0;
    child.add(Label::new(RichText::new(&title.name).size(14.0).strong()).truncate());
    let mut line = next.label.clone();
    if let Some(name) = &next.name {
        if !line.is_empty() {
            line.push_str(" · ");
        }
        line.push_str(name);
    }
    if next.resume && next.duration_secs > 0.0 {
        let left = ((next.duration_secs - next.position_secs) / 60.0)
            .ceil()
            .max(1.0);
        if !line.is_empty() {
            line.push_str(" · ");
        }
        let _ = write!(line, "{left:.0} min left");
    }
    child.add(Label::new(RichText::new(line).size(12.5).color(MUTED)).truncate());

    if response.clicked() {
        actions.push(Action::ResumeTitle(title.id.clone()));
    }
}

/// A row of library titles as posters.
fn poster_row(ui: &mut Ui, heading: &str, titles: &[&TitleView], actions: &mut Vec<Action>) {
    if titles.is_empty() {
        return;
    }
    widgets::section_header(ui, heading, None);
    ScrollArea::horizontal()
        .id_salt(heading)
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 20.0;
                ui.add_space(MARGIN - 20.0);
                for title in titles {
                    let card = super::library::card_of(title);
                    if super::posters::card(ui, heading, &card).clicked() {
                        actions.push(Action::OpenLibraryTitle(title.id.clone()));
                    }
                }
                ui.add_space(MARGIN);
            });
        });
    ui.add_space(28.0);
}
