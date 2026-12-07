//! Theater video stage, compact episode details bar, and collapsible right-hand
//! episode queue drawer.

use eframe::egui::{
    self, Align, Color32, FontId, Layout, Rect, RichText, Sense, Stroke, Ui, pos2, vec2,
};
use torrent::controller::{Command, EpisodeView, ShowView, Snapshot, StreamRequest, TitleList};
use torrent::library::{MOVIE_KEY, episode_key};

use super::Action;
use super::icons::{self, Icon};
use super::player_view::{self, VideoFrame};
use super::stream_picker;
use super::theme::{self, ACCENT, BORDER, MUTED, SURFACE, SURFACE_HIGHEST, SURFACE_HOVER, TEXT};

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
                        let player_actions = player_view::show(
                            ui,
                            video,
                            vec2(video_w, stage_h),
                            player_view::Place::Page,
                        );
                        for act in player_actions {
                            if matches!(act, player_view::PlayerAction::SwitchSource) {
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

fn details_bar(
    ui: &mut Ui,
    snap: &Snapshot,
    show: &ShowView,
    width: f32,
    actions: &mut Vec<Action>,
) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, DETAILS_H), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, 0, theme::BG);
    painter.line_segment(
        [rect.left_top(), rect.right_top()],
        Stroke::new(1.0, BORDER),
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

    // Left: Title + badge + time left + 1-line overview.
    let left_w = (inner.width() - 320.0).max(180.0);
    child.allocate_ui(vec2(left_w, inner.height()), |ui| {
        ui.vertical(|ui| {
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
                ui.label(RichText::new(heading).size(17.0).strong().color(TEXT));
                if let Some(ep) = playing_ep {
                    if show.is_series {
                        egui::Frame::new()
                            .fill(SURFACE)
                            .corner_radius(5)
                            .inner_margin(vec2(7.0, 2.0))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(&ep.label)
                                        .font(FontId::monospace(11.0))
                                        .color(MUTED),
                                );
                            });
                    }
                    if ep.duration_secs > ep.position_secs && ep.duration_secs > 0.0 {
                        let left =
                            theme::format_time((ep.duration_secs - ep.position_secs).max(0.0));
                        ui.label(
                            RichText::new(format!("{left} left"))
                                .font(FontId::monospace(11.5))
                                .color(ACCENT),
                        );
                    }
                }
            });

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
                            egui::Label::new(RichText::new(overview).size(12.5).color(MUTED))
                                .wrap(),
                        );
                    });
            }
        });
    });

    // Right: Quick actions (Streams, Watchlist, Mark Watched).
    child.with_layout(Layout::right_to_left(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        if let Some(ep) = playing_ep {
            let watched = ep.watched;
            if theme::pill(
                ui,
                &icons::with_label(
                    Icon::CheckCheck,
                    if watched { "Watched" } else { "Mark Watched" },
                ),
                watched,
            )
            .clicked()
            {
                actions.push(Action::SetWatched {
                    show: show.id.clone(),
                    file_id: ep.file_id,
                    watched: !watched,
                });
            }
        }
        if let Some(t) = title_view
            && theme::pill(
                ui,
                &icons::with_label(Icon::Bookmark, "Watchlist"),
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
            if theme::pill(ui, &icons::with_label(Icon::ListVideo, "Streams"), is_open).clicked() {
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
    painter.rect_filled(rect, 0, theme::SIDEBAR_BG);
    painter.line_segment(
        [rect.left_top(), rect.left_bottom()],
        Stroke::new(1.0, BORDER),
    );

    // A stream torrent may contain only one episode; the queue belongs to the title.
    let title = snap
        .detail
        .title
        .as_ref()
        .filter(|t| Some(&t.id) == show.title_id.as_ref());
    let mut queue = show.clone();
    if let (Some(meta), Some(template)) = (
        title.and_then(|t| t.metadata.as_ref()),
        show.episodes.first(),
    ) {
        for episode in &meta.episodes {
            if queue
                .episodes
                .iter()
                .any(|e| e.season == Some(episode.season) && e.episode == Some(episode.episode))
            {
                continue;
            }
            let mut entry = template.clone();
            entry.file_id = usize::MAX;
            entry.label = format!("S{:02}E{:02}", episode.season, episode.episode);
            entry.file_name.clone_from(&episode.name);
            entry.title = Some(episode.name.clone());
            entry.season = Some(episode.season);
            entry.episode = Some(episode.episode);
            entry.still_url.clone_from(&episode.still_url);
            entry.playing = false;
            entry.watched = false;
            entry.position_secs = 0.0;
            entry.duration_secs = 0.0;
            entry.size = 0;
            entry.downloaded = 0;
            queue.episodes.push(entry);
        }
        queue.episodes.sort_by_key(|e| (e.season, e.episode));
    }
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
    child.horizontal(|ui| {
        let heading =
            current_season.map_or_else(|| "Episodes".to_owned(), |s| format!("Season {s}"));
        ui.label(RichText::new(heading).size(16.0).strong().color(TEXT));
        if seasons.len() > 1
            && let Some(cur) = current_season
            && let Some(idx) = seasons.iter().position(|&s| s == cur)
        {
            ui.add_space(8.0);
            let prev_pad = ui.spacing().button_padding;
            ui.spacing_mut().button_padding = vec2(0.0, 0.0);
            let nav_btn =
                |icon: Icon, enabled: bool| {
                    egui::Button::new(RichText::new(icons::icon(icon)).size(13.0).color(
                        if enabled {
                            TEXT
                        } else {
                            MUTED.gamma_multiply(0.5)
                        },
                    ))
                    .fill(SURFACE)
                    .stroke(Stroke::new(1.0, BORDER))
                    .corner_radius(6)
                    .min_size(vec2(24.0, 24.0))
                };
            let prev = ui.add_enabled(idx > 0, nav_btn(Icon::ChevronLeft, idx > 0));
            if idx > 0 {
                prev.on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                    .then(|| *season = Some(seasons[idx - 1]));
            }
            ui.add_space(4.0);
            let has_next = idx + 1 < seasons.len();
            let next = ui.add_enabled(has_next, nav_btn(Icon::ChevronRight, has_next));
            if has_next {
                next.on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                    .then(|| *season = Some(seasons[idx + 1]));
            }
            ui.spacing_mut().button_padding = prev_pad;
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(
                RichText::new(format!("{watched} of {} watched", visible.len()))
                    .font(FontId::monospace(11.5))
                    .color(MUTED),
            );
        });
    });
    child.add_space(10.0);

    egui::ScrollArea::vertical()
        .id_salt(("watch-drawer-scroll", &show.id))
        .auto_shrink([false, false])
        .show(&mut child, |ui| {
            for (idx, ep) in visible.iter().enumerate() {
                if ep.file_id == usize::MAX {
                    let mut row_actions = Vec::new();
                    drawer_row(ui, show, ep, inner.width(), &mut row_actions);
                    if !row_actions.is_empty()
                        && let Some(title) = title
                    {
                        actions.push(Action::Send(Command::FindStreams(Box::new(
                            StreamRequest {
                                title: title.clone(),
                                video_key: episode_key(
                                    ep.season.unwrap_or(1),
                                    ep.episode.unwrap_or(1),
                                ),
                                auto_play: true,
                            },
                        ))));
                    }
                } else {
                    drawer_row(ui, show, ep, inner.width(), actions);
                }
                if idx + 1 < visible.len() {
                    let (line, _) =
                        ui.allocate_exact_size(vec2(inner.width(), 1.0), Sense::hover());
                    ui.painter().line_segment(
                        [line.left_center(), line.right_center()],
                        Stroke::new(1.0, BORDER.gamma_multiply(0.6)),
                    );
                }
            }
        });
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
    painter.rect_filled(rect, 0, theme::SIDEBAR_BG);
    painter.line_segment(
        [rect.left_top(), rect.left_bottom()],
        Stroke::new(1.0, BORDER),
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
                RichText::new("No alternative streams found for this file.")
                    .size(13.0)
                    .color(MUTED),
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
    const ROW_H: f32 = 70.0;
    const THUMB_W: f32 = 96.0;
    const THUMB_H: f32 = 54.0;

    let (rect, response) = ui.allocate_exact_size(vec2(width, ROW_H), Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let hover = ui
        .ctx()
        .animate_bool_with_time(response.id, response.hovered(), theme::HOVER_SECS);
    let painter = ui.painter();

    if ep.playing {
        painter.rect_filled(rect, 8, SURFACE_HIGHEST);
    } else if hover > 0.0 {
        painter.rect_filled(rect, 8, SURFACE_HOVER.gamma_multiply(hover));
    }

    let thumb = Rect::from_min_size(
        pos2(rect.left() + 6.0, rect.center().y - THUMB_H / 2.0),
        vec2(THUMB_W, THUMB_H),
    );
    let (top, bottom) = theme::title_colors(&format!("{}{}", show.title, ep.label));
    painter.rect_filled(thumb, 6, bottom);
    match &ep.still_url {
        Some(url) => theme::paint_cover(ui, url, thumb, 16.0 / 9.0, 6),
        None => theme::vertical_gradient(ui, thumb.shrink(6.0), top, bottom),
    }

    let fill_frac = if ep.watched {
        1.0
    } else {
        theme::episode_fraction(ep)
    };
    if fill_frac > 0.0 {
        let bar = Rect::from_min_max(
            pos2(thumb.left(), thumb.bottom() - 3.0),
            pos2(thumb.right(), thumb.bottom()),
        );
        painter.rect_filled(bar, 0, Color32::from_white_alpha(45));
        painter.rect_filled(
            Rect::from_min_size(bar.min, vec2(bar.width() * fill_frac, bar.height())),
            0,
            ACCENT,
        );
    }

    let text_left = thumb.right() + 12.0;
    let text_w = (rect.right() - 8.0 - text_left).max(60.0);
    // "1. Name" on one line, the number dimmed; it wraps to a second line
    // rather than cutting a long name short.
    let number = ep
        .episode
        .map_or_else(|| ep.label.clone(), |n| format!("{n}."));
    let name = ep.title.as_deref().unwrap_or(&ep.file_name);
    let mut job = egui::text::LayoutJob::default();
    job.append(
        &number,
        0.0,
        egui::TextFormat::simple(FontId::proportional(13.5), MUTED),
    );
    job.append(
        name,
        6.0,
        egui::TextFormat::simple(FontId::proportional(13.5), TEXT),
    );
    job.wrap.max_width = text_w;
    job.wrap.max_rows = 2;
    painter.galley(
        pos2(text_left, thumb.top() + 2.0),
        painter.layout_job(job),
        TEXT,
    );

    let duration = (ep.duration_secs > 0.0).then(|| theme::format_time(ep.duration_secs));
    let meta = match (ep.playing, duration) {
        (true, Some(d)) => format!("Playing · {d}"),
        (true, None) => "Playing".to_owned(),
        (false, Some(d)) => d,
        (false, None) => String::new(),
    };
    painter.text(
        pos2(text_left, thumb.bottom() - 2.0),
        egui::Align2::LEFT_BOTTOM,
        meta,
        FontId::proportional(11.5),
        if ep.playing { ACCENT } else { MUTED },
    );

    if response.clicked() && !ep.playing {
        actions.push(Action::Play {
            show: show.id.clone(),
            file_id: ep.file_id,
        });
    }
}
