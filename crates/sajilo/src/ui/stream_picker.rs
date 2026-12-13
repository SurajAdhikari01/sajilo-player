//! The stream picker: every way to watch one film or episode, from add-ons and
//! indexers in one list, with copies already downloaded pinned first.

use eframe::egui::{self, Align, Color32, FontId, Layout, Rect, RichText, Sense, Ui, pos2, vec2};
use torrent::controller::{Snapshot, StreamRequest};
use torrent::streams::{Candidate, Source};

use super::Action;
use super::icons::{self, Icon};
use super::theme::{self, ACCENT};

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
                .color(theme::muted()),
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
                    .color(theme::muted()),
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
            ui.label(RichText::new(text).size(12.5).color(theme::muted()));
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
                .color(theme::error()),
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
        RichText::new("Show file names")
            .size(12.0)
            .color(theme::muted()),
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
        ui.label(RichText::new(hint).color(theme::muted()));
    }
}

fn clean_summary(summary: &str, quality: &str) -> String {
    let mut parts = Vec::new();
    for raw in summary.split(" · ") {
        let part = raw.trim();
        if part.is_empty()
            || part.eq_ignore_ascii_case("Ready offline")
            || part.eq_ignore_ascii_case(quality)
            || matches!(part, "4K" | "1080p" | "720p" | "480p" | "SD")
        {
            continue;
        }
        if let Some(rest) = part.strip_prefix("4K ") {
            parts.push(rest.trim());
        } else {
            parts.push(part);
        }
    }
    parts.join(" · ")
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
    let has_warning = candidate.blocked.is_some() || candidate.rejected.is_some();
    let warning = candidate
        .blocked
        .as_ref()
        .map(|why| {
            (
                format!("Blocked: {why} (right-click to unblock)"),
                theme::error(),
            )
        })
        .or_else(|| {
            candidate
                .rejected
                .as_ref()
                .map(|why| (format!("Not in profile: {why}"), theme::warn()))
        });

    let height = if compact {
        if has_warning { 82.0 } else { 64.0 }
    } else {
        ROW_HEIGHT
    };
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    let response = super::access::button(response, &candidate.title);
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

    let quality = candidate.quality.as_deref().map_or("SD", |q| match q {
        "2160p" => "4K",
        "1080p" => "1080p",
        "720p" => "720p",
        _ => "SD",
    });

    let play = if compact {
        Rect::from_min_size(
            pos2(rect.right() - 78.0, rect.top() + 7.0),
            vec2(66.0, 24.0),
        )
    } else {
        Rect::from_min_size(
            pos2(rect.right() - 92.0, rect.center().y - 17.0),
            vec2(80.0, 34.0),
        )
    };
    let button = ui
        .interact(
            play,
            ui.scope_id().with(("play-stream", index)),
            Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);

    let card_hovered = response.hovered() || button.hovered();
    let hover = ui.ctx().animate_bool_with_time(
        ui.scope_id().with(("stream", index)),
        card_hovered,
        theme::HOVER_SECS,
    );
    ui.painter().rect_filled(
        rect,
        10,
        theme::surface().lerp_to_gamma(theme::surface_hover(), hover),
    );
    let border_color = theme::border().lerp_to_gamma(theme::text().gamma_multiply(0.28), hover);
    ui.painter().rect_stroke(
        rect,
        10,
        egui::Stroke::new(1.0, border_color),
        egui::StrokeKind::Inside,
    );

    // Subtle 2.5px left vertical accent rail.
    let rail_color = if candidate.local {
        theme::good()
    } else if quality == "4K" {
        theme::warn()
    } else if index == 0 {
        ACCENT
    } else {
        theme::border()
    };
    let rail = Rect::from_min_max(
        pos2(rect.left() + 1.5, rect.top() + 7.0),
        pos2(rect.left() + 4.0, rect.bottom() - 7.0),
    );
    ui.painter().rect_filled(rail, 1.5, rail_color);

    // Quality badge.
    let badge = Rect::from_min_size(pos2(rect.left() + 12.0, rect.top() + 8.0), vec2(48.0, 22.0));
    let badge_color = match quality {
        "4K" => theme::warn(),
        "1080p" => ACCENT,
        _ => theme::muted(),
    };
    ui.painter()
        .rect_filled(badge, 6, badge_color.gamma_multiply(0.16));
    ui.painter().rect_stroke(
        badge,
        6,
        egui::Stroke::new(1.0, badge_color.gamma_multiply(0.35)),
        egui::StrokeKind::Inside,
    );
    ui.painter().text(
        badge.center(),
        egui::Align2::CENTER_CENTER,
        quality,
        FontId::proportional(11.5),
        badge_color,
    );

    let mut hover_tip = if candidate.detail.is_empty() {
        candidate.title.clone()
    } else {
        format!("{}\n\n{}", candidate.title, candidate.detail)
    };
    if let Some(why) = &candidate.why_won {
        hover_tip = format!("{why}\n\n{hover_tip}");
    }
    let size = candidate.size.map_or_else(String::new, theme::format_bytes);
    let (swarm, swarm_color) = match (&candidate.source, candidate.seeders) {
        (Source::Http { .. }, _) => (icons::with_label(Icon::Zap, "Direct"), theme::good()),
        (Source::Usenet { .. }, _) => (icons::with_label(Icon::Zap, "Usenet"), theme::text()),
        (_, Some(0)) => (format!("{} 0", icons::icon(Icon::ArrowUp)), theme::error()),
        (_, Some(n)) => (
            format!("{} {n}", icons::icon(Icon::ArrowUp)),
            if n >= 10 {
                theme::good()
            } else {
                theme::text()
            },
        ),
        (_, None) if candidate.local => {
            (icons::with_label(Icon::HardDrive, "On disk"), theme::good())
        }
        (_, None) => ("—".to_owned(), theme::muted()),
    };

    if compact {
        // Row 1: optional Cached pill + size + seeder/source stats between badge and Play.
        let mut meta_x = badge.right() + 8.0;
        let meta_y = badge.center().y;
        let meta_clip = ui.painter().with_clip_rect(Rect::from_min_max(
            pos2(meta_x, rect.top()),
            pos2((play.left() - 6.0).max(meta_x), rect.top() + 34.0),
        ));
        if candidate.local {
            let cached_galley = meta_clip.layout_no_wrap(
                "Cached".to_owned(),
                FontId::proportional(11.0),
                theme::good(),
            );
            let pill_w = cached_galley.size().x + 12.0;
            let pill_rect = Rect::from_min_size(pos2(meta_x, meta_y - 10.0), vec2(pill_w, 20.0));
            meta_clip.rect_filled(pill_rect, 6, theme::good().gamma_multiply(0.16));
            meta_clip.rect_stroke(
                pill_rect,
                6,
                egui::Stroke::new(1.0, theme::good().gamma_multiply(0.35)),
                egui::StrokeKind::Inside,
            );
            meta_clip.galley(
                pos2(
                    pill_rect.left() + 6.0,
                    cached_galley.size().y.mul_add(-0.5, meta_y),
                ),
                cached_galley,
                theme::good(),
            );
            meta_x += pill_w + 8.0;
        }
        if !size.is_empty() {
            let galley = meta_clip.layout_no_wrap(size, FontId::proportional(12.0), theme::muted());
            let w = galley.size().x;
            meta_clip.galley(
                pos2(meta_x, galley.size().y.mul_add(-0.5, meta_y)),
                galley,
                theme::muted(),
            );
            meta_x += w + 8.0;
        }
        meta_clip.text(
            pos2(meta_x, meta_y),
            egui::Align2::LEFT_CENTER,
            swarm,
            FontId::proportional(12.0),
            swarm_color,
        );

        // Row 2: non-redundant info (or raw release name when show_raw is on).
        let mut row2 = if show_raw {
            candidate.title.clone()
        } else {
            let mut parts = Vec::new();
            let cleaned = clean_summary(&candidate.plain_summary(), quality);
            if !cleaned.is_empty() {
                parts.push(cleaned);
            }
            if candidate.is_pack() && !parts.iter().any(|p| p.contains("Season pack")) {
                parts.push("Season pack".to_owned());
            }
            if parts.is_empty() && !candidate.sources.is_empty() {
                parts.push(candidate.sources.join(", "));
            }
            parts.join(" · ")
        };
        if row2.is_empty() {
            row2.clone_from(&candidate.title);
        }

        let row2_top = rect.top() + 36.0;
        let row2_bottom = if has_warning {
            rect.bottom() - 24.0
        } else {
            rect.bottom() - 8.0
        };
        let title_rect = Rect::from_min_max(
            pos2(rect.left() + 12.0, row2_top),
            pos2(rect.right() - 12.0, row2_bottom),
        );
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(title_rect)
                .layout(Layout::left_to_right(Align::Center)),
        );
        child.set_clip_rect(title_rect.intersect(ui.clip_rect()));
        child
            .add(
                egui::Label::new(RichText::new(&row2).size(12.5).color(if show_raw {
                    theme::text()
                } else {
                    theme::muted()
                }))
                .truncate(),
            )
            .on_hover_text(hover_tip);

        if let Some((warn_text, warn_color)) = warning {
            let warn_painter = ui.painter().with_clip_rect(Rect::from_min_max(
                pos2(rect.left() + 12.0, row2_bottom),
                pos2(rect.right() - 12.0, rect.bottom()),
            ));
            warn_painter.text(
                pos2(rect.left() + 12.0, rect.bottom() - 8.0),
                egui::Align2::LEFT_BOTTOM,
                warn_text,
                FontId::proportional(11.0),
                warn_color,
            );
        }
    } else {
        let stats_right = play.left() - 16.0;
        let text_left = badge.right() + 12.0;
        let text_right = stats_right - 190.0;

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
            clean_summary(&candidate.plain_summary(), quality)
        };
        child
            .add(egui::Label::new(RichText::new(&heading).size(13.5)).truncate())
            .on_hover_text(hover_tip);

        let mut tags = if show_raw {
            vec![candidate.sources.join(", ")]
        } else {
            Vec::new()
        };
        if candidate.why_won.is_some() {
            tags.insert(0, "Top pick".to_owned());
        }
        if candidate.local {
            tags.insert(0, "Cached".to_owned());
        }
        if candidate.is_pack() {
            tags.push("Season pack".to_owned());
        }
        if let Some((warn_text, _)) = &warning {
            tags.insert(0, warn_text.clone());
        }
        if !tags.is_empty() {
            let tags_painter = ui.painter().with_clip_rect(Rect::from_min_max(
                pos2(text_left, rect.top()),
                pos2(text_right.max(text_left), rect.bottom()),
            ));
            tags_painter.text(
                pos2(text_left, rect.bottom() - 11.0),
                egui::Align2::LEFT_BOTTOM,
                tags.join("  ·  "),
                FontId::proportional(11.5),
                warning.as_ref().map_or_else(
                    || {
                        if candidate.local {
                            theme::good()
                        } else {
                            theme::muted()
                        }
                    },
                    |(_, c)| *c,
                ),
            );
        }

        ui.painter().text(
            pos2(stats_right - 90.0, rect.center().y),
            egui::Align2::RIGHT_CENTER,
            size,
            FontId::proportional(13.0),
            theme::text(),
        );
        ui.painter().text(
            pos2(stats_right, rect.center().y),
            egui::Align2::RIGHT_CENTER,
            swarm,
            FontId::proportional(13.0),
            swarm_color,
        );
    }

    let play_radius = if compact { 12 } else { 8 };
    let (play_fill, play_stroke, play_text) = if index == 0 {
        (
            ACCENT.gamma_multiply(if button.hovered() { 1.0 } else { 0.90 }),
            egui::Stroke::NONE,
            Color32::WHITE,
        )
    } else {
        (
            theme::surface_highest().lerp_to_gamma(ACCENT, hover),
            egui::Stroke::new(1.0, theme::border().lerp_to_gamma(ACCENT, hover)),
            theme::text().lerp_to_gamma(Color32::WHITE, hover),
        )
    };
    ui.painter().rect_filled(play, play_radius, play_fill);
    if play_stroke != egui::Stroke::NONE {
        ui.painter()
            .rect_stroke(play, play_radius, play_stroke, egui::StrokeKind::Inside);
    }
    ui.painter().text(
        play.center(),
        egui::Align2::CENTER_CENTER,
        icons::with_label(Icon::Play, "Play"),
        FontId::proportional(if compact { 12.0 } else { 13.0 }),
        play_text,
    );
    if button.clicked() || response.double_clicked() {
        actions.push(Action::PlayStream {
            request: Box::new(request.clone()),
            candidate: Box::new(candidate.clone()),
        });
    }
}

/// `4:2` → `S04E02`; a film has no episode, so its heading reads "Streams".
pub fn episode_label(video_key: &str) -> String {
    torrent::library::parse_episode_key(video_key).map_or_else(
        || "Streams".to_owned(),
        |(season, episode)| format!("S{season:02}E{episode:02}"),
    )
}
