//! The stream picker: every way to watch one film or episode, from add-ons and
//! indexers in one list, with copies already downloaded pinned first.

use crate::ui::i18n::{t, tf};
use eframe::egui::{self, Color32, FontId, Rect, RichText, Sense, Ui, pos2, vec2};
use torrent::controller::{Command, Snapshot, StreamRequest};
use torrent::streams::{Candidate, Source};

use super::Action;
use super::icons::{self, Icon};
use super::theme::{self, ACCENT};

const ROW_HEIGHT: f32 = 64.0;
const ROW_RADIUS: u8 = theme::RADIUS_LG;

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

/// One version for each picture quality, for choosing without knowing what a
/// release is. The first is the one Sajilo would play.
fn choices(candidates: &[Candidate]) -> Vec<&Candidate> {
    let usable = |c: &&Candidate| c.blocked.is_none();
    let ready = |c: &Candidate| {
        c.local || matches!(c.source, Source::Http { .. }) || c.seeders.is_none_or(|n| n >= 8)
    };
    let mut picked: Vec<&Candidate> = candidates
        .iter()
        .filter(usable)
        .find(|c| c.rejected.is_none())
        .into_iter()
        .collect();
    for quality in ["2160p", "1080p", "720p"] {
        if picked.iter().any(|c| c.quality.as_deref() == Some(quality)) {
            continue;
        }
        let same = || {
            candidates
                .iter()
                .filter(usable)
                .filter(|c| c.quality.as_deref() == Some(quality) && !c.is_pack())
        };
        picked.extend(same().find(|c| ready(c)).or_else(|| same().next()));
    }
    if picked.is_empty() {
        picked.extend(candidates.iter().find(usable));
    }
    picked
}

/// The picker for `request`, once a search for it has started: a few plain
/// choices, and every version behind a button.
pub fn show(ui: &mut Ui, snap: &Snapshot, request: &StreamRequest, actions: &mut Vec<Action>) {
    let streams = &snap.streams;
    let all_id = egui::Id::NULL.with("streams-show-all");
    let mut all: bool = ui.data(|d| d.get_temp(all_id)).unwrap_or(false);
    heading(ui, snap, request, all, actions);
    if let Some(message) = &streams.message {
        ui.label(
            RichText::new(icons::with_label(Icon::Info, message))
                .size(13.0)
                .color(ACCENT),
        );
    }
    ui.add_space(14.0);
    let choices = choices(&streams.candidates);
    if !choices.is_empty() {
        cards(ui, snap, request, &streams.candidates, &choices, actions);
        ui.add_space(14.0);
        let label = if all {
            t("Show fewer").to_owned()
        } else {
            tf(format!("See all {} versions", streams.candidates.len()))
        };
        if streams.candidates.len() > choices.len() && theme::pill(ui, &label, all).clicked() {
            all = !all;
            ui.data_mut(|d| d.insert_temp(all_id, all));
        }
    }
    if choices.is_empty() && !streams.loading {
        nothing(ui, snap, request, actions);
    } else if all {
        ui.add_space(14.0);
        every_version(ui, snap, request, actions);
    }
}

/// The episode or "Choose a version", and how the search is going.
fn heading(
    ui: &mut Ui,
    snap: &Snapshot,
    request: &StreamRequest,
    all: bool,
    actions: &mut Vec<Action>,
) {
    let streams = &snap.streams;
    let label = episode_label(&request.video_key);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 16.0;
        ui.label(theme::display(label, 22.0, theme::semibold()));
        if streams.loading && streams.auto_play {
            ui.spinner();
            ui.label(
                RichText::new(t("Finding the best version…"))
                    .size(13.0)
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
                RichText::new(t("Looking for versions…"))
                    .size(13.0)
                    .color(theme::muted()),
            );
        } else if all {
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
            ui.label(RichText::new(text).size(13.0).color(theme::muted()));
        } else if !streams.candidates.is_empty() {
            ui.label(
                RichText::new(t("Pick one and it plays."))
                    .size(13.0)
                    .color(theme::muted()),
            );
        }
        if !streams.failures.is_empty() && (all || streams.candidates.is_empty()) {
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
}

/// What a quality is called and means, in plain words.
fn in_words(c: &Candidate) -> (&'static str, &'static str) {
    match c.quality.as_deref() {
        Some("2160p") => ("4K", "The sharpest picture. Needs fast internet."),
        Some("1080p") => ("Full HD", "A sharp picture on any screen."),
        Some("720p") => ("HD", "Uses less data. Good on slow internet."),
        _ => ("Standard", "A simple picture that plays anywhere."),
    }
}

/// How soon a version starts, `here` of it (0 to 1) being on this computer.
fn starts(c: &Candidate, here: f32) -> (String, Color32) {
    if here >= 0.999 {
        return (t("Ready on this computer").to_owned(), theme::good());
    }
    // One that only began to download is no readier than any other.
    if here >= 0.01 {
        let part = tf(format!("{:.0}% on this computer", (here * 100.0).floor()));
        return (part, theme::text_soft());
    }
    let (words, color) = if matches!(c.source, Source::Http { .. }) {
        ("Starts right away", theme::good())
    } else {
        match c.seeders {
            Some(25..) => ("Starts fast", theme::good()),
            Some(..8) => ("May be slow", theme::warn()),
            _ => ("Starts in a moment", theme::text_soft()),
        }
    };
    (t(words).to_owned(), color)
}

/// `part` of `whole`, 0 to 1; 0 when the size isn't known.
#[expect(clippy::cast_precision_loss, reason = "a share to show")]
fn share(part: u64, whole: u64) -> f32 {
    if whole == 0 {
        return 0.0;
    }
    (part as f32 / whole as f32).min(1.0)
}

/// How much of the version's video is on this computer, 0 to 1.
fn part_here(snap: &Snapshot, c: &Candidate, video_key: &str) -> f32 {
    let Source::Torrent {
        infohash: Some(hash),
        file_idx,
        ..
    } = &c.source
    else {
        return 0.0;
    };
    snap.shows
        .iter()
        .find(|s| &s.id == hash)
        .and_then(|s| {
            s.episodes.iter().find(|e| {
                file_idx.map_or_else(
                    || super::local_key_matches(e, video_key, s),
                    |file| e.file_id == file,
                )
            })
        })
        .filter(|e| !e.deleted)
        .map_or(0.0, |e| share(e.downloaded, e.size))
}

const CARD_H: f32 = 124.0;
/// The line under a card that opens the streams of its quality.
const LIST_H: f32 = 36.0;

/// What was pressed on a card.
#[derive(PartialEq, Eq)]
enum Pressed {
    Play,
    List,
}

/// The streams of the same quality as `card`, and their places among all.
fn alike<'a>(
    candidates: &'a [Candidate],
    card: &'a Candidate,
) -> impl Iterator<Item = (usize, &'a Candidate)> {
    let name = in_words(card).0;
    candidates
        .iter()
        .enumerate()
        .filter(move |(_, c)| in_words(c).0 == name)
}

/// The plain choices side by side, as many as fit. Each opens a list of the
/// streams of its quality, closed until asked for, under its own row.
fn cards(
    ui: &mut Ui,
    snap: &Snapshot,
    request: &StreamRequest,
    candidates: &[Candidate],
    choices: &[&Candidate],
    actions: &mut Vec<Action>,
) {
    const GAP: f32 = 12.0;
    let width = ui.available_width();
    let columns = super::home::columns_for(width + GAP, 252.0, choices.len().max(1));
    #[expect(clippy::cast_precision_loss, reason = "1–4 columns")]
    let each = (GAP.mul_add(-(columns as f32 - 1.0), width) / columns as f32).min(360.0);
    let open_id = egui::Id::NULL.with(("streams-open", &request.title.id, &request.video_key));
    let mut open: Option<&'static str> = ui.data(|d| d.get_temp(open_id)).flatten();
    let mut index = 0;
    for line in choices.chunks(columns) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = GAP;
            for candidate in line {
                let name = in_words(candidate).0;
                let streams = alike(candidates, candidate).count();
                let start = starts(candidate, part_here(snap, candidate, &request.video_key));
                let shown = open == Some(name);
                match card(ui, candidate, index, each, (streams, shown), start) {
                    Some(Pressed::Play) => actions.push(Action::PlayStream {
                        request: Box::new(request.clone()),
                        candidate: Box::new((*candidate).clone()),
                    }),
                    Some(Pressed::List) => {
                        open = (open != Some(name)).then_some(name);
                        ui.data_mut(|d| d.insert_temp(open_id, open));
                    }
                    None => {}
                }
                index += 1;
            }
        });
        ui.add_space(GAP);
        if let Some(card) = line.iter().find(|c| open == Some(in_words(c).0)) {
            ui.push_id(("streams-of", in_words(card).0), |ui| {
                for (place, candidate) in alike(candidates, card) {
                    row(ui, request, candidate, place, width, false, actions);
                    ui.add_space(8.0);
                }
            });
            ui.add_space(GAP - 8.0);
        }
    }
}

/// One choice; the card plays it, and the line under it lists the `streams` of
/// that quality.
fn card(
    ui: &mut Ui,
    candidate: &Candidate,
    index: usize,
    width: f32,
    (streams, open): (usize, bool),
    (start, start_color): (String, Color32),
) -> Option<Pressed> {
    let (name, means) = in_words(candidate);
    let (name, means) = (t(name), t(means));
    let best = index == 0 && candidate.rejected.is_none();
    let (whole, _) = ui.allocate_exact_size(vec2(width, CARD_H + LIST_H), Sense::hover());
    let (rect, below) = whole.split_top_bottom_at_y(whole.top() + CARD_H);
    let response = ui.interact(
        rect,
        ui.scope_id().with(("stream-card", index)),
        Sense::click(),
    );
    let spoken = format!("{name}. {start}");
    let response = super::access::button(response, &spoken)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(&candidate.title);
    let hover = ui
        .ctx()
        .animate_bool_with_time(response.id, response.hovered(), theme::HOVER_SECS);
    let from = theme::mark(ui);
    let painter = ui.painter();
    painter.rect_filled(
        whole,
        ROW_RADIUS,
        theme::surface().lerp_to_gamma(theme::surface_hover(), hover),
    );
    let edge = if best {
        ACCENT.gamma_multiply(0.7)
    } else {
        theme::border().lerp_to_gamma(theme::muted(), hover)
    };
    painter.rect_stroke(
        whole,
        ROW_RADIUS,
        egui::Stroke::new(1.0, edge),
        egui::StrokeKind::Inside,
    );
    let inner = rect.shrink(16.0);
    let title = painter.layout_no_wrap(
        name.to_owned(),
        FontId::new(20.0, theme::semibold()),
        theme::text(),
    );
    let chip_x = inner.left() + title.size().x + 10.0;
    painter.galley(inner.min, title, theme::text());
    if best {
        let chip = painter.layout_no_wrap(
            t("Best for you").to_owned(),
            FontId::new(11.0, theme::semibold()),
            ACCENT,
        );
        let at = Rect::from_min_size(
            pos2(chip_x, inner.top() + 3.0),
            chip.size() + vec2(14.0, 6.0),
        );
        if at.right() < inner.right() - 38.0 {
            painter.rect_filled(at, at.height() / 2.0, ACCENT.gamma_multiply(0.14));
            painter.galley(at.min + vec2(7.0, 3.0), chip, ACCENT);
        }
    }
    // The play sign: filled on the best one, and on the one pointed at.
    let round = pos2(inner.right() - 15.0, inner.top() + 14.0);
    let lit = if best { 1.0 } else { hover };
    painter.circle_filled(
        round,
        15.0,
        theme::surface_highest().lerp_to_gamma(ACCENT, lit),
    );
    theme::play_mark(
        painter,
        round - vec2(3.0, 8.5),
        14.0,
        theme::text().lerp_to_gamma(Color32::WHITE, lit),
    );
    let mut means = egui::text::LayoutJob::simple(
        means.to_owned(),
        FontId::proportional(13.0),
        theme::muted(),
        inner.width(),
    );
    means.wrap.max_rows = 2;
    let means = painter.layout_job(means);
    painter.galley(
        pos2(inner.left(), inner.top() + 34.0),
        means,
        theme::muted(),
    );
    let mut foot =
        egui::text::LayoutJob::simple_singleline(start, FontId::proportional(13.0), start_color);
    if let Some(size) = candidate.size {
        foot.append(
            &format!("  ·  {}", theme::format_bytes(size)),
            0.0,
            egui::TextFormat::simple(FontId::proportional(13.0), theme::muted()),
        );
    }
    foot.wrap = egui::text::TextWrapping::truncate_at_width(inner.width());
    let foot = painter.layout_job(foot);
    painter.galley(
        pos2(inner.left(), inner.bottom() - foot.size().y),
        foot,
        theme::muted(),
    );
    theme::sink(ui, from, &response);
    let listed = streams_line(ui, below, index, streams, open);
    if response.clicked() {
        Some(Pressed::Play)
    } else {
        listed.then_some(Pressed::List)
    }
}

/// The line under a card: how many streams its quality has, and an arrow that
/// opens them. True when it was pressed.
fn streams_line(ui: &Ui, rect: Rect, index: usize, streams: usize, open: bool) -> bool {
    let several = streams > 1;
    let sense = if several {
        Sense::click()
    } else {
        Sense::hover()
    };
    let label = if several {
        tf(format!("{streams} streams"))
    } else {
        t("1 stream").to_owned()
    };
    let response = ui.interact(rect, ui.scope_id().with(("stream-list", index)), sense);
    let ink = if several && (open || response.hovered()) {
        theme::text()
    } else {
        theme::muted()
    };
    let painter = ui.painter();
    painter.hline(
        rect.left() + 16.0..=rect.right() - 16.0,
        rect.top(),
        egui::Stroke::new(1.0, theme::border()),
    );
    painter.text(
        pos2(rect.left() + 16.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        &label,
        FontId::proportional(13.0),
        ink,
    );
    if !several {
        return false;
    }
    let arrow = if open {
        Icon::ChevronUp
    } else {
        Icon::ChevronDown
    };
    painter.text(
        pos2(rect.right() - 24.0, rect.center().y),
        egui::Align2::CENTER_CENTER,
        icons::icon(arrow),
        FontId::proportional(16.0),
        ink,
    );
    super::access::button(response, &label)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

/// Nothing was found, and what to do about it.
fn nothing(ui: &mut Ui, snap: &Snapshot, request: &StreamRequest, actions: &mut Vec<Action>) {
    let can_look = snap.addons.installed.iter().any(|a| a.enabled)
        || snap
            .settings
            .indexers
            .iter()
            .any(torrent::indexer::Indexer::usable);
    let hint = if can_look {
        t("Nothing found. Look again, or add another source.")
    } else {
        t("Install a stream add-on or add an indexer in Settings to find streams.")
    };
    ui.label(RichText::new(hint).color(theme::muted()));
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if can_look {
            if theme::secondary_button(ui, t("Look again")).clicked() {
                actions.push(Action::Send(Command::FindStreams(Box::new(
                    StreamRequest {
                        auto_play: false,
                        ..request.clone()
                    },
                ))));
            }
            ui.add_space(8.0);
        }
        if theme::secondary_button(ui, t("Open sources")).clicked() {
            actions.push(Action::OpenSettings("add-ons".to_owned()));
        }
    });
}

/// Every version found, with filters, for those who know what to look for.
fn every_version(ui: &mut Ui, snap: &Snapshot, request: &StreamRequest, actions: &mut Vec<Action>) {
    let streams = &snap.streams;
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
                32.0,
            ) {
                let option = options[index].0;
                filter = if filter == option {
                    Filter::All
                } else {
                    option
                };
            }
        }
        let kind = if show_raw {
            theme::Kind::Primary
        } else {
            theme::Kind::Chip
        };
        if theme::Btn::new(&icons::with_label(Icon::FileText, t("File names")), kind)
            .size(theme::Size::Small)
            .show(ui)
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
    if shown.is_empty() {
        ui.label(RichText::new(t("Nothing here. Try another filter.")).color(theme::muted()));
    }
}

fn clean_summary(summary: &str, quality: &str) -> String {
    let mut parts = Vec::new();
    for raw in summary.split(" · ") {
        let part = raw.trim();
        if part.is_empty()
            || part.eq_ignore_ascii_case(t("Ready offline"))
            || part.eq_ignore_ascii_case(quality)
            || matches!(
                part,
                "4K" | "1080p" | "720p" | "480p" | "SD" | "Add-on" | "Indexer"
            )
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
    painter.rect_filled(tile, theme::RADIUS_SM, tile_color.gamma_multiply(0.13));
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
        chips.push((t("In your library"), theme::text_soft()));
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

/// `4:2` → `S04E02`; a film has no episode, so its heading says what the list is for.
pub fn episode_label(video_key: &str) -> String {
    torrent::library::parse_episode_key(video_key).map_or_else(
        || t("Choose a version").to_owned(),
        |(season, episode)| format!("S{season:02}E{episode:02}"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(quality: &str, seeders: u32) -> Candidate {
        let link = format!("magnet:{quality}{seeders}");
        Candidate {
            quality: Some(quality.to_owned()),
            seeders: Some(seeders),
            source: Source::Torrent {
                link,
                infohash: None,
                file_idx: None,
                trackers: Vec::new(),
                season_pack: false,
            },
            title: String::new(),
            detail: String::new(),
            sources: Vec::new(),
            size: None,
            local: false,
            from_addon: true,
            from_indexer: false,
            binge_group: None,
            rejected: None,
            blocked: None,
            why_won: None,
        }
    }

    #[test]
    fn only_a_whole_copy_is_called_ready() {
        let c = version("1080p", 40);
        assert_eq!(super::starts(&c, 1.0).0, "Ready on this computer");
        assert_eq!(super::starts(&c, 0.429).0, "42% on this computer");
        assert_eq!(super::starts(&c, 0.0).0, "Starts fast", "just begun");
    }

    #[test]
    fn a_card_lists_only_the_streams_of_its_quality() {
        let found = [
            version("1080p", 40),
            version("2160p", 90),
            version("1080p", 9),
            version("480p", 3),
        ];
        let places = |card: &Candidate| alike(&found, card).map(|(i, _)| i).collect::<Vec<_>>();
        assert_eq!(places(&found[0]), [0, 2]);
        assert_eq!(places(&found[1]), [1]);
        assert_eq!(places(&found[3]), [3]);
    }

    #[test]
    fn a_few_plain_choices_out_of_many() {
        let mut uhd = version("2160p", 90);
        uhd.rejected = Some("too big".to_owned());
        let mut blocked = version("720p", 500);
        blocked.blocked = Some("it stalled".to_owned());
        let found = [
            uhd,
            version("1080p", 40),
            version("1080p", 900),
            blocked,
            version("720p", 2),
            version("720p", 30),
        ];
        let picked: Vec<(Option<&str>, Option<u32>)> = choices(&found)
            .iter()
            .map(|c| (c.quality.as_deref(), c.seeders))
            .collect();
        // What Sajilo would play comes first; then one of each other quality.
        assert_eq!(
            picked,
            [
                (Some("1080p"), Some(40)),
                (Some("2160p"), Some(90)),
                (Some("720p"), Some(30)),
            ]
        );
        assert_eq!(choices(&[]).len(), 0);
    }
}
