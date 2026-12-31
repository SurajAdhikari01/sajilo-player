//! Title page: a backdrop banner (or the playing video) with what is playing,
//! the episodes as a grid of stills, and the stream's details folded away.

use crate::ui::i18n::{t, tf};
use eframe::egui::{
    self, Align, Color32, FontId, Label, Layout, Rect, RichText, Sense, Ui, pos2, vec2,
};
use torrent::controller::{EpisodeView, ShowView, Snapshot};

use super::Action;
use super::charts::{self, Series};
use super::episode_tile;
use super::home::{backdrop, banner_text};
use super::icons::{self, Icon};
use super::player_view::VideoFrame;
use super::theme::{self, ACCENT, MARGIN};
use crate::thumbnails::Thumbnailer;

pub fn show(
    ui: &mut Ui,
    snap: &Snapshot,
    show: &ShowView,
    season: &mut Option<u32>,
    video: Option<&mut VideoFrame<'_>>,
    thumbs: &Thumbnailer,
    actions: &mut Vec<Action>,
) {
    let playing = video.is_some();
    if let Some(video) = video {
        let fresh = video.texture.is_some();
        super::watch_view::show(
            ui,
            snap,
            show,
            season,
            Some(video),
            fresh,
            None,
            false,
            actions,
        );
        return;
    }
    banner(ui, show, actions);

    if let Some(error) = &show.load_error {
        load_failed(ui, show, error, actions);
        return;
    }
    if show.loading {
        loading_status(ui, show);
        return;
    }
    if show.episodes.is_empty() {
        ui.horizontal(|ui| {
            ui.add_space(MARGIN);
            ui.label(
                RichText::new(t("This torrent has no playable video files.")).color(theme::muted()),
            );
        });
        return;
    }

    ui.add_space(12.0);
    // While playing, the episode column beside the video lists them.
    if show.is_series && !playing {
        episodes(ui, snap, show, season, thumbs, actions);
    } else if !show.is_series
        && !playing
        && let Some((film, extras)) = show.episodes.split_first()
    {
        movie_files(ui, snap, show, t("Your copy"), &[film], thumbs, actions);
        if !extras.is_empty() {
            ui.add_space(28.0);
            let extras: Vec<&EpisodeView> = extras.iter().collect();
            movie_files(ui, snap, show, t("Extras"), &extras, thumbs, actions);
        }
    }
    other_streams(ui, snap, show, actions);
    ui.add_space(28.0);
    stream_details(ui, show);
    ui.add_space(40.0);
}

/// A section's title, with a muted line under it when there is one.
fn section_heading(ui: &mut Ui, title: &str, subtitle: &str) {
    ui.label(
        RichText::new(title)
            .size(22.0)
            .strong()
            .color(theme::text()),
    );
    if !subtitle.is_empty() {
        ui.add_space(2.0);
        ui.label(RichText::new(subtitle).size(13.0).color(theme::muted()));
    }
}

/// Every other way to watch the video last searched for this title, to switch
/// to one: what add-ons and indexers found when it started playing.
fn other_streams(ui: &mut Ui, snap: &Snapshot, show: &ShowView, actions: &mut Vec<Action>) {
    let streams = &snap.streams;
    let Some(title_id) = show.title_id.as_deref() else {
        return;
    };
    if streams.title_id != title_id || (streams.candidates.is_empty() && !streams.loading) {
        return;
    }
    let Some(title) = snap.detail.title.as_ref().filter(|t| t.id == title_id) else {
        return;
    };
    let request = torrent::controller::StreamRequest {
        title: title.clone(),
        video_key: streams.video_key.clone(),
        auto_play: false,
    };
    let width = 2.0f32.mul_add(-MARGIN, ui.available_width());
    ui.add_space(28.0);
    ui.horizontal(|ui| {
        ui.add_space(MARGIN);
        ui.vertical(|ui| {
            ui.set_max_width(width);
            section_heading(
                ui,
                t("Other versions"),
                t("Switch if this one is slow or doesn't look right."),
            );
            ui.add_space(12.0);
            super::stream_picker::show(ui, snap, &request, actions);
        });
    });
}

/// The torrent's numbers, folded into one bar with a summary until opened.
fn stream_details(ui: &mut Ui, show: &ShowView) {
    let id = ui.scope_id().with(("stream-details", &show.id));
    let open = ui.ctx().data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    let width = 2.0f32.mul_add(-MARGIN, ui.available_width());
    let focus = show
        .episodes
        .iter()
        .find(|e| e.playing)
        .or_else(|| theme::next_episode(show))
        .or_else(|| show.episodes.first());
    let mut summary = Vec::new();
    if let Some(ep) = focus.filter(|e| e.size > 0) {
        summary.push(tf(format!(
            "{:.0}% downloaded",
            theme::ratio(ep.downloaded, ep.size) * 100.0
        )));
    }
    summary.push(match show.peers {
        1 => "1 peer".to_owned(),
        n => tf(format!("{n} peers")),
    });
    summary.push(format!(
        "↓ {:.1}  ↑ {:.1} MiB/s",
        show.down_mibps, show.up_mibps
    ));
    let clicked = ui
        .horizontal(|ui| {
            ui.add_space(MARGIN);
            let (rect, response) = ui.allocate_exact_size(vec2(width, 58.0), Sense::click());
            let response = crate::ui::access::button(response, t("Activity"));
            let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
            let hover =
                ui.ctx()
                    .animate_bool_with_time(response.id, response.hovered(), theme::HOVER_SECS);
            let painter = ui.painter();
            painter.rect_filled(
                rect,
                theme::RADIUS_LG,
                theme::surface().lerp_to_gamma(theme::surface_hover(), hover),
            );
            painter.text(
                pos2(rect.left() + 20.0, rect.center().y),
                egui::Align2::LEFT_CENTER,
                icons::icon(Icon::Gauge),
                FontId::proportional(17.0),
                theme::muted(),
            );
            let title = painter.layout_no_wrap(
                t("Stream details").to_owned(),
                FontId::proportional(15.0),
                theme::text(),
            );
            let title_width = title.size().x;
            painter.galley(
                pos2(rect.left() + 46.0, rect.center().y - title.size().y / 2.0),
                title,
                theme::text(),
            );
            painter.with_clip_rect(rect.shrink(10.0)).text(
                pos2(rect.left() + 46.0 + title_width + 18.0, rect.center().y),
                egui::Align2::LEFT_CENTER,
                summary.join("   ·   "),
                FontId::proportional(13.0),
                theme::muted(),
            );
            painter.text(
                pos2(rect.right() - 22.0, rect.center().y),
                egui::Align2::CENTER_CENTER,
                icons::icon(if open {
                    Icon::ChevronUp
                } else {
                    Icon::ChevronDown
                }),
                FontId::proportional(17.0),
                theme::text_soft(),
            );
            response.clicked()
        })
        .inner;
    if clicked {
        ui.ctx().data_mut(|d| d.insert_temp(id, !open));
    }
    if open {
        ui.add_space(12.0);
        under_the_hood(ui, show);
    }
}

/// What the torrent engine is doing: headline numbers, the piece map of the episode
/// in focus, and swarm history.
fn under_the_hood(ui: &mut Ui, show: &ShowView) {
    let width = 2.0f32.mul_add(-MARGIN, ui.available_width());
    let focus = theme::next_episode(show).or_else(|| show.episodes.first());
    let latest = show.history.last().copied().unwrap_or_default();
    ui.horizontal(|ui| {
        ui.add_space(MARGIN);
        ui.vertical(|ui| {
            ui.set_max_width(width);
            // Headline numbers.
            let gap = 12.0;
            let tile_width = 3.0f32.mul_add(-gap, width) / 4.0;
            let downloaded = focus.map_or_else(|| (String::from("—"), String::new()), |ep| {
                let pct = if ep.size == 0 { 0.0 } else { ep.downloaded as f64 / ep.size as f64 * 100.0 };
                (format!("{pct:.0}%"), tf(format!("{} of {}", theme::format_bytes(ep.downloaded), theme::format_bytes(ep.size))))
            });
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                stat_tile(ui, tile_width, t("Downloaded"), &downloaded.0, &downloaded.1, ACCENT);
                stat_tile(ui, tile_width, t("Download"), &format!("{:.1}", latest.down_mibps), "MiB/s", ACCENT);
                stat_tile(ui, tile_width, t("Upload"), &format!("{:.1}", latest.up_mibps), "MiB/s", upload());
                let seeders = if show.peers == 0 { String::from("no seeders") } else { format!("{} seeding", show.seeders) };
                stat_tile(ui, tile_width, t("Peers"), &show.peers.to_string(), &format!("{seeders} · {} known", show.seen), theme::good());
            });
            ui.add_space(gap);

            if let Some(ep) = focus {
                panel(ui, width, |ui, inner| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(t("Pieces")).size(14.0).strong());
                        ui.label(RichText::new(&ep.label).size(13.0).color(theme::muted()));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ep.piece_count > 0 {
                                ui.label(RichText::new(format!("{} × {}", ep.piece_count, theme::format_bytes(u64::from(ep.piece_len)))).size(12.0).color(theme::muted()));
                            }
                        });
                    });
                    ui.add_space(10.0);
                    if ep.pieces.is_empty() {
                        ui.label(RichText::new(if show.is_series { t("The piece map appears while this episode is downloading or playing.") } else { t("The piece map appears while this movie is downloading or playing.") }).size(13.0).color(theme::muted()));
                    } else {
                        charts::piece_grid(ui, &ep.pieces, ep.read_head, inner);
                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            legend(ui, ACCENT, t("Downloaded"));
                            legend(ui, charts::empty(), t("Missing"));
                            legend(ui, theme::ink(255), t("Player position"));
                        });
                    }
                });
                ui.add_space(gap);
            }

            let history = &show.history;
            let half = (width - gap) / 2.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                charts::line_chart(
                    ui,
                    t("Speed"),
                    half,
                    190.0,
                    torrent::controller::HISTORY_SECS,
                    &[
                        Series { name: "Down", color: ACCENT, values: history.iter().map(|h| h.down_mibps).collect() },
                        Series { name: "Up", color: upload(), values: history.iter().map(|h| h.up_mibps).collect() },
                    ],
                    "MiB/s",
                );
                charts::line_chart(
                    ui,
                    "Swarm",
                    half,
                    190.0,
                    torrent::controller::HISTORY_SECS,
                    &[
                        Series { name: t("Peers"), color: theme::good(), values: history.iter().map(|h| f64::from(h.peers)).collect() },
                        Series { name: "Seeders", color: ACCENT, values: history.iter().map(|h| f64::from(h.seeders)).collect() },
                        Series { name: t("Connecting"), color: theme::muted(), values: history.iter().map(|h| f64::from(h.connecting)).collect() },
                    ],
                    "",
                );
            });
        });
    });
}

/// Colour for upload figures.
fn upload() -> Color32 {
    theme::info()
}

/// A rounded surface with padding; `add` gets the inner width.
fn panel(ui: &mut Ui, width: f32, add: impl FnOnce(&mut Ui, f32)) {
    let padding = 18.0;
    egui::Frame::new()
        .fill(theme::surface())
        .corner_radius(theme::RADIUS_LG)
        .inner_margin(padding)
        .show(ui, |ui| {
            let inner = 2.0f32.mul_add(-padding, width);
            ui.set_width(inner);
            add(ui, inner);
        });
}

/// A small card with a caption, a big value and a muted note.
fn stat_tile(ui: &mut Ui, width: f32, caption: &str, value: &str, note: &str, accent: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, 86.0), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, theme::RADIUS_LG, theme::surface());
    painter.circle_filled(pos2(rect.left() + 20.0, rect.top() + 22.0), 3.5, accent);
    painter.text(
        pos2(rect.left() + 30.0, rect.top() + 22.0),
        egui::Align2::LEFT_CENTER,
        caption,
        FontId::proportional(12.0),
        theme::muted(),
    );
    let value_galley =
        painter.layout_no_wrap(value.to_owned(), FontId::proportional(26.0), theme::text());
    let value_pos = pos2(
        rect.left() + 16.0,
        rect.bottom() - 18.0 - value_galley.size().y,
    );
    let value_width = value_galley.size().x;
    painter.galley(value_pos, value_galley, theme::text());
    painter.with_clip_rect(rect.shrink(8.0)).text(
        pos2(value_pos.x + value_width + 8.0, rect.bottom() - 24.0),
        egui::Align2::LEFT_BOTTOM,
        note,
        FontId::proportional(12.0),
        theme::muted(),
    );
}

fn legend(ui: &mut Ui, color: Color32, text: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(8.0, 14.0), Sense::hover());
    ui.painter().circle_filled(rect.center(), 4.0, color);
    ui.label(RichText::new(text).size(12.0).color(theme::muted()));
    ui.add_space(10.0);
}

/// A round icon-only button with a tooltip.
fn round_button(ui: &mut Ui, icon: Icon, tip: &str) -> egui::Response {
    let (rect, _) = ui.allocate_exact_size(vec2(42.0, 42.0), Sense::hover());
    episode_tile::round_toggle(ui, rect, icon, false, tip)
}

/// "41 min", from the episode's listed runtime or the length the player saw.
fn runtime_label(ep: &EpisodeView) -> Option<String> {
    episode_tile::runtime(
        ep.runtime_mins
            .unwrap_or_else(|| episode_tile::minutes(ep.duration_secs)),
    )
}

/// What loading the torrent is doing: fetching it, or checking the files on disk
/// with a bar for how far along it is.
fn loading_status(ui: &mut Ui, show: &ShowView) {
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        ui.add_space(MARGIN);
        let text = show.check_progress.map_or_else(
            || t("Loading…").to_owned(),
            |p| tf(format!("Checking files on disk…  {:.0}%", p * 100.0)),
        );
        ui.label(RichText::new(text).color(theme::muted()));
    });
    if let Some(progress) = show.check_progress {
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.add_space(MARGIN);
            ui.add(
                egui::ProgressBar::new(progress)
                    .desired_width(320.0)
                    .desired_height(6.0)
                    .fill(ACCENT),
            );
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.add_space(MARGIN);
            ui.label(
                RichText::new(t("What is on disk plays once the check finishes."))
                    .size(12.5)
                    .color(theme::muted()),
            );
        });
    }
}

/// Loading the torrent failed: why, and a button to try again.
fn load_failed(ui: &mut Ui, show: &ShowView, error: &str, actions: &mut Vec<Action>) {
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.add_space(MARGIN);
        ui.label(
            RichText::new(icons::with_label(
                Icon::TriangleAlert,
                t("Couldn't load this torrent"),
            ))
            .size(15.0)
            .color(theme::error()),
        );
    });
    ui.horizontal(|ui| {
        ui.add_space(MARGIN);
        ui.add(Label::new(RichText::new(error).color(theme::muted())).wrap());
    });
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        ui.add_space(MARGIN);
        if theme::primary_button(ui, &icons::with_label(Icon::RotateCw, t("Retry"))).clicked() {
            actions.push(Action::Send(torrent::controller::Command::RetryLoad(
                show.id.clone(),
            )));
        }
    });
}

fn banner(ui: &mut Ui, show: &ShowView, actions: &mut Vec<Action>) {
    let height = (ui.available_width() * 0.38).clamp(300.0, 460.0);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    backdrop(ui, show, rect);

    let back = Rect::from_min_size(rect.min + vec2(MARGIN - 8.0, 16.0), vec2(90.0, 34.0));
    if ui
        .place(
            back,
            egui::Button::new(
                RichText::new(icons::with_label(Icon::ArrowLeft, t("Back"))).size(15.0),
            )
            .fill(Color32::from_black_alpha(120)),
        )
        .clicked()
    {
        actions.push(Action::Home);
    }

    let width = (rect.width() * 0.5).clamp(320.0, 620.0);
    let content = Rect::from_min_size(
        pos2(rect.left() + MARGIN, height.mul_add(0.24, rect.top())),
        vec2(width, height * 0.76),
    );
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(content)
            .layout(Layout::top_down(Align::Min)),
    );
    banner_text(&mut child, show, 4, 52.0);
    child.add_space(14.0);
    child.horizontal(|ui| {
        if !show.loading
            && theme::primary_button(ui, &theme::play_label(show)).clicked()
            && let Some(ep) = theme::next_episode(show).or_else(|| show.episodes.first())
        {
            actions.push(Action::Play {
                show: show.id.clone(),
                file_id: ep.file_id,
            });
        }
        if round_button(ui, Icon::Trash2, t("Remove from library")).clicked() {
            actions.push(Action::ConfirmRemove(show.id.clone()));
        }
    });
    // How much is left of what Play resumes, and the download only while it runs.
    let mut notes = Vec::new();
    if let Some(ep) = theme::next_episode(show)
        .filter(|e| e.position_secs > 15.0 && !e.watched && e.duration_secs > e.position_secs)
    {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "minutes left of a video"
        )]
        let left = ((ep.duration_secs - ep.position_secs) / 60.0).ceil() as u32;
        notes.push(tf(format!("{left} min left")));
    }
    if show.down_mibps >= 0.05 {
        notes.push(tf(format!(
            "Downloading  ↓ {:.1} MiB/s from {} peers",
            show.down_mibps, show.peers
        )));
    }
    if let Some(error) = &show.error {
        notes.push(error.clone());
    }
    if !notes.is_empty() {
        child.add_space(10.0);
        child.label(
            RichText::new(notes.join("   ·   "))
                .size(13.0)
                .color(theme::text_soft()),
        );
    }
}

fn episodes(
    ui: &mut Ui,
    snap: &Snapshot,
    show: &ShowView,
    season: &mut Option<u32>,
    thumbs: &Thumbnailer,
    actions: &mut Vec<Action>,
) {
    let seasons = theme::seasons(show);
    let current = season
        .filter(|s| seasons.contains(s))
        .or_else(|| theme::next_episode(show).map(|e| e.season.unwrap_or(1)))
        .or_else(|| seasons.first().copied())
        .unwrap_or(1);
    let in_season: Vec<&EpisodeView> = show
        .episodes
        .iter()
        .filter(|e| e.season.unwrap_or(1) == current)
        .collect();
    let watched = in_season.iter().filter(|e| e.watched).count();
    if let Some(picked) = season_header(ui, &seasons, current, watched, in_season.len(), None) {
        *season = Some(picked);
    }
    let up_next = theme::next_episode(show).map(|e| e.file_id);
    episode_tile::grid(ui, &in_season, |ui, ep, width| {
        let tile = tile_for(ui, snap, show, ep, up_next == Some(ep.file_id), thumbs);
        episode_clicked(show, ep, episode_tile::show(ui, &tile, width), actions);
    });
}

/// "Episodes", the season pills and how many of the season are watched, at the
/// page margin. Returns the season picked.
pub fn season_header(
    ui: &mut Ui,
    seasons: &[u32],
    current: u32,
    watched: usize,
    total: usize,
    list_view: Option<&mut bool>,
) -> Option<u32> {
    let mut picked = None;
    let full = 2.0f32.mul_add(-MARGIN, ui.available_width());
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
    let row = Rect::from_min_size(pos2(rect.left() + MARGIN, rect.top()), vec2(full, 40.0));
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(row)
            .layout(Layout::left_to_right(Align::Center)),
    );
    child.label(theme::display(t("Episodes"), 22.0, theme::semibold()).color(theme::text()));
    if seasons.len() > 1 {
        child.add_space(16.0);
        let labels: Vec<String> = seasons
            .iter()
            .map(|s| {
                if *s == current {
                    tf(format!("Season {s}"))
                } else {
                    format!("S{s}")
                }
            })
            .collect();
        let selected = seasons.iter().position(|s| *s == current).unwrap_or(0);
        // Leave room on the right for "n of m watched" and the view toggle.
        let right = if list_view.is_some() { 230.0 } else { 140.0 };
        let room = child.available_width() - right;
        let pad = 2.0f32.mul_add(child.spacing().button_padding.x, 2.0);
        let needed = labels.iter().fold(6.0, |sum, label| {
            let galley = child.painter().layout_no_wrap(
                label.clone(),
                egui::FontId::proportional(14.0),
                theme::text(),
            );
            sum + galley.size().x + pad
        });
        if needed <= room {
            let season_tabs_id = child.scope_id().with("season-tabs");
            if let Some(idx) = theme::segmented_tabs(
                &mut child,
                season_tabs_id,
                &labels,
                selected,
                false,
                false,
                0.0,
                theme::CONTROL_H,
            ) {
                picked = Some(seasons[idx]);
            }
        } else {
            // Too many seasons for pills: one picker, as Netflix and Plex do.
            theme::control_style(&mut child);
            egui::ComboBox::from_id_salt(child.scope_id().with("season-pick"))
                .selected_text(RichText::new(tf(format!("Season {current}"))).size(14.0))
                .height(420.0)
                .show_ui(&mut child, |ui| {
                    for &number in seasons {
                        if ui
                            .selectable_label(number == current, tf(format!("Season {number}")))
                            .clicked()
                        {
                            picked = Some(number);
                        }
                    }
                });
        }
    }
    child.with_layout(Layout::right_to_left(Align::Center), |ui| {
        if let Some(is_list) = list_view {
            let labels = [icons::icon(Icon::List), icons::icon(Icon::LayoutGrid)];
            let selected = usize::from(!*is_list);
            if let Some(idx) = theme::segmented_tabs(
                ui,
                ui.scope_id().with("ep-view-tabs"),
                &labels,
                selected,
                false,
                false,
                34.0,
                theme::CONTROL_H,
            ) {
                *is_list = idx == 0;
            }
            ui.add_space(12.0);
        }
        if total > 0 {
            ui.label(
                RichText::new(tf(format!("{watched} of {total} watched")))
                    .size(12.5)
                    .color(theme::muted()),
            );
        }
    });
    ui.add_space(14.0);
    picked
}

/// How a tile shows one of the torrent's episodes.
fn tile_for<'a>(
    ui: &Ui,
    snap: &Snapshot,
    show: &'a ShowView,
    ep: &'a EpisodeView,
    up_next: bool,
    thumbs: &Thumbnailer,
) -> episode_tile::Tile<'a> {
    // TMDB's still when there is one; else a frame grabbed from the downloaded start.
    let still = ep.still_url.clone().or_else(|| {
        start_downloaded(&ep.pieces)
            .then(|| thumbs.request(&ep.stream_url, STILL_AT_SECS, ui.ctx()))
            .flatten()
            .map(|path| crate::artwork::file_uri(&path))
    });
    let mut details = Vec::new();
    if ep.playing || (ep.position_secs > 15.0 && !ep.watched && ep.duration_secs > 0.0) {
        details.push(format!(
            "{} / {}",
            theme::format_time(ep.position_secs),
            theme::format_time(ep.duration_secs)
        ));
    } else {
        details.extend(runtime_label(ep));
    }
    details.extend(ep.aired.as_deref().and_then(episode_tile::aired));
    let state = if ep.coming.is_some() {
        ep.coming
            .map(|day| (episode_tile::coming(day), theme::warn()))
    } else if ep.playing || ep.deleted {
        None
    } else if ep.size > 0 && ep.downloaded >= ep.size {
        Some((t("Downloaded").to_owned(), theme::good()))
    } else if ep.wanted {
        Some((
            tf(format!(
                "Downloading {:.0}%",
                theme::ratio(ep.downloaded, ep.size) * 100.0
            )),
            ACCENT,
        ))
    } else {
        None
    };
    let spoiler_hidden =
        show.is_series && !ep.watched && !ep.playing && snap.settings.spoiler_shield;
    let named = ep.title.is_some() && !(spoiler_hidden && snap.settings.spoiler_hide_titles);
    let fallback_name = ep
        .episode
        .map_or_else(|| ep.label.clone(), |n| tf(format!("Episode {n}")));
    episode_tile::Tile {
        still,
        artwork: show.backdrop_url.as_deref().or(show.poster_url.as_deref()),
        show: &show.title,
        number: ep.episode.filter(|_| named),
        name: if named {
            ep.title.clone().unwrap_or(fallback_name)
        } else {
            fallback_name
        },
        details,
        state,
        overview: ep.overview.as_deref(),
        progress: theme::episode_fraction(ep),
        watched: ep.watched,
        playing: ep.playing,
        up_next,
        selected: false,
        can_delete: !ep.deleted && ep.downloaded > 0 && !ep.playing,
        tip: None,
        spoiler_hidden,
    }
}

/// Acts on a click on one of the torrent's episode tiles.
fn episode_clicked(
    show: &ShowView,
    ep: &EpisodeView,
    clicked: episode_tile::Clicked,
    actions: &mut Vec<Action>,
) {
    use episode_tile::Clicked;
    match clicked {
        Clicked::Play => actions.push(Action::Play {
            show: show.id.clone(),
            file_id: ep.file_id,
        }),
        Clicked::ToggleWatched => actions.push(Action::SetWatched {
            show: show.id.clone(),
            file_id: ep.file_id,
            watched: !ep.watched,
        }),
        Clicked::Delete => actions.push(Action::DeleteEpisode {
            show: show.id.clone(),
            file_id: ep.file_id,
        }),
        Clicked::Streams | Clicked::Nothing => {}
    }
}

/// For a movie: its file, or the extras beside it, as tiles with their download
/// state and progress.
fn movie_files(
    ui: &mut Ui,
    snap: &Snapshot,
    show: &ShowView,
    heading: &str,
    files: &[&EpisodeView],
    thumbs: &Thumbnailer,
    actions: &mut Vec<Action>,
) {
    ui.horizontal(|ui| {
        ui.add_space(MARGIN);
        section_heading(ui, heading, "");
    });
    ui.add_space(14.0);
    episode_tile::grid(ui, files, |ui, ep, width| {
        let tile = tile_for(ui, snap, show, ep, false, thumbs);
        episode_clicked(
            show,
            ep,
            episode_tile::show(ui, &tile, width.min(460.0)),
            actions,
        );
    });
}

/// Seconds into an episode its still frame is taken from.
const STILL_AT_SECS: f64 = 90.0;

/// The first part of the file is on disk, so a still can be grabbed without downloading.
fn start_downloaded(pieces: &[u8]) -> bool {
    let head = pieces.len().div_ceil(6).max(1);
    pieces.len() >= 2 && pieces.iter().take(head).all(|&p| p == u8::MAX)
}
