//! Theater video stage, compact episode details bar, and collapsible right-hand
//! episode queue drawer.

use crate::ui::i18n::{t, tf};
use eframe::egui::{
    self, Align, Color32, FontId, Layout, Rect, RichText, Sense, Stroke, Ui, pos2, vec2,
};
use torrent::controller::{Command, EpisodeView, ShowView, Snapshot, StreamRequest, TitleList};
use torrent::library::{MOVIE_KEY, episode_key};

use super::Action;
use super::episode_tile;
use super::icons::{self, Icon};
use super::player_view::{self, VideoFrame};
use super::queue;
use super::stream_picker;
use super::theme::{self, ACCENT};

const DRAWER_W: f32 = 356.0;
const DETAILS_H: f32 = 96.0;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum DrawerTab {
    #[default]
    Episodes,
    Streams,
}

/// Edge-to-edge video stage + details bar on the left, optional episode queue on the right.
pub fn show(
    ui: &mut Ui,
    snap: &Snapshot,
    show: &ShowView,
    season: &mut Option<u32>,
    video: Option<&mut VideoFrame<'_>>,
    video_fresh_frame: bool,
    launching: Option<&mut super::launch::Launch>,
    stats_for_nerds: bool,
    actions: &mut Vec<Action>,
) {
    let open_id = egui::Id::NULL.with(("watch-drawer-open", &show.id));
    let tab_id = egui::Id::NULL.with(("watch-drawer-tab", &show.id));
    let drawer_open: bool = ui
        .data_mut(|d| d.get_temp(open_id))
        .unwrap_or(show.is_series);
    let drawer_tab: DrawerTab = ui.data_mut(|d| d.get_temp(tab_id)).unwrap_or_default();
    let effective_tab = if !show.is_series && drawer_tab == DrawerTab::Episodes {
        DrawerTab::Streams
    } else {
        drawer_tab
    };
    let full = ui.available_size();
    let show_drawer =
        drawer_open && full.x > 760.0 && (show.is_series || effective_tab == DrawerTab::Streams);
    let video_w = (full.x - if show_drawer { DRAWER_W } else { 0.0 }).max(320.0);
    let stage_h = (full.y - DETAILS_H).max(240.0);

    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);

        ui.allocate_ui(vec2(video_w, full.y), |ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                let frame = Rect::from_min_size(ui.cursor().min, vec2(video_w, stage_h));
                ui.painter().rect_filled(frame, 0, Color32::BLACK);
                let mut drew_video = false;
                if let Some(video) = video {
                    drew_video = true;
                    ui.scope(|ui| {
                        ui.set_clip_rect(frame.intersect(ui.clip_rect()));
                        // Wide enough for the panel: the player's Episodes button opens it.
                        video.episode_panel = show.is_series && full.x > 760.0;
                        let player_actions = player_view::show(
                            ui,
                            video,
                            vec2(video_w, stage_h),
                            player_view::Place::Page,
                        );
                        for act in player_actions {
                            if matches!(act, player_view::PlayerAction::ToggleEpisodePanel) {
                                let on_episodes =
                                    show_drawer && effective_tab == DrawerTab::Episodes;
                                ui.data_mut(|d| {
                                    d.insert_temp(open_id, !on_episodes);
                                    d.insert_temp(tab_id, DrawerTab::Episodes);
                                });
                            } else if matches!(act, player_view::PlayerAction::SwitchSource) {
                                ui.data_mut(|d| {
                                    d.insert_temp(open_id, true);
                                    d.insert_temp(tab_id, DrawerTab::Streams);
                                });
                            } else {
                                actions.push(Action::Video(act));
                            }
                        }
                    });
                }
                if let Some(launch) = launching {
                    if !drew_video {
                        ui.allocate_rect(frame, Sense::hover());
                    }
                    match super::launch::show_in_video_rect(
                        ui,
                        frame,
                        launch,
                        snap,
                        video_fresh_frame,
                        stats_for_nerds,
                    ) {
                        super::launch::Outcome::Wait => {}
                        super::launch::Outcome::ChooseStream => {
                            ui.data_mut(|d| {
                                d.insert_temp(open_id, true);
                                d.insert_temp(tab_id, DrawerTab::Streams);
                            });
                        }
                        super::launch::Outcome::Retry => actions.push(Action::RetryLaunch),
                        super::launch::Outcome::Finished => {
                            actions.push(Action::ClearLaunch);
                        }
                    }
                }
                details_bar(ui, snap, show, video_w, actions);
            });
        });

        if show_drawer {
            match effective_tab {
                DrawerTab::Episodes => episode_drawer(ui, snap, show, season, full.y, actions),
                DrawerTab::Streams => streams_drawer(ui, snap, show, full.y, actions),
            }
        }
    });
}

pub(super) fn details_bar(
    ui: &mut Ui,
    snap: &Snapshot,
    show: &ShowView,
    width: f32,
    actions: &mut Vec<Action>,
) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, DETAILS_H), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, 0, theme::bg());
    painter.line_segment(
        [rect.left_top(), rect.right_top()],
        Stroke::new(1.0, theme::border()),
    );

    let playing_ep = show.episodes.iter().find(|e| e.playing);
    let title_view = show
        .title_id
        .as_deref()
        .and_then(|tid| snap.titles.iter().find(|t| t.id == tid));

    let inner = rect.shrink2(vec2(24.0, 12.0));
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(Layout::left_to_right(Align::Center)),
    );

    // Right: Quick actions (Streams, Watchlist, Mark Watched).
    child.with_layout(Layout::right_to_left(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        if let Some(ep) = playing_ep {
            let watched = ep.watched;
            if theme::pill(
                ui,
                &icons::with_label(
                    Icon::CheckCheck,
                    if watched {
                        t("Watched")
                    } else {
                        t("Mark Watched")
                    },
                ),
                watched,
            )
            .clicked()
            {
                actions.push(set_watched(show, ep, !watched));
            }
        }
        if let Some(t) = title_view
            && theme::pill(
                ui,
                &icons::with_label(Icon::Bookmark, crate::ui::i18n::t("Watchlist")),
                t.watchlist,
            )
            .clicked()
        {
            actions.push(Action::Send(Command::SetTitleList {
                title: t.id.clone(),
                list: TitleList::Watchlist,
                on: !t.watchlist,
            }));
        }
        if show.title_id.is_some() {
            let open_id = egui::Id::NULL.with(("watch-drawer-open", &show.id));
            let tab_id = egui::Id::NULL.with(("watch-drawer-tab", &show.id));
            let is_open: bool = ui.data(|d| d.get_temp(open_id)).unwrap_or(false)
                && ui.data(|d| d.get_temp::<DrawerTab>(tab_id)) == Some(DrawerTab::Streams);
            if theme::pill(
                ui,
                &icons::with_label(Icon::ListVideo, t("Streams")),
                is_open,
            )
            .clicked()
            {
                if is_open {
                    ui.data_mut(|d| {
                        if show.is_series {
                            d.insert_temp(tab_id, DrawerTab::Episodes);
                        } else {
                            d.insert_temp(open_id, false);
                        }
                    });
                } else {
                    ui.data_mut(|d| {
                        d.insert_temp(open_id, true);
                        d.insert_temp(tab_id, DrawerTab::Streams);
                    });
                }
            }
        }

        // Left, in what the buttons leave: Title + badge + time left + overview.
        ui.add_space(16.0);
        let left = vec2(ui.available_width(), inner.height());
        ui.allocate_ui_with_layout(left, Layout::top_down(Align::Min), |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let heading = if show.is_series {
                    playing_ep.map_or_else(
                        || show.title.clone(),
                        |ep| {
                            let name = ep.title.as_deref().unwrap_or(&ep.file_name);
                            ep.episode
                                .map_or_else(|| name.to_owned(), |n| format!("{n}. {name}"))
                        },
                    )
                } else {
                    show.title.clone()
                };
                // In a small window the name needs all the room there is; the player
                // shows the time left as well.
                let roomy = left.x >= 380.0;
                let badges = if roomy { 170.0 } else { 0.0 };
                ui.scope(|ui| {
                    ui.set_max_width((left.x - badges).max(60.0));
                    ui.add(
                        egui::Label::new(
                            RichText::new(heading)
                                .size(17.0)
                                .strong()
                                .color(theme::text()),
                        )
                        .truncate(),
                    );
                });
                if let Some(ep) = playing_ep.filter(|_| roomy) {
                    if show.is_series {
                        egui::Frame::new()
                            .fill(theme::surface())
                            .corner_radius(theme::RADIUS_XS)
                            .inner_margin(vec2(7.0, 2.0))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(&ep.label)
                                        .font(FontId::monospace(11.0))
                                        .color(theme::muted()),
                                );
                            });
                    }
                    if ep.duration_secs > ep.position_secs && ep.duration_secs > 0.0 {
                        let left =
                            theme::format_time((ep.duration_secs - ep.position_secs).max(0.0));
                        ui.label(
                            RichText::new(tf(format!("{left} left")))
                                .font(FontId::monospace(11.5))
                                .color(ACCENT),
                        );
                    }
                }
            });

            // An early copy: say so where its story would be.
            if let Some(day) = playing_ep.and_then(|e| e.coming) {
                let when = torrent::calendar::label(day, torrent::calendar::today());
                let text = tf(format!(
                    "Not out until {when}. This copy may be a leak or a fake."
                ));
                ui.add(
                    egui::Label::new(RichText::new(text).size(12.5).color(theme::warn()))
                        .truncate(),
                );
                return;
            }
            let overview = playing_ep
                .and_then(|e| e.overview.as_deref())
                .filter(|o| !o.is_empty())
                .unwrap_or(show.overview.as_str());
            if !overview.is_empty() {
                egui::ScrollArea::vertical()
                    .id_salt(("watch-overview-scroll", &show.id))
                    .max_height(44.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(overview).size(12.5).color(theme::muted()),
                            )
                            .wrap(),
                        );
                    });
            }
        });
    });
}

fn episode_drawer(
    ui: &mut Ui,
    snap: &Snapshot,
    show: &ShowView,
    season: &mut Option<u32>,
    height: f32,
    actions: &mut Vec<Action>,
) {
    let (rect, _) = ui.allocate_exact_size(vec2(DRAWER_W, height), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, 0, theme::sidebar_bg());
    painter.line_segment(
        [rect.left_top(), rect.left_bottom()],
        Stroke::new(1.0, theme::border()),
    );

    // A stream torrent may contain only one episode; the queue belongs to the title.
    let title = snap
        .detail
        .title
        .as_ref()
        .filter(|t| Some(&t.id) == show.title_id.as_ref());
    if title.is_none() {
        load_title(ui, snap, show, actions);
    }
    let queue = queue::whole_series(snap, show);
    let show = &queue;
    let mut seasons: Vec<u32> = show.episodes.iter().filter_map(|e| e.season).collect();
    seasons.sort_unstable();
    seasons.dedup();
    let playing_season = show
        .episodes
        .iter()
        .find(|e| e.playing)
        .and_then(|e| e.season);
    let current_season = season
        .filter(|s| seasons.contains(s))
        .or(playing_season)
        .or_else(|| seasons.first().copied());
    *season = current_season;

    let visible: Vec<&EpisodeView> = current_season.map_or_else(
        || show.episodes.iter().collect(),
        |s| {
            show.episodes
                .iter()
                .filter(|e| e.season == Some(s))
                .collect()
        },
    );
    let watched = visible.iter().filter(|e| e.watched).count();

    let inner = rect.shrink2(vec2(16.0, 14.0));
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(Layout::top_down(Align::Min)),
    );
    // One line: the season with an arrow at each side, and how much is watched.
    let (head, _) = child.allocate_exact_size(vec2(inner.width(), HEAD), Sense::hover());
    let heading =
        current_season.map_or_else(|| t("Episodes").to_owned(), |s| tf(format!("Season {s}")));
    if seasons.len() > 1 {
        season_picker(&child, head, &heading, &seasons, current_season, season);
    } else {
        child.painter().text(
            pos2(head.left() + 2.0, head.center().y),
            egui::Align2::LEFT_CENTER,
            heading,
            FontId::new(16.0, theme::medium()),
            theme::text(),
        );
    }
    child.painter().text(
        pos2(head.right() - 2.0, head.center().y),
        egui::Align2::RIGHT_CENTER,
        tf(format!("{watched} of {} watched", visible.len())),
        FontId::proportional(12.5),
        theme::muted(),
    );
    child.add_space(10.0);

    egui::ScrollArea::vertical()
        .id_salt(("watch-drawer-scroll", &show.id))
        .auto_shrink([false, false])
        .show(&mut child, |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            // Leave a gutter on the right for the scroll bar, clear of the marks.
            let row_w = inner.width() - 14.0;
            for ep in &visible {
                if ep.file_id == queue::ELSEWHERE {
                    let mut pressed = Vec::new();
                    drawer_row(ui, show, ep, row_w, &mut pressed);
                    if !pressed.is_empty() {
                        actions.extend(play_elsewhere(snap, show, title, ep));
                    }
                } else {
                    drawer_row(ui, show, ep, row_w, actions);
                }
            }
        });
}

/// Marks `ep`, by its file, or by its number when it plays from no torrent.
fn set_watched(show: &ShowView, ep: &EpisodeView, watched: bool) -> Action {
    match (&show.title_id, ep.season.zip(ep.episode)) {
        (Some(title), Some((season, episode))) if ep.file_id == queue::ELSEWHERE => {
            Action::Send(Command::SetVideoWatched {
                title: title.clone(),
                video_key: Some(episode_key(season, episode)),
                watched,
            })
        }
        _ => Action::SetWatched {
            show: show.id.clone(),
            file_id: ep.file_id,
            watched,
        },
    }
}

/// Plays an episode the playing torrent doesn't hold: from the torrent on this
/// computer that does, or else from a stream looked for.
fn play_elsewhere(
    snap: &Snapshot,
    show: &ShowView,
    title: Option<&torrent::library::Title>,
    ep: &EpisodeView,
) -> Option<Action> {
    let key = ep.season.zip(ep.episode)?;
    if let Some((show, file_id)) = queue::copy_of(snap, show, key, title.is_none()) {
        return Some(Action::Play { show, file_id });
    }
    Some(Action::Send(Command::FindStreams(Box::new(
        StreamRequest {
            title: title?.clone(),
            video_key: episode_key(key.0, key.1),
            auto_play: true,
        },
    ))))
}

/// Asks once for the title of `show` when another one, or none, is loaded.
fn load_title(ui: &Ui, snap: &Snapshot, show: &ShowView, actions: &mut Vec<Action>) {
    let known = show
        .title_id
        .as_deref()
        .and_then(|id| snap.titles.iter().find(|t| t.id == id));
    let Some(title) = known else { return };
    let asked = egui::Id::NULL.with(("watch-title-asked", &title.id));
    if !ui.data_mut(|d| d.get_temp::<bool>(asked).unwrap_or(false)) {
        ui.data_mut(|d| d.insert_temp(asked, true));
        actions.push(Action::Send(Command::OpenTitle(Box::new(
            super::library::card_of(title),
        ))));
    }
}

fn streams_drawer(
    ui: &mut Ui,
    snap: &Snapshot,
    show: &ShowView,
    height: f32,
    actions: &mut Vec<Action>,
) {
    let (rect, _) = ui.allocate_exact_size(vec2(DRAWER_W, height), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, 0, theme::sidebar_bg());
    painter.line_segment(
        [rect.left_top(), rect.left_bottom()],
        Stroke::new(1.0, theme::border()),
    );

    let inner = rect.shrink2(vec2(16.0, 14.0));
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(Layout::top_down(Align::Min)),
    );

    let playing_ep = show.episodes.iter().find(|e| e.playing);
    let video_key = if show.is_series {
        playing_ep
            .and_then(|e| e.season.zip(e.episode))
            .map_or_else(|| MOVIE_KEY.to_owned(), |(s, e)| episode_key(s, e))
    } else {
        MOVIE_KEY.to_owned()
    };

    let Some(title) = snap
        .detail
        .title
        .as_ref()
        .filter(|t| Some(&t.id) == show.title_id.as_ref())
        .cloned()
    else {
        if let Some(t) = show
            .title_id
            .as_deref()
            .and_then(|tid| snap.titles.iter().find(|t| t.id == tid))
        {
            let asked_id = child.scope_id().with(("watch-title-asked", &t.id));
            if !child.data_mut(|d| d.get_temp::<bool>(asked_id).unwrap_or(false)) {
                child.data_mut(|d| d.insert_temp(asked_id, true));
                actions.push(Action::Send(Command::OpenTitle(Box::new(
                    super::library::card_of(t),
                ))));
            }
            child.spinner();
        } else {
            child.label(
                RichText::new(t("No alternative streams found for this file."))
                    .size(13.0)
                    .color(theme::muted()),
            );
        }
        return;
    };

    let request = StreamRequest {
        title: title.clone(),
        video_key: video_key.clone(),
        auto_play: false,
    };

    if snap.streams.title_id != title.id || snap.streams.video_key != video_key {
        let asked_id = child
            .scope_id()
            .with(("watch-streams-asked", &show.id, &video_key));
        let asked: bool = child.data_mut(|d| d.get_temp(asked_id)).unwrap_or(false);
        if !asked {
            child.data_mut(|d| d.insert_temp(asked_id, true));
            actions.push(Action::Send(Command::FindStreams(Box::new(
                request.clone(),
            ))));
        }
    }

    egui::ScrollArea::vertical()
        .id_salt(("watch-streams-scroll", &show.id))
        .auto_shrink([false, false])
        .show(&mut child, |ui| {
            stream_picker::show(ui, snap, &request, actions);
        });
}

fn drawer_row(
    ui: &mut Ui,
    show: &ShowView,
    ep: &EpisodeView,
    width: f32,
    actions: &mut Vec<Action>,
) {
    const ROW_H: f32 = 80.0;
    const THUMB_W: f32 = 112.0;
    const THUMB_H: f32 = 63.0;

    let (rect, response) = ui.allocate_exact_size(vec2(width, ROW_H), Sense::click());
    let response = crate::ui::access::button(response, &ep.label);
    let response = if ep.playing {
        response
    } else {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    };
    let hover = ui
        .ctx()
        .animate_bool_with_time(response.id, response.hovered(), theme::HOVER_SECS);
    let from = theme::mark(ui);
    let painter = ui.painter();

    if ep.playing {
        painter.rect_filled(rect, theme::RADIUS_MD, ACCENT.gamma_multiply(0.12));
    } else if hover > 0.0 {
        painter.rect_filled(
            rect,
            theme::RADIUS_MD,
            theme::surface_hover().gamma_multiply(hover),
        );
    }
    let faded = ep.watched && !ep.playing;

    // The still, dimmed once watched; what playing it means sits on top of it.
    let thumb = Rect::from_min_size(
        pos2(rect.left() + 8.0, rect.center().y - THUMB_H / 2.0),
        vec2(THUMB_W, THUMB_H),
    );
    let (top, bottom) = theme::title_colors(&format!("{}{}", show.title, ep.label));
    painter.rect_filled(thumb, theme::RADIUS_XS, bottom);
    match &ep.still_url {
        Some(url) => theme::paint_cover(ui, url, thumb, 16.0 / 9.0, 6),
        None => theme::vertical_gradient(ui, thumb.shrink(6.0), top, bottom),
    }
    let shade = if ep.playing || hover > 0.5 {
        110
    } else if faded {
        120
    } else {
        0
    };
    if shade > 0 {
        painter.rect_filled(thumb, theme::RADIUS_XS, Color32::from_black_alpha(shade));
    }
    let middle_icon = if ep.playing {
        Some((Icon::AudioLines, ACCENT))
    } else if hover > 0.5 {
        Some((Icon::Play, Color32::WHITE))
    } else {
        None
    };
    if let Some((icon, color)) = middle_icon {
        painter.text(
            thumb.center(),
            egui::Align2::CENTER_CENTER,
            icons::icon(icon),
            FontId::proportional(22.0),
            color,
        );
    }
    // How far it was watched, only while part-way through.
    let fraction = theme::episode_fraction(ep);
    if !ep.watched && fraction > 0.0 {
        let bar = Rect::from_min_max(
            pos2(thumb.left() + 6.0, thumb.bottom() - 7.0),
            pos2(thumb.right() - 6.0, thumb.bottom() - 4.0),
        );
        painter.rect_filled(bar, 2, theme::wash(60));
        painter.rect_filled(
            Rect::from_min_size(bar.min, vec2(bar.width() * fraction, bar.height())),
            2,
            ACCENT,
        );
    }

    // The name alone, wrapping to a second line in its own column, and under it
    // the episode number with its length (or what is left). Room is kept for the
    // mark on the right, so a long name never runs into it.
    let mark_w = 44.0;
    let text_left = thumb.right() + 12.0;
    let text_w = (rect.right() - mark_w - text_left).max(60.0);
    let strength = if faded { 0.6 } else { 1.0 };
    let name = ep.title.as_deref().unwrap_or(&ep.file_name);
    let mut job = egui::text::LayoutJob::single_section(
        name.to_owned(),
        egui::TextFormat::simple(
            FontId::proportional(14.0),
            theme::text().gamma_multiply(strength),
        ),
    );
    job.wrap.max_width = text_w;
    job.wrap.max_rows = 2;
    let title = painter.layout_job(job);
    let title_h = title.size().y;
    let meta = painter.layout_job(drawer_meta(ep, strength));
    let block_h = title_h + 4.0 + meta.size().y;
    let title_top = rect.center().y - block_h / 2.0;
    painter.galley(pos2(text_left, title_top), title, theme::text());
    painter.galley(
        pos2(text_left, title_top + title_h + 4.0),
        meta,
        theme::muted(),
    );

    // Watched, on disk, or how much is downloaded: the same marks as the player's menu.
    let mark = pos2(rect.right() - 16.0, rect.center().y);
    if faded {
        painter.text(
            mark,
            egui::Align2::CENTER_CENTER,
            icons::icon(Icon::Check),
            FontId::proportional(15.0),
            theme::good().gamma_multiply(0.7),
        );
    } else if !ep.playing {
        let faint = Stroke::new(2.0, theme::info().gamma_multiply(0.35));
        if ep.size > 0 && ep.downloaded >= ep.size && !ep.deleted {
            painter.circle_stroke(mark, 7.0, Stroke::new(2.0, theme::good()));
        } else {
            painter.circle_stroke(mark, 7.0, faint);
            if ep.size > 0 && ep.downloaded > 0 && !ep.deleted {
                #[expect(
                    clippy::cast_precision_loss,
                    clippy::cast_possible_truncation,
                    reason = "a share of a file size"
                )]
                let done = (ep.downloaded as f64 / ep.size as f64) as f32;
                player_view::progress_arc(
                    painter,
                    mark,
                    7.0,
                    done,
                    Stroke::new(2.0, theme::info()),
                );
            }
        }
    }

    theme::sink(ui, from, &response);
    if response.clicked() && !ep.playing {
        actions.push(Action::Play {
            show: show.id.clone(),
            file_id: ep.file_id,
        });
    }
}

/// The line under an episode's name in the panel: "Episode 6 · 42 min", with
/// what is left once started, and "Now playing" for the one on screen.
fn drawer_meta(ep: &EpisodeView, strength: f32) -> egui::text::LayoutJob {
    let length = if ep.duration_secs > 0.0 {
        Some(ep.duration_secs)
    } else {
        ep.runtime_mins.map(|m| f64::from(m) * 60.0)
    };
    let left = (!ep.watched && ep.position_secs > 0.0 && ep.duration_secs > 0.0).then(|| {
        tf(format!(
            "{} left",
            player_view::format_minutes(ep.duration_secs - ep.position_secs)
        ))
    });
    let time = left.or_else(|| length.map(player_view::format_minutes));
    let number = ep
        .episode
        .map_or_else(|| ep.label.clone(), |n| tf(format!("Episode {n}")));
    // The day it comes out takes the room of its length. For the one playing it
    // stands under the video.
    let coming = ep.coming.filter(|_| !ep.playing);
    let number = match ep.episode {
        Some(n) if coming.is_some() => format!("E{n}"),
        _ => number,
    };
    let font = FontId::proportional(12.0);
    let muted = egui::TextFormat::simple(
        font.clone(),
        theme::muted().gamma_multiply(strength.max(0.8)),
    );
    let mut job = egui::text::LayoutJob::default();
    if ep.playing {
        job.append(
            t("Now playing"),
            0.0,
            egui::TextFormat::simple(font, theme::text()),
        );
    } else {
        job.append(&number, 0.0, muted.clone());
    }
    if let Some(day) = coming {
        let soon = egui::TextFormat::simple(FontId::proportional(12.0), theme::warn());
        job.append(&format!("·  {}", episode_tile::coming(day)), 6.0, soon);
    } else if let Some(time) = time {
        job.append(&format!("·  {time}"), 6.0, muted);
    }
    job
}

/// How tall the line above the episodes is.
const HEAD: f32 = 34.0;

/// The season on show between two arrows, as one control at the left of
/// `head`; the season itself opens a menu of all of them.
fn season_picker(
    ui: &Ui,
    head: Rect,
    heading: &str,
    seasons: &[u32],
    current: Option<u32>,
    season: &mut Option<u32>,
) {
    let name = ui.painter().layout_no_wrap(
        format!("{heading}  {}", char::from(Icon::ChevronDown)),
        FontId::new(13.5, theme::medium()),
        theme::text(),
    );
    let middle = name.size().x + 20.0;
    let whole = Rect::from_min_size(head.min, vec2(HEAD.mul_add(2.0, middle), HEAD));
    ui.painter()
        .rect_filled(whole, theme::RADIUS_MD, theme::wash(14));
    let at = current.and_then(|cur| seasons.iter().position(|&s| s == cur));
    let previous = at.and_then(|i| i.checked_sub(1)).map(|i| seasons[i]);
    let next = at.and_then(|i| seasons.get(i + 1)).copied();
    let end = vec2(HEAD, HEAD);
    let left = Rect::from_min_size(whole.min, end);
    let right = Rect::from_min_size(whole.right_top() - vec2(HEAD, 0.0), end);
    for (place, icon, tip, to) in [
        (left, Icon::ChevronLeft, t("Previous season"), previous),
        (right, Icon::ChevronRight, t("Next season"), next),
    ] {
        if season_part(ui, place, tip, to.is_some()).clicked() && to.is_some() {
            *season = to;
        }
        ui.painter().text(
            place.center(),
            egui::Align2::CENTER_CENTER,
            icons::icon(icon),
            FontId::proportional(16.0),
            theme::text().gamma_multiply(if to.is_some() { 0.92 } else { 0.3 }),
        );
    }
    let centre = Rect::from_min_max(left.right_top(), right.left_bottom());
    let open = season_part(ui, centre, heading, true);
    ui.painter()
        .galley(centre.center() - name.size() / 2.0, name, theme::text());
    egui::Popup::menu(&open).width(150.0).show(|ui| {
        egui::ScrollArea::vertical()
            .max_height(420.0)
            .show(ui, |ui| {
                for &number in seasons {
                    let label = tf(format!("Season {number}"));
                    if ui
                        .selectable_label(current == Some(number), label)
                        .clicked()
                    {
                        *season = Some(number);
                    }
                }
            });
    });
}

/// One pressable part of the season control, lit under the pointer.
fn season_part(ui: &Ui, rect: Rect, name: &str, enabled: bool) -> egui::Response {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let response = ui.interact(rect, ui.scope_id().with(("season", name)), sense);
    let response = super::access::button(response, name);
    if !enabled {
        return response;
    }
    if response.hovered() {
        ui.painter()
            .rect_filled(rect, theme::RADIUS_MD, theme::wash(20));
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap() -> Snapshot {
        let show = |id: &str, season, episode, playing| ShowView {
            id: id.to_owned(),
            title_id: Some("tmdb:tv:1".to_owned()),
            is_series: true,
            episodes: vec![EpisodeView {
                season: Some(season),
                episode: Some(episode),
                size: 10,
                downloaded: 10,
                playing,
                ..EpisodeView::default()
            }],
            ..ShowView::default()
        };
        Snapshot {
            shows: vec![
                show("playing", 2, 1, true),
                show("second", 2, 2, false),
                show("third", 2, 3, false),
            ],
            now_playing: Some(("playing".to_owned(), 0)),
            ..Snapshot::default()
        }
    }

    /// One click on an episode in the panel plays it, though each is a torrent
    /// of its own and the title's page was never opened.
    #[test]
    fn a_click_plays_an_episode_of_another_torrent() {
        let snap = snap();
        let ctx = egui::Context::default();
        super::super::icons::install(&ctx);
        let mut season = None;
        let mut played = Vec::new();
        // The third row: under the heading, two rows and their gaps.
        let at = pos2(120.0, 292.0);
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        for events in [
            vec![],
            vec![egui::Event::PointerMoved(at)],
            vec![button(true)],
            vec![button(false)],
        ] {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(356.0, 600.0))),
                events,
                ..Default::default()
            };
            let mut frame = ctx.run_ui(input, |ui| {
                let mut actions = Vec::new();
                if let Some(show) = snap.shows.first() {
                    episode_drawer(ui, &snap, show, &mut season, 600.0, &mut actions);
                }
                played.extend(actions.into_iter().filter_map(|a| match a {
                    Action::Play { show, file_id } => Some((show, file_id)),
                    _ => None,
                }));
            });
            frame.textures_delta.clear();
        }
        assert_eq!(played, [("third".to_owned(), 0)]);
    }
}
