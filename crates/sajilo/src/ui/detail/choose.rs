//! Picking which episodes of a series to download for offline: a whole season,
//! or any of them, with what they take on the drive.

use std::collections::BTreeSet;

use eframe::egui::{self, Align, Layout, RichText, Ui};
use torrent::controller::{Command, Snapshot};
use torrent::library::{Title, episode_key};
use torrent::metadata::{EpisodeMeta, Metadata};
use torrent::planner;

use super::super::Action;
use super::super::access;
use super::super::i18n::{t, tf};
use super::super::theme;

const WIDTH: f32 = 460.0;
const ROW_H: f32 = 34.0;
const LIST_H: f32 = 306.0;

/// What is ticked while the list is open.
#[derive(Debug, Clone, Default)]
struct Choice {
    /// The season listed; `None` until the page says which one is open.
    season: Option<u32>,
    keys: BTreeSet<String>,
    /// Starts with all of the season ticked.
    whole: bool,
    /// Keep them once watched.
    keep: bool,
}

/// How an episode stands, for whether it can be ticked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Standing {
    Here,
    Coming,
    Watched,
    /// Not aired yet, with the day it does.
    Later(i64),
    Free,
}

fn choice_id(title: &str) -> egui::Id {
    egui::Id::NULL.with(("choose-episodes", title))
}

/// Opens the list: with all of the open season ticked and kept once watched
/// (`whole`), or with nothing ticked.
pub(super) fn open(ui: &Ui, title: &str, whole: bool) {
    let choice = Choice {
        whole,
        keep: whole,
        ..Choice::default()
    };
    ui.data_mut(|d| d.insert_temp(choice_id(title), choice));
}

pub(super) fn standing(snap: &Snapshot, title: &Title, e: &EpisodeMeta, today: i64) -> Standing {
    let key = episode_key(e.season, e.episode);
    if super::episodes::here_or_coming(snap, &key) {
        let coming = snap
            .detail
            .local
            .iter()
            .filter(|v| v.key == key && !v.deleted)
            .filter_map(|v| super::downloaded(snap, v))
            .fold(None, |best: Option<f32>, f| {
                Some(best.map_or(f, |b| b.max(f)))
            })
            .is_some_and(|best| best < 1.0);
        return if coming {
            Standing::Coming
        } else {
            Standing::Here
        };
    }
    if title.progress.get(&key).is_some_and(|p| p.watched) {
        return Standing::Watched;
    }
    match e.aired.as_deref().and_then(torrent::calendar::day_of) {
        Some(day) if day > today => Standing::Later(day),
        _ => Standing::Free,
    }
}

/// The list, while it is open. `season` is the one the page shows.
pub(super) fn dialog(
    ui: &Ui,
    snap: &Snapshot,
    title: &Title,
    meta: &Metadata,
    season: u32,
    actions: &mut Vec<Action>,
) {
    let id = choice_id(&title.id);
    let Some(mut choice) = ui.data(|d| d.get_temp::<Choice>(id)) else {
        return;
    };
    let today = torrent::calendar::today();
    let shown = *choice.season.get_or_insert(season);
    let rows = rows(snap, title, meta, shown, today);
    if std::mem::take(&mut choice.whole) {
        choice.keys = free_keys(&rows).collect();
    }
    let mut done = false;
    let modal = egui::Modal::new(id.with("modal"))
        .frame(theme::dialog_frame(ui))
        .show(ui.ctx(), |ui| {
            ui.set_width(WIDTH);
            ui.label(RichText::new(t("Download for offline")).size(17.0).strong());
            ui.add_space(2.0);
            ui.label(RichText::new(&title.name).color(theme::muted()));
            ui.add_space(14.0);
            top_row(ui, title, meta, &rows, &mut choice);
            ui.add_space(8.0);
            list(ui, &rows, today, &mut choice);
            ui.add_space(12.0);
            done = footer(ui, snap, title, meta, &mut choice, actions);
        });
    if done || modal.should_close() {
        ui.data_mut(|d| d.remove::<Choice>(id));
    } else {
        ui.data_mut(|d| d.insert_temp(id, choice));
    }
}

type Row<'a> = (&'a EpisodeMeta, Standing);

fn rows<'a>(
    snap: &Snapshot,
    title: &Title,
    meta: &'a Metadata,
    season: u32,
    today: i64,
) -> Vec<Row<'a>> {
    let mut rows: Vec<Row<'a>> = meta
        .episodes
        .iter()
        .filter(|e| e.season == season)
        .map(|e| (e, standing(snap, title, e, today)))
        .collect();
    rows.sort_by_key(|(e, _)| e.episode);
    rows
}

fn free_keys<'a>(rows: &'a [Row<'_>]) -> impl Iterator<Item = String> + 'a {
    rows.iter()
        .filter(|(_, s)| *s == Standing::Free)
        .map(|(e, _)| episode_key(e.season, e.episode))
}

/// The season, and ticking all of it at once.
fn top_row(ui: &mut Ui, title: &Title, meta: &Metadata, rows: &[Row<'_>], choice: &mut Choice) {
    let seasons: BTreeSet<u32> = meta
        .episodes
        .iter()
        .map(|e| e.season)
        .filter(|s| *s > 0)
        .collect();
    let shown = choice.season.unwrap_or(1);
    ui.horizontal(|ui| {
        let name = tf(format!("Season {shown}"));
        if seasons.len() > 1 {
            egui::ComboBox::from_id_salt(("choose-season", &title.id))
                .selected_text(name)
                .show_ui(ui, |ui| {
                    for season in seasons {
                        let label = tf(format!("Season {season}"));
                        ui.selectable_value(&mut choice.season, Some(season), label);
                    }
                });
        } else {
            ui.label(RichText::new(name).strong());
        }
        let free: Vec<String> = free_keys(rows).collect();
        let all = !free.is_empty() && free.iter().all(|k| choice.keys.contains(k));
        let label = if all { t("Clear") } else { t("Whole season") };
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if theme::Btn::new(label, theme::Kind::Secondary)
                .size(theme::Size::Small)
                .enabled(!free.is_empty())
                .show(ui)
                .clicked()
            {
                for key in free {
                    if all {
                        choice.keys.remove(&key);
                    } else {
                        choice.keys.insert(key);
                    }
                }
            }
        });
    });
}

fn list(ui: &mut Ui, rows: &[Row<'_>], today: i64, choice: &mut Choice) {
    ui.spacing_mut().item_spacing.y = 0.0;
    egui::ScrollArea::vertical()
        .id_salt(("choose-list", choice.season))
        .max_height(LIST_H)
        .auto_shrink([false, true])
        .show_rows(ui, ROW_H, rows.len(), |ui, range| {
            for (episode, standing) in rows.get(range).unwrap_or_default() {
                row(ui, episode, standing, today, choice);
            }
        });
}

fn row(ui: &mut Ui, e: &EpisodeMeta, standing: &Standing, today: i64, choice: &mut Choice) {
    let key = episode_key(e.season, e.episode);
    let state = match standing {
        Standing::Here => t("Downloaded").to_owned(),
        Standing::Coming => t("Downloading").to_owned(),
        Standing::Watched => t("Watched").to_owned(),
        Standing::Later(day) => torrent::calendar::label(*day, today),
        Standing::Free => String::new(),
    };
    let size = egui::vec2(ui.available_width(), ROW_H);
    let layout = Layout::right_to_left(Align::Center);
    ui.allocate_ui_with_layout(size, layout, |ui| {
        ui.add_space(10.0);
        let color = if *standing == Standing::Here {
            theme::good()
        } else {
            theme::muted()
        };
        ui.label(RichText::new(state).size(12.5).color(color));
        ui.add_space(8.0);
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            // A long name ends in "…" before the word on the right.
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
            let free = *standing == Standing::Free;
            let mut on = choice.keys.contains(&key) || *standing == Standing::Here;
            let label = if e.name.is_empty() {
                format!("{}", e.episode)
            } else {
                format!("{}. {}", e.episode, e.name)
            };
            let tick = egui::Checkbox::new(&mut on, egui::WidgetText::from(label));
            let response = ui.add_enabled(free, tick).on_disabled_hover_text(
                if *standing == Standing::Watched {
                    t("Mark it as unwatched to download it again.")
                } else {
                    ""
                },
            );
            if response.changed() {
                if on {
                    choice.keys.insert(key);
                } else {
                    choice.keys.remove(&key);
                }
            }
        });
    });
}

/// How long they are kept, what they take, and the buttons. Whether it is over.
fn footer(
    ui: &mut Ui,
    snap: &Snapshot,
    title: &Title,
    meta: &Metadata,
    choice: &mut Choice,
    actions: &mut Vec<Action>,
) -> bool {
    ui.horizontal(|ui| {
        let what = "Keep for 30 days, even once watched";
        access::in_row(ui, what, |ui| theme::switch(ui, &mut choice.keep));
        ui.label(t(what));
    });
    ui.add_space(8.0);
    let count = choice.keys.len();
    let needed = planner::estimate_bytes(
        &super::episodes::known_sizes(snap, &title.id),
        meta.episodes.iter().find_map(|e| e.runtime),
        count,
    );
    let fits = planner::fits_on_disk(snap.free_space, needed);
    let takes = theme::format_bytes(if count == 0 { 0 } else { needed });
    ui.label(
        RichText::new(tf(snap.free_space.map_or_else(
            || format!("About {takes}"),
            |free| format!("About {takes} · {} free", theme::format_bytes(free)),
        )))
        .size(12.5)
        .color(if fits { theme::muted() } else { theme::warn() }),
    );
    ui.add_space(14.0);
    let mut done = false;
    ui.horizontal(|ui| {
        let go = match count {
            0 => t("Keep what is here").to_owned(),
            1 => t("Download 1 episode").to_owned(),
            n => tf(format!("Download {n} episodes")),
        };
        if theme::Btn::new(&go, theme::Kind::Primary)
            .enabled(count > 0 || choice.keep)
            .show(ui)
            .clicked()
        {
            actions.push(Action::Send(Command::DownloadChosen {
                title: title.id.clone(),
                keys: choice.keys.iter().cloned().collect(),
                keep: choice.keep,
            }));
            done = true;
        }
        done |= theme::Btn::new(t("Cancel"), theme::Kind::Secondary)
            .show(ui)
            .clicked();
    });
    done
}
