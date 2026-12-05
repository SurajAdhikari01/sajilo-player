//! The stream picker: every way to watch one film or episode, from add-ons and
//! indexers in one list, with copies already downloaded pinned first.

use eframe::egui::{self, Align, Color32, FontId, Layout, Rect, RichText, Sense, Ui, pos2, vec2};
use torrent::controller::{Snapshot, StreamRequest};
use torrent::streams::{Candidate, Source};

use super::Action;
use super::icons::{self, Icon};
use super::theme::{self, ACCENT, GOOD, MUTED, SURFACE, TEXT};

const ROW_HEIGHT: f32 = 62.0;

/// Which streams to show.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Filter {
    #[default]
    All,
    Uhd,
    FullHd,
    Hd,
    Cached,
    Addons,
    Indexers,
}

impl Filter {
    const ALL: [(Self, &'static str); 7] = [
        (Self::All, "All"),
        (Self::Uhd, "4K"),
        (Self::FullHd, "1080p"),
        (Self::Hd, "720p"),
        (Self::Cached, "Cached"),
        (Self::Addons, "Add-ons"),
        (Self::Indexers, "Indexers"),
    ];

    fn keeps(self, c: &Candidate) -> bool {
        match self {
            Self::All => true,
            Self::Uhd => c.quality.as_deref() == Some("2160p"),
            Self::FullHd => c.quality.as_deref() == Some("1080p"),
            Self::Hd => c.quality.as_deref() == Some("720p"),
            Self::Cached => c.local,
            Self::Addons => c.from_addon,
            Self::Indexers => c.from_indexer,
        }
    }
}

/// The picker for `request`, once a search for it has started.
pub fn show(ui: &mut Ui, snap: &Snapshot, request: &StreamRequest, actions: &mut Vec<Action>) {
    let streams = &snap.streams;
    let label = episode_label(&request.video_key);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 16.0;
        ui.label(RichText::new(label).size(18.0).strong());
        if streams.loading && streams.auto_play {
            ui.spinner();
            ui.label(
                RichText::new(format!(
                    "Finding the best stream for your “{}” profile…",
                    streams.profile
                ))
                .size(12.5)
                .color(MUTED),
            );
            if theme::pill(ui, "Let me choose", false)
                .on_hover_text("Keep this list open instead of playing the best stream.")
                .clicked()
            {
                actions.push(Action::Send(torrent::controller::Command::ChooseStream));
            }
        } else if streams.loading {
            ui.spinner();
            ui.label(
                RichText::new("Asking add-ons and indexers…")
                    .size(12.5)
                    .color(MUTED),
            );
        } else {
            let fits = streams
                .candidates
                .iter()
                .filter(|c| c.rejected.is_none() && c.blocked.is_none())
                .count();
            let text = if fits == streams.candidates.len() {
                format!("{fits} found")
            } else {
                format!(
                    "{} found · {fits} fit the “{}” profile",
                    streams.candidates.len(),
                    streams.profile
                )
            };
            ui.label(RichText::new(text).size(12.5).color(MUTED));
        }
        if !streams.failures.is_empty() {
            let names: Vec<&str> = streams.failures.iter().map(|(n, _)| n.as_str()).collect();
            let why: Vec<String> = streams
                .failures
                .iter()
                .map(|(n, w)| format!("{n}: {w}"))
                .collect();
            ui.label(
                RichText::new(icons::with_label(
                    Icon::TriangleAlert,
                    &format!("{} didn't answer", names.join(", ")),
                ))
                .size(12.5)
                .color(theme::ERROR),
            )
            .on_hover_text(why.join("\n"));
        }
    });
    if let Some(message) = &streams.message {
        ui.label(
            RichText::new(icons::with_label(Icon::Info, message))
                .size(13.0)
                .color(ACCENT),
        );
    }
    ui.add_space(8.0);

    let id = ui.scope_id().with("stream-filter");
    let mut filter: Filter = ui.data_mut(|d| d.get_temp(id)).unwrap_or_default();
    let raw_id = ui.scope_id().with("stream-raw-names");
    let mut show_raw: bool = ui.data_mut(|d| d.get_temp(raw_id)).unwrap_or(false);
    for (group, options) in [
        ("quality", &Filter::ALL[..4]),
        ("source", &Filter::ALL[4..]),
    ] {
        ui.horizontal(|ui| {
            let labels: Vec<String> = options.iter().map(|(_, name)| (*name).to_owned()).collect();
            let selected = options
                .iter()
                .position(|(option, _)| *option == filter)
                .unwrap_or(usize::MAX);
            if let Some(index) = theme::segmented_tabs(
                ui,
                id.with(group),
                &labels,
                selected,
                false,
                false,
                0.0,
                26.0,
            ) {
                let option = options[index].0;
                filter = if filter == option {
                    Filter::All
                } else {
                    option
                };
            }
        });
        ui.add_space(6.0);
    }
    ui.add_space(6.0);
    ui.checkbox(
        &mut show_raw,
        RichText::new("Show file names").size(12.0).color(MUTED),
    );
    ui.data_mut(|d| {
        d.insert_temp(id, filter);
        d.insert_temp(raw_id, show_raw);
    });
    ui.add_space(8.0);

    let width = ui.available_width();
    let shown: Vec<&Candidate> = streams
        .candidates
        .iter()
        .filter(|c| filter.keeps(c))
        .collect();
    for (index, candidate) in shown.iter().enumerate() {
        row(ui, request, candidate, index, width, show_raw, actions);
        ui.add_space(6.0);
    }
    if shown.is_empty() && !streams.loading {
        ui.add_space(12.0);
        let hint = if snap.addons.installed.iter().any(|a| a.enabled)
            || snap
                .settings
                .indexers
                .iter()
                .any(torrent::indexer::Indexer::usable)
        {
            "Nothing here. Try another filter, or check your add-ons and indexers in Settings."
        } else {
            "Install a stream add-on or add an indexer in Settings to find streams."
        };
        ui.label(RichText::new(hint).color(MUTED));
    }
}

fn row(
    ui: &mut Ui,
    request: &StreamRequest,
    candidate: &Candidate,
    index: usize,
    width: f32,
    show_raw: bool,
    actions: &mut Vec<Action>,
) {
    let compact = width < 600.0;
    let height = if compact { 94.0 } else { ROW_HEIGHT };
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    response.context_menu(|ui| {
        let (label, command) = if candidate.blocked.is_some() {
            (
                icons::with_label(Icon::Undo2, "Unblock this release"),
                torrent::controller::Command::Unblock {
                    title: request.title.id.clone(),
                    key: candidate.key(),
                },
            )
        } else {
            (
                icons::with_label(
                    Icon::Ban,
                    if candidate.is_pack() {
                        "Block this release for every episode"
                    } else {
                        "Block this release"
                    },
                ),
                torrent::controller::Command::BlockStream {
                    request: Box::new(request.clone()),
                    candidate: Box::new(candidate.clone()),
                },
            )
        };
        if ui.button(label).clicked() {
            actions.push(Action::Send(command));
            ui.close();
        }
    });
    let hover = ui.ctx().animate_bool_with_time(
        ui.scope_id().with(("stream", index)),
        response.hovered(),
        0.12,
    );
    ui.painter()
        .rect_filled(rect, 10, SURFACE.lerp_to_gamma(theme::SURFACE_HOVER, hover));

    // Quality badge.
    let quality = candidate.quality.as_deref().map_or("SD", |q| match q {
        "2160p" => "4K",
        "1080p" => "1080p",
        "720p" => "720p",
        _ => "SD",
    });
    let badge = Rect::from_min_size(
        pos2(rect.left() + 12.0, rect.top() + 10.0),
        vec2(52.0, 24.0),
    );
    let badge_color = match quality {
        "4K" => theme::WARN,
        "1080p" => ACCENT,
        _ => MUTED,
    };
    ui.painter()
        .rect_filled(badge, 6, badge_color.gamma_multiply(0.22));
    ui.painter().text(
        badge.center(),
        egui::Align2::CENTER_CENTER,
        quality,
        FontId::proportional(12.0),
        badge_color,
    );

    // Play button.
    let play = Rect::from_min_size(
        pos2(
            rect.right() - 92.0,
            if compact {
                rect.top() + 10.0
            } else {
                rect.center().y - 17.0
            },
        ),
        vec2(80.0, 34.0),
    );
    let stats_right = play.left() - 16.0;
    let text_left = badge.right() + 12.0;
    let text_right = if compact {
        play.left() - 8.0
    } else {
        stats_right - 190.0
    };

    let title_rect = Rect::from_min_max(
        pos2(text_left, rect.top() + 9.0),
        pos2(text_right, rect.top() + 30.0),
    );
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(title_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    let heading = if show_raw {
        candidate.title.clone()
    } else {
        candidate.plain_summary()
    };
    child
        .add(egui::Label::new(RichText::new(&heading).size(13.5)).truncate())
        .on_hover_text(if candidate.detail.is_empty() {
            candidate.title.clone()
        } else {
            format!("{}\n\n{}", candidate.title, candidate.detail)
        });
    let mut tags = if show_raw {
        vec![candidate.sources.join(", ")]
    } else {
        Vec::new()
    };
    if candidate.local {
        tags.insert(0, "Ready offline".to_owned());
    }
    if matches!(
        candidate.source,
        Source::Torrent {
            season_pack: true,
            ..
        }
    ) {
        tags.push("Season pack".to_owned());
    }
    if let Some(why) = &candidate.rejected {
        tags.insert(0, format!("Not in profile: {why}"));
    }
    if let Some(why) = &candidate.blocked {
        tags.insert(0, format!("Blocked: {why} (right-click to unblock)"));
    }
    let tags_painter = ui.painter().with_clip_rect(Rect::from_min_max(
        pos2(text_left, rect.top()),
        pos2(text_right.max(text_left), rect.bottom()),
    ));
    tags_painter.text(
        pos2(
            text_left,
            if compact {
                rect.top() + 51.0
            } else {
                rect.bottom() - 11.0
            },
        ),
        egui::Align2::LEFT_BOTTOM,
        tags.join("  ·  "),
        FontId::proportional(11.5),
        if candidate.blocked.is_some() {
            theme::ERROR
        } else if candidate.local {
            GOOD
        } else if candidate.rejected.is_some() {
            theme::WARN
        } else {
            MUTED
        },
    );

    // Size and seeders, or "Direct" for an HTTP link.
    let size = candidate.size.map_or_else(String::new, theme::format_bytes);
    ui.painter().text(
        pos2(
            if compact {
                rect.right() - 116.0
            } else {
                stats_right - 90.0
            },
            if compact {
                rect.bottom() - 18.0
            } else {
                rect.center().y
            },
        ),
        egui::Align2::RIGHT_CENTER,
        size,
        FontId::proportional(13.0),
        TEXT,
    );
    let (swarm, swarm_color) = match (&candidate.source, candidate.seeders) {
        (Source::Http { .. }, _) => (icons::with_label(Icon::Zap, "Direct"), GOOD),
        (_, Some(0)) => (format!("{} 0", icons::icon(Icon::ArrowUp)), theme::ERROR),
        (_, Some(n)) => (
            format!("{} {n}", icons::icon(Icon::ArrowUp)),
            if n >= 10 { GOOD } else { TEXT },
        ),
        (_, None) if candidate.local => (icons::with_label(Icon::HardDrive, "On disk"), GOOD),
        (_, None) => ("—".to_owned(), MUTED),
    };
    ui.painter().text(
        pos2(
            if compact {
                rect.right() - 12.0
            } else {
                stats_right
            },
            if compact {
                rect.bottom() - 18.0
            } else {
                rect.center().y
            },
        ),
        egui::Align2::RIGHT_CENTER,
        swarm,
        FontId::proportional(13.0),
        swarm_color,
    );

    let button = ui
        .interact(
            play,
            ui.scope_id().with(("play-stream", index)),
            Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    ui.painter().rect_filled(
        play,
        17,
        if button.hovered() {
            ACCENT
        } else {
            ACCENT.gamma_multiply(0.85)
        },
    );
    ui.painter().text(
        play.center(),
        egui::Align2::CENTER_CENTER,
        icons::with_label(Icon::Play, "Play"),
        FontId::proportional(13.5),
        Color32::WHITE,
    );
    if button.clicked() {
        actions.push(Action::PlayStream {
            request: Box::new(request.clone()),
            candidate: Box::new(candidate.clone()),
        });
    }
}

/// `4:2` → `S04E02`; a film's key reads as "this film".
pub fn episode_label(video_key: &str) -> String {
    torrent::library::parse_episode_key(video_key).map_or_else(
        || "this film".to_owned(),
        |(season, episode)| format!("S{season:02}E{episode:02}"),
    )
}
