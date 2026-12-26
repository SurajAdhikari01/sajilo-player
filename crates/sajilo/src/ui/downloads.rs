//! The Downloads page: what is downloading, in queue order, with pause,
//! resume, reorder and cancel; then what is on this device, with how long
//! offline titles stay; and the drive's free space.

use std::collections::{BTreeMap, BTreeSet};

use crate::ui::i18n::{t, tf};
use eframe::egui::{self, Align, Layout, Rect, RichText, Sense, Ui, pos2, vec2};
use torrent::controller::{Command, ShowView, Snapshot, TitleView};

use super::Action;
use super::icons::{self, Icon};
use super::theme::{self, ACCENT, MARGIN};

const ROW_HEIGHT: f32 = 112.0;
const CARD_RADIUS: u8 = theme::RADIUS_LG;
const STORED_CARD_H: f32 = 132.0;
const THUMB: egui::Vec2 = vec2(48.0, 72.0);

/// Where a download stands, for its row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Checking,
    Paused,
    Queued,
    Downloading,
    Done,
}

const fn state(show: &ShowView) -> State {
    let (done, total) = show.planned;
    if show.check_progress.is_some() || (show.loading && total == 0) {
        State::Checking
    } else if show.paused && done < total {
        State::Paused
    } else if show.queued {
        State::Queued
    } else if done < total {
        State::Downloading
    } else {
        State::Done
    }
}

pub fn show(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    ui.add_space(20.0);
    let active: Vec<(usize, &ShowView)> = snap
        .shows
        .iter()
        .enumerate()
        .filter(|(_, s)| state(s) != State::Done)
        .collect();
    let stored: Vec<&ShowView> = snap
        .shows
        .iter()
        .filter(|s| state(s) == State::Done && s.planned.1 > 0)
        .collect();
    let stored_bytes = bytes_of(&stored);
    let stored = by_title(&stored);
    let mut bar = Vec::new();
    if !active.is_empty() {
        bar.push((active.len().to_string(), "downloading".to_owned()));
        let speed: f64 = active.iter().map(|(_, s)| s.down_mibps).sum();
        if speed > 0.05 {
            bar.push((format!("{:.1} MB/s", speed * 1.048_576), "down".to_owned()));
        }
    }
    bar.push((
        theme::format_bytes(stored_bytes),
        "on this device".to_owned(),
    ));
    if let Some(free) = snap.free_space {
        bar.push((theme::format_bytes(free), "free".to_owned()));
    }
    theme::publish_bar_stats(ui.ctx(), bar);
    header(ui, snap, actions);
    if active.is_empty() && stored.is_empty() {
        ui.add_space(60.0);
        ui.vertical_centered(|ui| {
            ui.label(icons::sized(Icon::Download, 40.0).color(theme::muted()));
            ui.add_space(10.0);
            ui.label(RichText::new(t("Nothing downloaded yet")).size(18.0).strong());
            ui.label(
                RichText::new(
                    t("Open a movie and save it for offline, or a series and choose Download season or Download next."),
                )
                .color(theme::muted()),
            );
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                let row = 2.0f32.mul_add(140.0, 12.0);
                ui.add_space(((ui.available_width() - row) / 2.0).max(0.0));
                ui.spacing_mut().item_spacing.x = 12.0;
                if theme::primary_button(ui, t("Browse movies")).clicked() {
                    actions.push(Action::Go(super::Screen::Movies));
                }
                if theme::secondary_button(ui, t("Browse series")).clicked() {
                    actions.push(Action::Go(super::Screen::Series));
                }
            });
        });
        return;
    }
    if !active.is_empty() {
        let word = if active.len() == 1 { "title" } else { "titles" };
        section(
            ui,
            t("Downloading"),
            &tf(format!("{} {word}", active.len())),
        );
        for (n, (_, show)) in active.iter().enumerate() {
            // Places in the whole queue, finished downloads included.
            let neighbours = (
                n.checked_sub(1)
                    .and_then(|p| active.get(p))
                    .map(|(at, _)| *at),
                active.get(n + 1).map(|(at, _)| *at),
            );
            download_row(ui, snap, show, neighbours, actions);
        }
        ui.add_space(18.0);
    }
    if !stored.is_empty() {
        let word = if stored.len() == 1 { "title" } else { "titles" };
        section(
            ui,
            t("On this device"),
            &format!(
                "{} · {}",
                tf(format!("{} {word}", stored.len())),
                theme::format_bytes(stored_bytes)
            ),
        );
        stored_grid(ui, snap, &stored, actions);
    }
    ui.add_space(30.0);
}

/// One title's downloads on this device: a film, or a series' episodes, which
/// may have come in any number of parts.
type Held<'a> = Vec<&'a ShowView>;

fn bytes_of(shows: &[&ShowView]) -> u64 {
    shows.iter().map(|s| s.planned.1).sum()
}

/// Downloads gathered by the title they belong to, in the order they came.
fn by_title<'a>(stored: &[&'a ShowView]) -> Vec<Held<'a>> {
    let mut titles: Vec<Held<'a>> = Vec::new();
    for &show in stored {
        let same = titles.iter_mut().find(|held| {
            show.title_id.is_some() && held.first().is_some_and(|h| h.title_id == show.title_id)
        });
        match same {
            Some(held) => held.push(show),
            None => titles.push(vec![show]),
        }
    }
    titles
}

/// Numbers in order as runs: "1–10", "1–3, 7".
fn runs(numbers: &BTreeSet<u32>) -> String {
    let mut runs: Vec<(u32, u32)> = Vec::new();
    for &n in numbers {
        match runs.last_mut() {
            Some((_, last)) if *last + 1 == n => *last = n,
            _ => runs.push((n, n)),
        }
    }
    let runs: Vec<String> = runs
        .into_iter()
        .map(|(first, last)| match last - first {
            0 => first.to_string(),
            1 => format!("{first}, {last}"),
            _ => format!("{first}–{last}"),
        })
        .collect();
    runs.join(", ")
}

/// The episodes on this device, a line for each season: "Season 1 · Episodes 1–10",
/// or "Season 1 · Episodes 1, 2 (of 10)" when its torrent has more.
fn held_lines(held: &[&ShowView]) -> Vec<String> {
    let mut seasons: BTreeMap<u32, BTreeSet<u32>> = BTreeMap::new();
    let mut listed: BTreeMap<u32, BTreeSet<u32>> = BTreeMap::new();
    let mut others = 0;
    for episode in held.iter().flat_map(|s| &s.episodes) {
        if let (Some(season), Some(number)) = (episode.season, episode.episode) {
            listed.entry(season).or_default().insert(number);
        }
        if episode.deleted || episode.size == 0 || episode.downloaded < episode.size {
            continue;
        }
        match (episode.season, episode.episode) {
            (Some(season), Some(number)) => {
                seasons.entry(season).or_default().insert(number);
            }
            _ => others += 1,
        }
    }
    let mut lines: Vec<String> = seasons
        .iter()
        .map(|(season, numbers)| {
            let all = listed.get(season).map_or(0, BTreeSet::len);
            let mut runs = runs(numbers);
            if all > numbers.len() {
                runs = tf(format!("{runs} (of {all})"));
            }
            if numbers.len() == 1 {
                tf(format!("Season {season} · Episode {runs}"))
            } else {
                tf(format!("Season {season} · Episodes {runs}"))
            }
        })
        .collect();
    match others {
        0 => {}
        1 => lines.push(t("1 more video").to_owned()),
        n => lines.push(tf(format!("{n} more videos"))),
    }
    lines
}

fn header(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    ui.horizontal(|ui| {
        ui.add_space(MARGIN);
        if theme::Btn::new(
            &icons::with_label(Icon::FolderOpen, crate::logging::show_in_file_manager()),
            theme::Kind::Secondary,
        )
        .size(theme::Size::Small)
        .show(ui)
        .on_hover_text(snap.settings.download_dir.display().to_string())
        .clicked()
        {
            crate::logging::open_folder(&snap.settings.download_dir);
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add_space(MARGIN);
            let mut at_once = snap.settings.downloads_at_once;
            super::settings::stepper(ui, &mut at_once, 0, 10, Some("All"));
            ui.label(
                RichText::new(t("Downloads at once"))
                    .size(13.0)
                    .color(theme::muted()),
            )
            .on_hover_text(t(
                "How many downloads run together, first in the list first. 0 runs them all.",
            ));
            if at_once != snap.settings.downloads_at_once {
                let mut settings = (*snap.settings).clone();
                settings.downloads_at_once = at_once;
                actions.push(Action::UpdateSettings(settings));
            }
        });
    });
    ui.add_space(20.0);
}

/// A section's two-tone heading: what, then how many.
fn section(ui: &mut Ui, heading: &str, detail: &str) {
    ui.horizontal(|ui| {
        ui.add_space(MARGIN);
        theme::two_tone(ui, heading, detail, 22.0);
    });
    ui.add_space(14.0);
}

/// The episodes a download is fetching, for its row.
fn episodes_line(show: &ShowView) -> String {
    if !show.is_series {
        return show.quality.clone().unwrap_or_default();
    }
    let labels: Vec<&str> = show
        .episodes
        .iter()
        .filter(|e| !e.deleted && e.downloaded < e.size)
        .filter(|e| e.wanted || show.paused || show.queued)
        .map(|e| e.label.as_str())
        .collect();
    match labels.as_slice() {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [first, .., last] if labels.len() > 3 => {
            tf(format!("{first} – {last} ({} episodes)", labels.len()))
        }
        many => many.join(", "),
    }
}

/// One row's frame: poster, title, a line under it, and room for buttons.
fn row_frame(
    ui: &mut Ui,
    show: &ShowView,
    poster: Option<&str>,
    lines: (&str, egui::RichText),
    progress: Option<(f32, egui::Color32)>,
    buttons: impl FnOnce(&mut Ui),
) -> egui::Response {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(vec2(width, ROW_HEIGHT), Sense::click());
    let response = crate::ui::access::button(response, &show.title);
    let inner = Rect::from_min_max(
        pos2(rect.left() + MARGIN, rect.top() + 6.0),
        pos2(rect.right() - MARGIN, rect.bottom() - 6.0),
    );
    let hover = ui
        .ctx()
        .animate_bool_with_time(response.id, response.hovered(), theme::HOVER_SECS);
    ui.painter().rect_filled(
        inner,
        CARD_RADIUS,
        theme::surface().lerp_to_gamma(theme::surface_hover(), hover),
    );
    let thumb_height = inner.height() - 16.0;
    let thumb = Rect::from_center_size(
        pos2(
            inner.left() + 10.0 + THUMB.x * thumb_height / THUMB.y / 2.0,
            inner.center().y,
        ),
        vec2(THUMB.x * thumb_height / THUMB.y, thumb_height),
    );
    theme::cover_or_colors(
        ui,
        poster,
        thumb,
        2.0 / 3.0,
        8,
        theme::title_colors(&show.title),
    );
    let text_left = thumb.right() + 14.0;
    let buttons_width = 200.0;
    let text_rect = Rect::from_min_max(
        pos2(text_left, inner.top() + 12.0),
        pos2(inner.right() - buttons_width, inner.bottom() - 8.0),
    );
    let mut text = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(text_rect)
            .layout(Layout::top_down(Align::Min)),
    );
    text.add(
        egui::Label::new(
            RichText::new(&show.title)
                .font(egui::FontId::new(16.0, theme::semibold()))
                .color(theme::text()),
        )
        .truncate(),
    );
    if !lines.0.is_empty() {
        text.add(
            egui::Label::new(RichText::new(lines.0).size(12.5).color(theme::muted())).truncate(),
        );
    }
    text.add(egui::Label::new(lines.1).truncate());
    if let Some((fraction, color)) = progress {
        // Under the text, wherever its last line ended.
        let top = (text.min_rect().bottom() + 6.0).min(inner.bottom() - 8.0);
        let bar = Rect::from_min_size(pos2(text_left, top), vec2(text_rect.width(), 4.0));
        ui.painter().rect_filled(bar, 2, theme::surface_highest());
        theme::progress_on_card(ui, bar, fraction, color);
    }
    let button_rect = Rect::from_min_max(
        pos2(inner.right() - buttons_width, inner.top()),
        pos2(inner.right() - 10.0, inner.bottom()),
    );
    let mut controls = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(button_rect)
            .layout(Layout::right_to_left(Align::Center)),
    );
    buttons(&mut controls);
    response
}

fn icon_button(ui: &mut Ui, icon: Icon, tip: &str, enabled: bool) -> bool {
    let response = theme::Btn::new(&icons::icon(icon), theme::Kind::Quiet)
        .size(theme::Size::Small)
        .enabled(enabled)
        .show(ui)
        .on_hover_text(tip);
    super::access::button(response, tip).clicked()
}

fn title_of<'a>(snap: &'a Snapshot, show: &ShowView) -> Option<&'a TitleView> {
    let id = show.title_id.as_deref()?;
    snap.titles.iter().find(|t| t.id == id)
}

fn open_title(snap: &Snapshot, show: &ShowView, actions: &mut Vec<Action>) {
    if let Some(title) = title_of(snap, show) {
        actions.push(Action::OpenLibraryTitle(title.id.clone()));
    }
}

fn download_row(
    ui: &mut Ui,
    snap: &Snapshot,
    show: &ShowView,
    (before, after): (Option<usize>, Option<usize>),
    actions: &mut Vec<Action>,
) {
    let state = state(show);
    let (done, total) = show.planned;
    let fraction = theme::ratio(done, total);
    let amount = tf(format!(
        "{} of {}",
        theme::format_bytes(done),
        theme::format_bytes(total)
    ));
    let status = match state {
        State::Checking => RichText::new(show.check_progress.map_or_else(
            || t("Loading…").to_owned(),
            |p| tf(format!("Checking files · {:.0}%", p * 100.0)),
        ))
        .color(theme::muted()),
        State::Paused => RichText::new(tf(format!("Paused · {amount}"))).color(theme::warn()),
        State::Queued => {
            RichText::new(tf(format!("Waiting its turn · {amount}"))).color(theme::muted())
        }
        State::Downloading | State::Done => show.error.as_ref().map_or_else(
            || {
                RichText::new(tf(format!(
                    "{amount} · {:.1} MB/s · {} peers",
                    show.down_mibps * 1.048_576,
                    show.peers
                )))
                .color(theme::good())
            },
            |error| RichText::new(error).color(theme::error()),
        ),
    }
    .size(12.5);
    let color = match state {
        State::Paused => theme::warn(),
        State::Queued | State::Checking => theme::muted(),
        State::Downloading | State::Done => ACCENT,
    };
    let response = row_frame(
        ui,
        show,
        show.poster_url.as_deref(),
        (&episodes_line(show), status),
        Some((fraction, color)),
        |ui| {
            if icon_button(ui, Icon::X, t("Cancel and delete what it downloaded"), true) {
                ui.data_mut(|d| d.insert_temp(confirm_id(&show.id), true));
            }
            let paused = show.paused;
            let (icon, tip) = if paused {
                (Icon::Play, t("Resume"))
            } else {
                (Icon::Pause, t("Pause"))
            };
            if icon_button(ui, icon, tip, state != State::Checking) {
                actions.push(Action::Send(Command::PauseDownload {
                    id: show.id.clone(),
                    paused: !paused,
                }));
            }
            if icon_button(ui, Icon::ArrowDown, t("Move down"), after.is_some())
                && let Some(to) = after
            {
                actions.push(Action::Send(Command::MoveDownload {
                    id: show.id.clone(),
                    to,
                }));
            }
            if icon_button(ui, Icon::ArrowUp, t("Move up"), before.is_some())
                && let Some(to) = before
            {
                actions.push(Action::Send(Command::MoveDownload {
                    id: show.id.clone(),
                    to,
                }));
            }
        },
    );
    if response.clicked() {
        open_title(snap, show, actions);
    }
    confirm_delete(ui, &[show], t("Cancel this download?"), actions);
}

/// How long a title stays offline, and whether that's running out.
fn offline_line(title: Option<&TitleView>) -> Option<(String, bool)> {
    let t = title.filter(|t| t.keep_downloaded)?;
    let now = torrent::library::now_secs();
    Some(t.offline_until.map_or_else(
        || (crate::ui::i18n::t("Kept until removed").to_owned(), false),
        |until| {
            let soon = matches!(
                torrent::planner::offline_state(Some(until), now),
                torrent::planner::OfflineState::ExpiresSoon(_)
                    | torrent::planner::OfflineState::Expired
            );
            (
                tf(format!(
                    "Kept · {}",
                    torrent::planner::expires_label(until, now)
                )),
                soon,
            )
        },
    ))
}

/// What's on this device as cards in a grid, as many across as fit.
fn stored_grid(ui: &mut Ui, snap: &Snapshot, stored: &[Held<'_>], actions: &mut Vec<Action>) {
    let width = 2.0f32.mul_add(-MARGIN, ui.available_width());
    let gap: f32 = 16.0;
    let columns = super::home::columns_for(width, 360.0, 4);
    #[expect(clippy::cast_precision_loss, reason = "a few columns")]
    let card_w = gap.mul_add(-((columns - 1) as f32), width) / columns as f32;
    for row in stored.chunks(columns) {
        if !theme::row_on_screen(ui, STORED_CARD_H) {
            ui.add_space(gap);
            continue;
        }
        ui.horizontal(|ui| {
            ui.add_space(MARGIN);
            ui.spacing_mut().item_spacing.x = gap;
            for held in row {
                let Some(&show) = held.first() else {
                    continue;
                };
                let (rect, response) =
                    ui.allocate_exact_size(vec2(card_w, STORED_CARD_H), Sense::click());
                let response = crate::ui::access::button(response, &show.title);
                let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
                if stored_card(ui, snap, held, rect, &response) {
                    ui.data_mut(|d| d.insert_temp(confirm_id(&show.id), true));
                } else if response.clicked() {
                    open_title(snap, show, actions);
                }
                confirm_delete(ui, held, t("Delete these files?"), actions);
            }
        });
        ui.add_space(gap);
    }
}

/// One title on this device: poster, name, episodes, then its size and how
/// long it's kept, with a delete button in the corner. True when delete was
/// clicked.
fn stored_card(
    ui: &Ui,
    snap: &Snapshot,
    held: &[&ShowView],
    rect: Rect,
    response: &egui::Response,
) -> bool {
    let Some(&show) = held.first() else {
        return false;
    };
    let hover = ui
        .ctx()
        .animate_bool_with_time(response.id, response.hovered(), theme::HOVER_SECS);
    let painter = ui.painter();
    painter.rect_filled(
        rect,
        CARD_RADIUS,
        theme::surface().lerp_to_gamma(theme::surface_hover(), hover),
    );
    let poster = Rect::from_min_size(
        rect.min + vec2(12.0, 12.0),
        vec2((STORED_CARD_H - 24.0) * 2.0 / 3.0, STORED_CARD_H - 24.0),
    );
    theme::cover_or_colors(
        ui,
        show.poster_url.as_deref(),
        poster,
        2.0 / 3.0,
        8,
        theme::title_colors(&show.title),
    );
    // Delete, top right.
    let bin = Rect::from_min_size(
        pos2(rect.right() - 44.0, rect.top() + 10.0),
        vec2(32.0, 32.0),
    );
    let bin_response = ui
        .interact(bin, response.id.with("delete"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(t("Delete from this device"));
    let bin_response = super::access::button(bin_response, t("Delete from this device"));
    if bin_response.hovered() {
        painter.rect_filled(bin, theme::RADIUS_SM, theme::error().gamma_multiply(0.15));
    }
    painter.text(
        bin.center(),
        egui::Align2::CENTER_CENTER,
        icons::icon(Icon::Trash2),
        egui::FontId::proportional(16.0),
        if bin_response.hovered() {
            theme::error()
        } else {
            theme::muted().gamma_multiply(0.4f32.mul_add(hover, 0.6))
        },
    );
    let left = poster.right() + 16.0;
    let text_w = (bin.left() - 8.0 - left).max(40.0);
    if let Some(name) = super::home::fit(
        ui,
        &show.title,
        egui::FontId::new(16.0, theme::semibold()),
        theme::text(),
        text_w,
    ) {
        painter.galley(pos2(left, poster.top() + 4.0), name, theme::text());
    }
    let lines = if show.is_series {
        let mut lines = held_lines(held);
        // Two fit above the size.
        if lines.len() > 2 {
            let more = lines.len() - 1;
            lines.truncate(1);
            lines.push(tf(format!("and {more} more seasons")));
        }
        lines
    } else {
        vec![show.quality.as_ref().map_or_else(
            || t("Movie").to_owned(),
            |quality| tf(format!("Movie · {quality}")),
        )]
    };
    let mut top = poster.top() + 28.0;
    for line in &lines {
        if let Some(line) = super::home::fit(
            ui,
            line,
            egui::FontId::proportional(13.0),
            theme::muted(),
            rect.right() - 16.0 - left,
        ) {
            painter.galley(pos2(left, top), line, theme::muted());
        }
        top += 19.0;
    }
    // Chips along the bottom: size, then how long it's kept.
    let chip_y = poster.bottom() - 24.0;
    let mut x = left;
    let mut chip = |text: String, color: egui::Color32, fill: egui::Color32| {
        let galley =
            painter.layout_no_wrap(text, egui::FontId::new(12.0, theme::semibold()), color);
        let r = Rect::from_min_size(pos2(x, chip_y), vec2(galley.size().x + 16.0, 24.0));
        if r.right() > rect.right() - 12.0 {
            return;
        }
        painter.rect_filled(r, theme::RADIUS_XS, fill);
        painter.galley(
            pos2(r.left() + 8.0, r.center().y - galley.size().y / 2.0),
            galley,
            color,
        );
        x = r.right() + 8.0;
    };
    chip(
        theme::format_bytes(bytes_of(held)),
        theme::text_soft(),
        theme::wash(14),
    );
    if let Some((line, soon)) = offline_line(title_of(snap, show)) {
        let color = if soon { theme::warn() } else { theme::good() };
        chip(line, color, color.gamma_multiply(0.14));
    }
    bin_response.clicked()
}

fn confirm_id(id: &str) -> egui::Id {
    egui::Id::NULL.with(("confirm-delete-download", id))
}

/// Asks before deleting; what was watched stays either way. A title that came in
/// parts can lose just one of them.
fn confirm_delete(ui: &Ui, held: &[&ShowView], question: &str, actions: &mut Vec<Action>) {
    let Some(&show) = held.first() else {
        return;
    };
    let id = confirm_id(&show.id);
    if !ui.data(|d| d.get_temp::<bool>(id).unwrap_or(false)) {
        return;
    }
    let mut delete: Option<Vec<&str>> = None;
    let modal = egui::Modal::new(id.with("modal"))
        .frame(theme::dialog_frame(ui))
        .show(ui.ctx(), |ui| {
            ui.set_width(400.0);
            ui.label(RichText::new(question).size(17.0).strong());
            ui.add_space(6.0);
            ui.label(
                RichText::new(tf(format!(
                    "{} is deleted from this device. What you watched is kept.",
                    show.title
                )))
                .color(theme::muted()),
            );
            ui.add_space(14.0);
            if held.len() > 1 {
                egui::ScrollArea::vertical()
                    .max_height(260.0)
                    .show(ui, |ui| {
                        for part in held {
                            if part_row(ui, part) {
                                delete = Some(vec![&part.id]);
                            }
                        }
                    });
                ui.add_space(14.0);
            }
            ui.horizontal(|ui| {
                let all = if held.len() > 1 {
                    tf(format!(
                        "Delete all {}",
                        theme::format_bytes(bytes_of(held))
                    ))
                } else {
                    t("Delete").to_owned()
                };
                if theme::Btn::new(&all, theme::Kind::Danger)
                    .show(ui)
                    .clicked()
                {
                    delete = Some(held.iter().map(|s| s.id.as_str()).collect());
                }
                if theme::Btn::new(t("Keep"), theme::Kind::Secondary)
                    .show(ui)
                    .clicked()
                {
                    delete = Some(Vec::new());
                }
            });
        });
    if modal.should_close() {
        delete.get_or_insert_default();
    }
    if let Some(ids) = delete {
        ui.data_mut(|d| d.remove::<bool>(id));
        actions.extend(
            ids.into_iter()
                .map(|id| Action::Send(Command::DeleteDownload(id.to_owned()))),
        );
    }
}

/// One part of a title in the question above: its episodes, size and a button to
/// delete just it. True when that was clicked.
fn part_row(ui: &mut Ui, part: &ShowView) -> bool {
    let mut clicked = false;
    ui.horizontal(|ui| {
        ui.set_min_height(34.0);
        let name = held_lines(&[part]).join(", ");
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let tip = tf(format!("Delete {name}"));
            clicked = icon_button(ui, Icon::Trash2, &tip, true);
            ui.label(RichText::new(theme::format_bytes(part.planned.1)).color(theme::muted()));
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.add(egui::Label::new(RichText::new(&name).color(theme::text())).truncate());
            });
        });
    });
    clicked
}

#[cfg(test)]
mod tests {
    use super::*;

    fn show(planned: (u64, u64)) -> ShowView {
        ShowView {
            planned,
            loading: false,
            ..ShowView::default()
        }
    }

    fn episodes(id: &str, title: &str, season: u32, numbers: &[u32]) -> ShowView {
        ShowView {
            id: id.to_owned(),
            title_id: Some(title.to_owned()),
            is_series: true,
            episodes: numbers
                .iter()
                .map(|&n| torrent::controller::EpisodeView {
                    season: Some(season),
                    episode: Some(n),
                    size: 10,
                    downloaded: 10,
                    ..torrent::controller::EpisodeView::default()
                })
                .collect(),
            ..show((10, 10))
        }
    }

    #[test]
    fn a_title_in_parts_is_one_card_with_a_line_for_each_season() {
        let first = episodes("a", "dexter", 1, &[1, 2, 3, 4]);
        let film = show((10, 10));
        let (seventh, eighth) = (
            episodes("b", "dexter", 2, &[7]),
            episodes("c", "dexter", 2, &[8]),
        );
        let titles = by_title(&[&first, &film, &seventh, &eighth, &film]);
        assert_eq!(
            titles.iter().map(Vec::len).collect::<Vec<_>>(),
            [3, 1, 1],
            "downloads that belong to no title stay apart"
        );
        assert_eq!(bytes_of(&titles[0]), 30);
        assert_eq!(
            held_lines(&titles[0]),
            ["Season 1 · Episodes 1–4", "Season 2 · Episodes 7, 8"]
        );
        let mut pack = episodes("d", "dexter", 1, &[1, 2, 3]);
        pack.episodes[2].downloaded = 1;
        assert_eq!(held_lines(&[&pack]), ["Season 1 · Episodes 1, 2 (of 3)"]);
        assert_eq!(held_lines(&[&seventh]), ["Season 2 · Episode 7"]);
        assert_eq!(runs(&BTreeSet::from([1, 2, 3, 7, 9, 10])), "1–3, 7, 9, 10");
    }

    #[test]
    fn a_row_says_where_its_download_stands() {
        assert_eq!(state(&show((5, 10))), State::Downloading);
        assert_eq!(state(&show((10, 10))), State::Done);
        assert_eq!(
            state(&ShowView {
                paused: true,
                ..show((5, 10))
            }),
            State::Paused
        );
        assert_eq!(
            state(&ShowView {
                queued: true,
                ..show((5, 10))
            }),
            State::Queued
        );
        assert_eq!(
            state(&ShowView {
                loading: true,
                ..show((0, 0))
            }),
            State::Checking
        );
    }
}
