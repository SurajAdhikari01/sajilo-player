//! Home screen: a split banner (big title left, preview card right), then card rows.

use std::collections::HashSet;

use eframe::egui::{
    self, Align, Color32, FontId, Label, Layout, Rect, RichText, ScrollArea, Sense, Ui, pos2, vec2,
};
use torrent::controller::{ShowView, Snapshot, TitleView, UpcomingView};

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
        let hits = entries(
            snap,
            snap.shows
                .iter()
                .filter(|s| s.title.to_lowercase().contains(&query)),
        );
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
    ui.add_space(8.0);

    let mut resume: Vec<&TitleView> = snap
        .titles
        .iter()
        .filter(|t| t.up_next.as_ref().is_some_and(|n| n.resume))
        .collect();
    resume.sort_by_key(|t| std::cmp::Reverse(t.last_watched_at));
    poster_row(ui, "Continue watching", &resume, actions);
    let mut next: Vec<&TitleView> = snap
        .titles
        .iter()
        .filter(|t| t.up_next.as_ref().is_some_and(|n| !n.resume))
        .collect();
    next.sort_by_key(|t| std::cmp::Reverse(t.last_watched_at));
    poster_row(ui, "Next up", &next, actions);
    upcoming(ui, &snap.upcoming, actions);
    let mut watchlist: Vec<&TitleView> = snap
        .titles
        .iter()
        .filter(|t| t.watchlist && (t.total == 0 || t.watched < t.total))
        .collect();
    watchlist.sort_by_key(|t| std::cmp::Reverse(t.added_at));
    poster_row(ui, "Your watchlist", &watchlist, actions);

    let mut ready: Vec<&ShowView> = snap
        .shows
        .iter()
        .filter(|s| {
            theme::next_episode(s)
                .is_some_and(|e| e.size > 0 && e.downloaded >= e.size && !e.playing)
        })
        .collect();
    ready.sort_by_key(|s| std::cmp::Reverse(s.added_at));
    let ready = entries(snap, ready);
    row(ui, "Ready to watch", &ready, expanded, actions);

    let mut all: Vec<&ShowView> = snap.shows.iter().collect();
    all.sort_by_key(|s| std::cmp::Reverse(s.added_at));
    let all = entries(snap, all);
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

/// A card on Home: a download, standing for its whole title when the title spans
/// several downloads (a torrent per season, say).
struct Entry<'a> {
    show: &'a ShowView,
    /// Set when the title has more than one download.
    merged: Option<&'a TitleView>,
}

/// One entry per title, in the order given: the first download of each title
/// stands for it.
fn entries<'a>(
    snap: &'a Snapshot,
    shows: impl IntoIterator<Item = &'a ShowView>,
) -> Vec<Entry<'a>> {
    let mut seen = HashSet::new();
    shows
        .into_iter()
        .filter(|s| s.title_id.as_ref().is_none_or(|t| seen.insert(t.clone())))
        .map(|show| Entry {
            show,
            merged: show
                .title_id
                .as_ref()
                .and_then(|id| snap.titles.iter().find(|t| &t.id == id))
                .filter(|t| t.downloads > 1),
        })
        .collect()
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

fn card_for(ui: &mut Ui, row: &str, entry: &Entry<'_>, actions: &mut Vec<Action>) {
    let show = entry.show;
    let subtitle = entry.merged.map_or_else(
        || match (show.is_series, theme::next_episode(show), show.year) {
            (true, Some(ep), _) => format!("{} · {} episodes", ep.label, show.episodes.len()),
            (true, None, _) => format!("{} episodes · all watched", show.episodes.len()),
            (false, _, Some(year)) => format!("Movie · {year}"),
            (false, _, None) => "Movie".to_owned(),
        },
        merged_subtitle,
    );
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
    let fraction = entry.merged.map_or_else(
        || theme::watch_fraction(show),
        |t| {
            #[expect(clippy::cast_precision_loss, reason = "episode counts")]
            let f = t.watched as f32 / t.total.max(1) as f32;
            f
        },
    );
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
        actions.push(entry.merged.map_or_else(
            || Action::OpenAndPlay(show.id.clone()),
            // Every season, like a title found in Discover.
            |t| Action::OpenLibraryTitle(t.id.clone()),
        ));
    }
    if response.hovered() && ui.data_mut(|d| d.get_temp(previews_id()).unwrap_or(false)) {
        hover_preview(ui, show, image);
    }
    // Its options (download ahead, remove) are per download; the title's page has them.
    if entry.merged.is_none() {
        card_menu(ui, row, show, image, actions);
    }
}

/// `S05E05 · 2 torrents · 12 of 32 watched`, for a title spread over downloads.
fn merged_subtitle(title: &TitleView) -> String {
    let mut parts = Vec::new();
    if let Some(next) = title.up_next.as_ref().filter(|n| !n.label.is_empty()) {
        parts.push(next.label.clone());
    }
    if title.total > 0 && title.watched >= title.total {
        parts.push(format!("{} episodes · all watched", title.total));
    } else {
        parts.push(format!("{} of {} watched", title.watched, title.total));
    }
    parts.join(" · ")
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
    shows: &[Entry<'_>],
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
                    ui.add_space(MARGIN);
                    for entry in shows {
                        card_for(ui, title, entry, actions);
                    }
                    ui.add_space(MARGIN);
                });
            });
    }
    ui.add_space(28.0);
}

fn grid(ui: &mut Ui, row: &str, shows: &[Entry<'_>], actions: &mut Vec<Action>) {
    ui.horizontal(|ui| {
        ui.add_space(MARGIN);
        ui.set_max_width(ui.available_width() - MARGIN);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(24.0, 24.0);
            for entry in shows {
                card_for(ui, row, entry, actions);
            }
        });
    });
}

/// A row of library titles as posters.
/// The followed series' calendar: a column per day, from the last few days to
/// the coming weeks. Episodes already watched drop out.
fn upcoming(ui: &mut Ui, episodes: &[UpcomingView], actions: &mut Vec<Action>) {
    let mut days: Vec<(&str, Vec<&UpcomingView>)> = Vec::new();
    for episode in episodes.iter().filter(|e| !e.watched) {
        match days.last_mut() {
            Some((when, list)) if *when == episode.when => list.push(episode),
            _ => days.push((&episode.when, vec![episode])),
        }
    }
    if days.is_empty() {
        return;
    }
    widgets::section_header(ui, "Upcoming", None);
    ScrollArea::horizontal()
        .id_salt("upcoming")
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .show(ui, |ui| {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 14.0;
                ui.add_space(MARGIN);
                for (when, list) in days.iter().take(14) {
                    upcoming_day(ui, when, list, actions);
                }
                ui.add_space(MARGIN);
            });
        });
    ui.add_space(28.0);
}

fn upcoming_day(ui: &mut Ui, when: &str, list: &[&UpcomingView], actions: &mut Vec<Action>) {
    egui::Frame::new()
        .fill(theme::SURFACE)
        .corner_radius(10.0)
        .inner_margin(14.0)
        .show(ui, |ui| {
            ui.set_width(220.0);
            ui.vertical(|ui| {
                let color = if when == "Today" { ACCENT } else { theme::TEXT };
                ui.label(RichText::new(when).size(15.0).strong().color(color));
                ui.add_space(6.0);
                for episode in list {
                    let inner = ui.vertical(|ui| {
                        ui.add(
                            Label::new(RichText::new(&episode.title).size(14.0).color(theme::TEXT))
                                .truncate()
                                .selectable(false),
                        );
                        let line = episode.name.as_ref().map_or_else(
                            || episode.label.clone(),
                            |name| format!("{}  ·  {name}", episode.label),
                        );
                        ui.add(
                            Label::new(RichText::new(line).size(12.5).color(MUTED))
                                .truncate()
                                .selectable(false),
                        );
                        let status = if episode.have {
                            Some((Icon::Download, "In your library", theme::GOOD))
                        } else if episode.aired {
                            Some((Icon::Search, "Out now", theme::INFO))
                        } else {
                            None
                        };
                        if let Some((icon, text, color)) = status {
                            ui.label(
                                RichText::new(icons::with_label(icon, text))
                                    .size(12.0)
                                    .color(color),
                            );
                        }
                    });
                    let response = inner
                        .response
                        .interact(Sense::click())
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    if response.clicked() {
                        actions.push(Action::OpenLibraryTitle(episode.title_id.clone()));
                    }
                    ui.add_space(8.0);
                }
            });
        });
}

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
                ui.add_space(MARGIN);
                for title in titles {
                    let card = super::library::card_of(title);
                    let response = super::posters::card(ui, heading, &card);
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
                ui.add_space(MARGIN);
            });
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
    let image_bottom = super::posters::WIDTH.mul_add(1.5, card.top());
    let line = Rect::from_min_max(
        pos2(card.left(), image_bottom + 3.0),
        pos2(card.right(), image_bottom + 6.0),
    );
    theme::progress_line(ui, line, fraction, ACCENT);
}

/// A full-bleed cinematic banner: the backdrop across the window, fading into the
/// page, with the title and actions low on the left.
fn hero(ui: &mut Ui, show: &ShowView, actions: &mut Vec<Action>) {
    let width = ui.available_width();
    let height = (ui.ctx().content_rect().height() * 0.42).clamp(260.0, 520.0);
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    backdrop(ui, show, rect);
    let text = Rect::from_min_max(
        pos2(rect.left() + MARGIN, rect.bottom() - 190.0),
        pos2(rect.left() + (width * 0.5).max(420.0), rect.bottom() - 16.0),
    );
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(text)
            .layout(Layout::top_down(Align::Min)),
    );
    child.add(Label::new(RichText::new(&show.title).size(44.0).strong()).truncate());
    let meta = theme::meta_line(show);
    if !meta.is_empty() {
        child.label(RichText::new(meta).size(14.0).color(theme::TEXT_SOFT));
    }
    child.add_space(14.0);
    child.horizontal(|ui| {
        if theme::primary_button(ui, &theme::play_label(show)).clicked() {
            actions.push(Action::OpenAndPlay(show.id.clone()));
        }
        if theme::secondary_button(ui, &icons::with_label(Icon::Info, "More info")).clicked() {
            actions.push(Action::Open(show.id.clone()));
        }
    });
}
