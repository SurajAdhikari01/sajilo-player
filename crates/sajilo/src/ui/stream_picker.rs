//! The stream picker: every way to watch one film or episode, from add-ons and
//! indexers in one list, with copies already downloaded pinned first.

use crate::ui::i18n::{t, tf};
use eframe::egui::{self, Color32, FontId, Rect, RichText, Sense, Ui, pos2, vec2};
use torrent::controller::{Snapshot, StreamRequest};
use torrent::streams::{Candidate, Source};

use super::Action;
use super::icons::{self, Icon};
use super::theme::{self, ACCENT};

const ROW_HEIGHT: f32 = 64.0;
const ROW_RADIUS: u8 = 12;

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
        ui.label(theme::display(label, 22.0, theme::semibold()));
        if streams.loading && streams.auto_play {
            ui.spinner();
            ui.label(
                RichText::new(tf(format!(
                    "Finding the best stream for your “{}” profile…",
                    streams.profile
                )))
                .size(12.5)
                .color(theme::muted()),
            );
            if theme::pill(ui, t("Let me choose"), false)
                .on_hover_text(t("Keep this list open instead of playing the best stream."))
                .clicked()
            {
                actions.push(Action::Send(torrent::controller::Command::ChooseStream));
            }
        } else if streams.loading {
            ui.spinner();
            ui.label(
                RichText::new(t("Asking add-ons and indexers…"))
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
                tf(format!("{fits} found"))
            } else {
                tf(format!(
                    "{} found · {fits} fit the “{}” profile",
                    streams.candidates.len(),
                    streams.profile
                ))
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
                    &tf(format!("{} didn't answer", names.join(", "))),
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
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(10.0, 10.0);
        for (group, options) in [
            ("quality", &Filter::ALL[..4]),
            ("source", &Filter::ALL[4..]),
        ] {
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
                30.0,
            ) {
                let option = options[index].0;
                filter = if filter == option {
                    Filter::All
                } else {
                    option
                };
            }
        }
        if theme::pill(
            ui,
            &icons::with_label(Icon::FileText, t("File names")),
            show_raw,
        )
        .on_hover_text(t("Show each release's full file name"))
        .clicked()
        {
            show_raw = !show_raw;
        }
    });
    ui.data_mut(|d| {
        d.insert_temp(id, filter);
        d.insert_temp(raw_id, show_raw);
    });
    ui.add_space(14.0);

    let width = ui.available_width();
    let shown: Vec<&Candidate> = streams
        .candidates
        .iter()
        .filter(|c| filter.keeps(c))
        .collect();
    for (index, candidate) in shown.iter().enumerate() {
        row(ui, request, candidate, index, width, show_raw, actions);
        ui.add_space(8.0);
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
            t("Nothing here. Try another filter, or check your add-ons and indexers in Settings.")
        } else {
            t("Install a stream add-on or add an indexer in Settings to find streams.")
        };
        ui.label(RichText::new(hint).color(theme::muted()));
        ui.add_space(8.0);
        if theme::secondary_button(ui, t("Open sources")).clicked() {
            actions.push(Action::OpenSettings("add-ons".to_owned()));
        }
    }
}

fn clean_summary(summary: &str, quality: &str) -> String {
    let mut parts = Vec::new();
    for raw in summary.split(" · ") {
        let part = raw.trim();
        if part.is_empty()
            || part.eq_ignore_ascii_case(t("Ready offline"))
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
    let compact = width < 560.0;
    let warning = candidate
        .blocked
        .as_ref()
        .map(|why| {
            (
                tf(format!("Blocked: {why} (right-click to unblock)")),
                theme::error(),
            )
        })
        .or_else(|| {
            candidate
                .rejected
                .as_ref()
                .map(|why| (tf(format!("Not in profile: {why}")), theme::warn()))
        });

    let (rect, response) = ui.allocate_exact_size(vec2(width, ROW_HEIGHT), Sense::click());
    let response = super::access::button(response, &candidate.title);
    response.context_menu(|ui| {
        let (label, command) = if candidate.blocked.is_some() {
            (
                icons::with_label(Icon::Undo2, t("Unblock this release")),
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
                        t("Block this release for every episode")
                    } else {
                        t("Block this release")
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
    if !ui.is_rect_visible(rect) {
        return;
    }

    let quality = candidate.quality.as_deref().map_or("SD", |q| match q {
        "2160p" => "4K",
        "1080p" => "1080p",
        "720p" => "720p",
        _ => "SD",
    });
    let top_pick = index == 0 && warning.is_none();

    // Play: a labelled button with room, a round icon without.
    let play = if compact {
        Rect::from_center_size(pos2(rect.right() - 32.0, rect.center().y), vec2(36.0, 36.0))
    } else {
        Rect::from_min_size(
            pos2(rect.right() - 104.0, rect.center().y - 18.0),
            vec2(88.0, 36.0),
        )
    };
    let button = ui
        .interact(
            play,
            ui.scope_id().with(("play-stream", index)),
            Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(t("Play this one"));
    let button = crate::ui::access::button(button, t("Play this one"));
    let hover = ui.ctx().animate_bool_with_time(
        ui.scope_id().with(("stream", index)),
        response.hovered() || button.hovered(),
        theme::HOVER_SECS,
    );

    // The card.
    let painter = ui.painter();
    painter.rect_filled(
        rect,
        ROW_RADIUS,
        theme::surface().lerp_to_gamma(theme::surface_hover(), hover),
    );
    let edge = if top_pick {
        ACCENT.gamma_multiply(0.55)
    } else {
        theme::border().lerp_to_gamma(theme::text().gamma_multiply(0.25), hover)
    };
    painter.rect_stroke(
        rect,
        ROW_RADIUS,
        egui::Stroke::new(1.0, edge),
        egui::StrokeKind::Inside,
    );

    // Quality tile.
    let tile_color = match quality {
        "4K" => theme::warn(),
        "1080p" => ACCENT,
        "720p" => theme::text_soft(),
        _ => theme::muted(),
    };
    let tile = Rect::from_min_size(
        pos2(rect.left() + 12.0, rect.center().y - 20.0),
        vec2(if compact { 50.0 } else { 58.0 }, 40.0),
    );
    painter.rect_filled(tile, 9, tile_color.gamma_multiply(0.13));
    painter.text(
        tile.center(),
        egui::Align2::CENTER_CENTER,
        quality,
        FontId::new(14.0, theme::bold()),
        tile_color,
    );

    // Text: what it is, then size, swarm and where it came from.
    let text_left = tile.right() + 14.0;
    let text_right = play.left() - 14.0;
    let text_w = (text_right - text_left).max(40.0);
    let mut heading = if show_raw {
        candidate.title.clone()
    } else {
        clean_summary(&candidate.plain_summary(), quality)
    };
    if heading.is_empty() {
        heading = if candidate.sources.is_empty() {
            candidate.title.clone()
        } else {
            candidate.sources.join(", ")
        };
    }
    let mut chips: Vec<(&str, Color32)> = Vec::new();
    if top_pick {
        chips.push((t("Top pick"), ACCENT));
    }
    if candidate.local {
        chips.push((t("On this computer"), theme::good()));
    }
    if candidate.is_pack() {
        chips.push((t("Season pack"), theme::text_soft()));
    }
    let chip_font = FontId::new(11.0, theme::semibold());
    let chip_galleys: Vec<_> = chips
        .iter()
        .map(|(text, color)| {
            (
                painter.layout_no_wrap((*text).to_owned(), chip_font.clone(), *color),
                *color,
            )
        })
        .collect();
    let chips_w: f32 = chip_galleys.iter().map(|(g, _)| g.size().x + 22.0).sum();
    let line1_y = rect.center().y - 10.0;
    let heading_w = if chips_w + 80.0 < text_w {
        text_w - chips_w
    } else {
        text_w
    };
    let mut x = text_left;
    if let Some(galley) = super::home::fit(
        ui,
        &heading,
        FontId::new(14.0, theme::semibold()),
        theme::text(),
        heading_w,
    ) {
        let w = galley.size().x;
        painter.galley(
            pos2(x, galley.size().y.mul_add(-0.5, line1_y)),
            galley,
            theme::text(),
        );
        x += w + 10.0;
    }
    if heading_w < text_w {
        for (galley, color) in chip_galleys {
            let chip =
                Rect::from_min_size(pos2(x, line1_y - 9.0), vec2(galley.size().x + 14.0, 18.0));
            painter.rect_filled(chip, 9, color.gamma_multiply(0.14));
            painter.galley(
                pos2(chip.left() + 7.0, chip.center().y - galley.size().y / 2.0),
                galley,
                color,
            );
            x = chip.right() + 8.0;
        }
    }

    let line2_y = rect.center().y + 11.0;
    let mut meta: Vec<(String, Color32)> = Vec::new();
    if let Some((text, color)) = &warning {
        meta.push((text.clone(), *color));
    }
    if let Some(size) = candidate.size {
        meta.push((theme::format_bytes(size), theme::text_soft()));
    }
    match (&candidate.source, candidate.seeders) {
        (Source::Http { .. }, _) => {
            meta.push((icons::with_label(Icon::Zap, t("Direct")), theme::good()));
        }
        (Source::Usenet { .. }, _) => {
            meta.push((icons::with_label(Icon::Zap, "Usenet"), theme::text_soft()));
        }
        (_, Some(n)) => meta.push((
            tf(format!("{} {n} seeders", icons::icon(Icon::ArrowUp))),
            match n {
                0 => theme::error(),
                1..10 => theme::text_soft(),
                _ => theme::good(),
            },
        )),
        (_, None) => {}
    }
    if !show_raw && !candidate.sources.is_empty() {
        meta.push((candidate.sources.join(", "), theme::muted()));
    }
    let meta_font = FontId::proportional(12.0);
    let mut x = text_left;
    let meta_right = text_left + text_w;
    for (i, (text, color)) in meta.iter().enumerate() {
        if i > 0 {
            if x + 16.0 > meta_right {
                break;
            }
            painter.text(
                pos2(x + 6.0, line2_y),
                egui::Align2::CENTER_CENTER,
                "·",
                meta_font.clone(),
                theme::muted(),
            );
            x += 12.0;
        }
        let Some(galley) = super::home::fit(ui, text, meta_font.clone(), *color, meta_right - x)
        else {
            continue;
        };
        let w = galley.size().x;
        painter.galley(
            pos2(x, galley.size().y.mul_add(-0.5, line2_y)),
            galley,
            *color,
        );
        x += w + 2.0;
    }
    let mut tip = if candidate.detail.is_empty() {
        candidate.title.clone()
    } else {
        format!("{}\n\n{}", candidate.title, candidate.detail)
    };
    if let Some(why) = &candidate.why_won {
        tip = format!("{why}\n\n{tip}");
    }
    let response = response.on_hover_text(tip);

    // Play.
    let lit = if top_pick { 1.0 } else { hover };
    let fill = theme::surface_highest().lerp_to_gamma(ACCENT, lit);
    let fill = if button.hovered() {
        fill.lerp_to_gamma(Color32::WHITE, 0.08)
    } else {
        fill
    };
    let ink = theme::text().lerp_to_gamma(Color32::WHITE, lit);
    let play_radius = if compact { 18 } else { theme::CONTROL_RADIUS };
    painter.rect_filled(play, play_radius, fill);
    painter.text(
        play.center(),
        egui::Align2::CENTER_CENTER,
        if compact {
            icons::icon(Icon::Play)
        } else {
            icons::with_label(Icon::Play, t("Play"))
        },
        FontId::new(13.5, theme::semibold()),
        ink,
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
        || t("Streams").to_owned(),
        |(season, episode)| format!("S{season:02}E{episode:02}"),
    )
}
