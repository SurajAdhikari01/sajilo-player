//! The Downloads page: what is downloading, in queue order, with pause,
//! resume, reorder and cancel; then what is on this device, with how long
//! offline titles stay; and the drive's free space.

use eframe::egui::{self, Align, Layout, Rect, RichText, Sense, Ui, pos2, vec2};
use torrent::controller::{Command, ShowView, Snapshot, TitleView};

use super::Action;
use super::icons::{self, Icon};
use super::theme::{self, ACCENT, MARGIN};

const ROW_HEIGHT: f32 = 100.0;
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
    header(ui, snap, actions);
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
    if active.is_empty() && stored.is_empty() {
        ui.add_space(60.0);
        ui.vertical_centered(|ui| {
            ui.label(icons::sized(Icon::Download, 40.0).color(theme::muted()));
            ui.add_space(10.0);
            ui.label(RichText::new("Nothing downloaded yet").size(18.0).strong());
            ui.label(
                RichText::new(
                    "Open a series and choose Download season or Download next, or save a title for offline.",
                )
                .color(theme::muted()),
            );
        });
        return;
    }
    if !active.is_empty() {
        section(ui, "Downloading", active.len());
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
        section(ui, "On this device", stored.len());
        for show in stored {
            stored_row(ui, snap, show, actions);
        }
    }
    ui.add_space(30.0);
}

fn header(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    ui.horizontal(|ui| {
        ui.add_space(MARGIN);
        if let Some(free) = snap.free_space {
            let low = !torrent::planner::fits_on_disk(Some(free), 0);
            ui.label(
                RichText::new(icons::with_label(
                    Icon::HardDrive,
                    &format!("{} free", theme::format_bytes(free)),
                ))
                .size(13.5)
                .color(if low { theme::warn() } else { theme::muted() }),
            )
            .on_hover_text(snap.settings.download_dir.display().to_string());
        }
        ui.add_space(8.0);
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
            super::settings::stepper(ui, &mut at_once, 0, 10);
            ui.label(
                RichText::new(if at_once == 0 {
                    "Download all at once".to_owned()
                } else {
                    "Download at once".to_owned()
                })
                .size(13.0)
                .color(theme::muted()),
            )
            .on_hover_text(
                "How many downloads run together, first in the list first. 0 runs them all.",
            );
            if at_once != snap.settings.downloads_at_once {
                let mut settings = (*snap.settings).clone();
                settings.downloads_at_once = at_once;
                actions.push(Action::UpdateSettings(settings));
            }
        });
    });
    ui.add_space(12.0);
}

fn section(ui: &mut Ui, heading: &str, count: usize) {
    ui.horizontal(|ui| {
        ui.add_space(MARGIN);
        ui.label(
            RichText::new(heading)
                .size(17.0)
                .strong()
                .color(theme::text()),
        );
        ui.label(
            RichText::new(count.to_string())
                .size(13.0)
                .color(theme::muted()),
        );
    });
    ui.add_space(6.0);
}

/// The episodes a download is fetching or holds, for its row.
fn episodes_line(show: &ShowView, done: bool) -> String {
    if !show.is_series {
        return show.quality.clone().unwrap_or_default();
    }
    let labels: Vec<&str> = show
        .episodes
        .iter()
        .filter(|e| !e.deleted && (done || e.downloaded < e.size))
        .filter(|e| done || e.wanted || show.paused || show.queued)
        .map(|e| e.label.as_str())
        .collect();
    match labels.as_slice() {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [first, .., last] if labels.len() > 3 => {
            format!("{first} – {last} ({} episodes)", labels.len())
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
    let inner = Rect::from_min_max(
        pos2(rect.left() + MARGIN, rect.top() + 6.0),
        pos2(rect.right() - MARGIN, rect.bottom() - 6.0),
    );
    if response.hovered() {
        ui.painter().rect_filled(inner, 10, theme::surface_hover());
    } else {
        ui.painter().rect_filled(inner, 10, theme::surface());
    }
    let thumb_height = inner.height() - 16.0;
    let thumb = Rect::from_center_size(
        pos2(
            inner.left() + 10.0 + THUMB.x * thumb_height / THUMB.y / 2.0,
            inner.center().y,
        ),
        vec2(THUMB.x * thumb_height / THUMB.y, thumb_height),
    );
    if let Some(url) = poster {
        theme::paint_cover(ui, url, thumb, 2.0 / 3.0, 6);
    } else {
        ui.painter().rect_filled(thumb, 6, theme::surface_highest());
    }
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
                .size(15.0)
                .strong()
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
        theme::progress_line(ui, bar, fraction, color);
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
    let amount = format!(
        "{} of {}",
        theme::format_bytes(done),
        theme::format_bytes(total)
    );
    let status = match state {
        State::Checking => RichText::new(show.check_progress.map_or_else(
            || "Loading…".to_owned(),
            |p| format!("Checking files · {:.0}%", p * 100.0),
        ))
        .color(theme::muted()),
        State::Paused => RichText::new(format!("Paused · {amount}")).color(theme::warn()),
        State::Queued => {
            RichText::new(format!("Waiting its turn · {amount}")).color(theme::muted())
        }
        State::Downloading | State::Done => show.error.as_ref().map_or_else(
            || {
                RichText::new(format!(
                    "{amount} · {:.1} MB/s · {} peers",
                    show.down_mibps * 1.048_576,
                    show.peers
                ))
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
        (&episodes_line(show, false), status),
        Some((fraction, color)),
        |ui| {
            if icon_button(ui, Icon::X, "Cancel and delete what it downloaded", true) {
                ui.data_mut(|d| d.insert_temp(confirm_id(&show.id), true));
            }
            let paused = show.paused;
            let (icon, tip) = if paused {
                (Icon::Play, "Resume")
            } else {
                (Icon::Pause, "Pause")
            };
            if icon_button(ui, icon, tip, state != State::Checking) {
                actions.push(Action::Send(Command::PauseDownload {
                    id: show.id.clone(),
                    paused: !paused,
                }));
            }
            if icon_button(ui, Icon::ArrowDown, "Move down", after.is_some())
                && let Some(to) = after
            {
                actions.push(Action::Send(Command::MoveDownload {
                    id: show.id.clone(),
                    to,
                }));
            }
            if icon_button(ui, Icon::ArrowUp, "Move up", before.is_some())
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
    confirm_delete(ui, show, "Cancel this download?", actions);
}

fn stored_row(ui: &mut Ui, snap: &Snapshot, show: &ShowView, actions: &mut Vec<Action>) {
    let title = title_of(snap, show);
    let now = torrent::library::now_secs();
    let mut line = theme::format_bytes(show.planned.1);
    let mut color = theme::muted();
    if let Some(t) = title.filter(|t| t.keep_downloaded) {
        line.push_str("  ·  ");
        match t.offline_until {
            Some(until) => {
                let label = torrent::planner::expires_label(until, now);
                if matches!(
                    torrent::planner::offline_state(Some(until), now),
                    torrent::planner::OfflineState::ExpiresSoon(_)
                        | torrent::planner::OfflineState::Expired
                ) {
                    color = theme::warn();
                }
                line.push_str("Kept offline · ");
                line.push_str(&label);
            }
            None => line.push_str("Kept offline"),
        }
    }
    let response = row_frame(
        ui,
        show,
        show.poster_url.as_deref(),
        (
            &episodes_line(show, true),
            RichText::new(line).size(12.5).color(color),
        ),
        None,
        |ui| {
            if icon_button(ui, Icon::Trash2, "Delete from this device", true) {
                ui.data_mut(|d| d.insert_temp(confirm_id(&show.id), true));
            }
        },
    );
    if response.clicked() {
        open_title(snap, show, actions);
    }
    confirm_delete(ui, show, "Delete these files?", actions);
}

fn confirm_id(id: &str) -> egui::Id {
    egui::Id::NULL.with(("confirm-delete-download", id))
}

/// Asks before deleting; what was watched stays either way.
fn confirm_delete(ui: &Ui, show: &ShowView, question: &str, actions: &mut Vec<Action>) {
    let id = confirm_id(&show.id);
    if !ui.data(|d| d.get_temp::<bool>(id).unwrap_or(false)) {
        return;
    }
    let mut answer = None;
    egui::Modal::new(id.with("modal")).show(ui.ctx(), |ui| {
        ui.set_width(360.0);
        ui.label(RichText::new(question).size(17.0).strong());
        ui.add_space(6.0);
        ui.label(
            RichText::new(format!(
                "{} is deleted from this device. What you watched is kept.",
                show.title
            ))
            .color(theme::muted()),
        );
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            if theme::Btn::new("Delete", theme::Kind::Danger)
                .show(ui)
                .clicked()
            {
                answer = Some(true);
            }
            if theme::Btn::new("Keep", theme::Kind::Secondary)
                .show(ui)
                .clicked()
            {
                answer = Some(false);
            }
        });
    });
    if let Some(delete) = answer {
        ui.data_mut(|d| d.remove::<bool>(id));
        if delete {
            actions.push(Action::Send(Command::DeleteDownload(show.id.clone())));
        }
    }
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
