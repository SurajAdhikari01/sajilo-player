//! Home screen: a banner, then your own rows (Continue watching, Next up,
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

    let mut resume: Vec<&TitleView> = snap
        .titles
        .iter()
        .filter(|t| {
            t.up_next.as_ref().is_some_and(|n| n.resume)
                && !t.hidden_from_continue
                && (!offline || t.bytes_on_disk > 0)
        })
        .collect();
    resume.sort_by_key(|t| std::cmp::Reverse(t.last_watched_at));
    poster_row(ui, "Continue watching", &resume, true, actions);
    let mut next: Vec<&TitleView> = snap
        .titles
        .iter()
        .filter(|t| {
            t.up_next.as_ref().is_some_and(|n| !n.resume)
                && !t.hidden_from_continue
                && (!offline || t.bytes_on_disk > 0)
        })
        .collect();
    next.sort_by_key(|t| std::cmp::Reverse(t.last_watched_at));
    poster_row(ui, "Next up", &next, true, actions);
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
    poster_row(ui, "Your watchlist", &watchlist, false, actions);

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
    ui.add_space(48.0);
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
    poster_row(ui, heading, &owned, false, actions);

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
    super::carousel::show(ui, "upcoming", 14.0, 40.0, |ui| {
        for (when, list) in days.iter().take(14) {
            upcoming_day(ui, when, list, actions);
        }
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

/// A row of posters. `continuing` rows (Continue watching, Next up) let the
/// viewer take a title off them from its right-click menu.
fn poster_row(
    ui: &mut Ui,
    heading: &str,
    titles: &[&TitleView],
    continuing: bool,
    actions: &mut Vec<Action>,
) {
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
            if continuing {
                response.context_menu(|ui| {
                    if ui
                        .button(icons::with_label(
                            Icon::EyeOff,
                            "Remove from Continue watching",
                        ))
                        .on_hover_text("It comes back when you play it again")
                        .clicked()
                    {
                        actions.push(Action::Send(
                            torrent::controller::Command::HideFromContinue(title.id.clone()),
                        ));
                        ui.close();
                    }
                });
            }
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
