//! The title page's episode list and its download buttons.

use super::{
    ACCENT, Action, Command, Icon, MARGIN, RichText, Snapshot, Title, Ui, downloaded, egui,
    episode_key, episode_tile, episodes_skeleton, find, icons, local, play_local, theme,
};
use crate::ui::i18n::{t, tf};

pub(super) fn episodes(
    ui: &mut Ui,
    snap: &Snapshot,
    title: &Title,
    id: &str,
    selected: &mut Option<String>,
    jump: bool,
    actions: &mut Vec<Action>,
) {
    let meta = title.metadata.clone().unwrap_or_default();
    let mut seasons: Vec<u32> = meta.episodes.iter().map(|e| e.season).collect();
    seasons.sort_unstable();
    seasons.dedup();
    if seasons.is_empty() {
        if snap.detail.loading {
            episodes_skeleton(ui);
        } else {
            ui.horizontal(|ui| {
                ui.add_space(MARGIN);
                ui.label(
                    RichText::new(t("The list of episodes couldn't be found."))
                        .color(theme::muted()),
                );
            });
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.add_space(MARGIN);
                if theme::secondary_button(ui, t("Try again")).clicked() {
                    actions.push(super::load_again(title));
                }
            });
        }
        return;
    }
    let season_id = ui.scope_id().with(("season", id));
    let jumped_to = selected
        .as_deref()
        .and_then(torrent::library::parse_episode_key)
        .filter(|_| jump)
        .map(|(s, _)| s);
    let mut season: u32 = jumped_to
        .or_else(|| ui.data_mut(|d| d.get_temp(season_id)))
        .unwrap_or_else(|| {
            // Start on the season of the episode watched last.
            title
                .progress
                .iter()
                .max_by_key(|(_, p)| p.last_watched_at)
                .and_then(|(k, _)| torrent::library::parse_episode_key(k))
                .map_or(seasons[0], |(s, _)| s)
        });
    if !seasons.contains(&season) {
        season = seasons[0];
    }
    let in_season: Vec<&torrent::metadata::EpisodeMeta> = meta
        .episodes
        .iter()
        .filter(|e| e.season == season)
        .collect();
    let watched = in_season
        .iter()
        .filter(|e| {
            title
                .progress
                .get(&episode_key(e.season, e.episode))
                .is_some_and(|p| p.watched)
        })
        .count();
    let view_id = ui.scope_id().with("episodes-list-view");
    let mut list_view: bool = ui.data_mut(|d| d.get_temp(view_id)).unwrap_or(false);
    if let Some(picked) = super::super::title_page::season_header(
        ui,
        &seasons,
        season,
        watched,
        in_season.len(),
        Some(&mut list_view),
    ) {
        season = picked;
    }
    ui.data_mut(|d| {
        d.insert_temp(season_id, season);
        d.insert_temp(view_id, list_view);
    });
    download_buttons(ui, snap, title, &meta, season, actions);
    super::choose::dialog(ui, snap, title, &meta, season, actions);
    let next = snap
        .titles
        .iter()
        .find(|t| t.id == title.id)
        .and_then(|t| t.up_next.as_ref())
        .map(|n| n.key.clone());
    let playing = snap
        .now_playing_direct
        .as_ref()
        .filter(|(t, _)| *t == title.id)
        .map(|(_, key)| key.clone());
    let artwork = meta.backdrop_url.as_deref().or(meta.poster_url.as_deref());
    let draw_episode = |ui: &mut Ui, episode: &&torrent::metadata::EpisodeMeta, width: f32| {
        let key = episode_key(episode.season, episode.episode);
        let on_disk = local(snap, &key);
        let progress = title.progress.get(&key);
        let watched = progress.is_some_and(|p| p.watched);
        let mut details = Vec::new();
        match progress.filter(|p| p.in_progress() && p.duration_secs > 0.0) {
            Some(p) => details.push(tf(format!(
                "{} left",
                theme::format_time((p.duration_secs - p.position_secs).max(0.0))
            ))),
            None => details.extend(
                episode
                    .runtime
                    .or_else(|| progress.map(|p| episode_tile::minutes(p.duration_secs)))
                    .and_then(episode_tile::runtime),
            ),
        }
        if !list_view {
            details.extend(episode.aired.as_deref().and_then(episode_tile::aired));
        }
        let coming = episode.coming();
        let state = match on_disk {
            _ if coming.is_some() => coming.map(|day| (episode_tile::coming(day), theme::warn())),
            Some(v) if v.deleted => None,
            Some(v) => Some(match downloaded(snap, v) {
                Some(f) if f < 0.999 => (tf(format!("Downloading {:.0}%", f * 100.0)), ACCENT),
                _ => (t("Downloaded").to_owned(), theme::good()),
            }),
            None => None,
        };
        let is_playing = playing.as_deref() == Some(key.as_str());
        let spoiler_hidden = !watched && !is_playing && snap.settings.spoiler_shield;
        let card = episode_tile::Tile {
            still: episode.still_url.clone(),
            artwork,
            show: title.name.as_str(),
            number: Some(episode.episode),
            name: if episode.name.is_empty()
                || (spoiler_hidden && snap.settings.spoiler_hide_titles)
            {
                tf(format!("Episode {}", episode.episode))
            } else {
                episode.name.clone()
            },
            details,
            state,
            overview: Some(episode.overview.as_str()),
            progress: progress.filter(|p| p.duration_secs > 0.0).map_or(0.0, |p| {
                #[expect(clippy::cast_possible_truncation, reason = "a 0–1 fraction")]
                let f = (p.position_secs / p.duration_secs).clamp(0.0, 1.0) as f32;
                f
            }),
            watched,
            playing: is_playing,
            up_next: next.as_deref() == Some(key.as_str()),
            selected: selected.as_deref() == Some(key.as_str()),
            can_delete: false,
            tip: Some(if on_disk.is_some_and(|v| !v.deleted) {
                t("Play from your library. Right-click for other streams.")
            } else {
                t("Play the best stream. Right-click to pick one yourself.")
            }),
            spoiler_hidden,
        };
        let clicked = if list_view {
            episode_tile::show_row(ui, &card, width)
        } else {
            episode_tile::show(ui, &card, width)
        };
        match clicked {
            episode_tile::Clicked::Play => {
                if let Some(video) = on_disk {
                    play_local(title, video, actions);
                } else {
                    *selected = Some(key.clone());
                    actions.push(find(title, &key, true));
                }
            }
            episode_tile::Clicked::Streams => {
                *selected = Some(key.clone());
                actions.push(find(title, &key, false));
            }
            episode_tile::Clicked::ToggleWatched => {
                actions.push(Action::Send(Command::SetVideoWatched {
                    title: title.id.clone(),
                    video_key: Some(key.clone()),
                    watched: !watched,
                }));
            }
            episode_tile::Clicked::Delete | episode_tile::Clicked::Nothing => {}
        }
    };
    if list_view {
        episode_tile::list(ui, &in_season, draw_episode);
    } else {
        episode_tile::grid(ui, &in_season, draw_episode);
    }
}

/// How many episodes "Download next" offers.
pub(super) const DOWNLOAD_NEXT: [usize; 3] = [3, 5, 10];

/// Sizes of a title's episodes in its torrents, to guess what others take.
pub(super) fn known_sizes(snap: &Snapshot, title: &str) -> Vec<u64> {
    snap.shows
        .iter()
        .filter(|s| s.title_id.as_deref() == Some(title))
        .flat_map(|s| s.episodes.iter().map(|e| e.size))
        .collect()
}

/// Whether an episode is on the computer or on its way. One that is merely
/// listed in a season's torrent, with nothing of it fetched, is neither.
pub(super) fn here_or_coming(snap: &Snapshot, key: &str) -> bool {
    let videos = snap.detail.local.iter();
    videos.filter(|v| v.key == key && !v.deleted).any(|v| {
        let show = snap.shows.iter().find(|s| s.id == v.show && !s.loading);
        v.file
            || show
                .and_then(|s| s.episodes.iter().find(|e| e.file_id == v.file_id))
                .is_none_or(|e| e.asked || e.wanted || e.downloaded >= e.size)
    })
}

/// Download season / Download next N, asking first when it may not fit on
/// the drive.
pub(super) fn download_buttons(
    ui: &mut Ui,
    snap: &Snapshot,
    title: &Title,
    meta: &torrent::metadata::Metadata,
    season: u32,
    actions: &mut Vec<Action>,
) {
    use torrent::planner::{self, Airing, GrabScope};
    let mut episodes: Vec<&torrent::metadata::EpisodeMeta> =
        meta.episodes.iter().filter(|e| e.season > 0).collect();
    episodes.sort_by_key(|e| (e.season, e.episode));
    let keys: Vec<String> = episodes
        .iter()
        .map(|e| episode_key(e.season, e.episode))
        .collect();
    let airings: Vec<(u32, Airing<'_>)> = episodes
        .iter()
        .zip(&keys)
        .map(|(e, key)| {
            (
                e.season,
                Airing {
                    key,
                    aired: e.aired.as_deref().and_then(torrent::calendar::day_of),
                    watched: title.progress.get(key).is_some_and(|p| p.watched),
                    held: here_or_coming(snap, key),
                },
            )
        })
        .collect();
    let today = torrent::calendar::today();
    let known = known_sizes(snap, &title.id);
    let runtime = episodes.iter().find_map(|e| e.runtime);
    let confirm_id = ui.scope_id().with(("download-confirm", &title.id));
    let mut ask: Option<(GrabScope, usize)> = None;
    ui.add_space(2.0);
    ui.horizontal(|ui| {
        ui.add_space(MARGIN);
        ui.spacing_mut().item_spacing.x = 8.0;
        ui.label(
            RichText::new(icons::with_label(Icon::Download, t("Download")))
                .size(13.0)
                .color(theme::muted()),
        );
        ui.add_space(4.0);
        let season_count = planner::to_download(&airings, today, GrabScope::Season(season)).len();
        let label = tf(format!("Season {season}"));
        if theme::Btn::new(&label, theme::Kind::Secondary)
            .size(theme::Size::Small)
            .enabled(season_count > 0)
            .show(ui)
            .on_hover_text(if season_count == 0 {
                t("Every aired episode of this season is here, watched or on its way.").to_owned()
            } else {
                tf(format!(
                    "Fetch the {season_count} aired episodes you haven't got or watched."
                ))
            })
            .clicked()
        {
            ask = Some((GrabScope::Season(season), season_count));
        }
        for n in DOWNLOAD_NEXT {
            let count = planner::to_download(&airings, today, GrabScope::Next(n)).len();
            let label = tf(format!("Next {n}"));
            if theme::Btn::new(&label, theme::Kind::Secondary)
                .size(theme::Size::Small)
                .enabled(count > 0)
                .show(ui)
                .on_hover_text(if count == 0 {
                    t("No more aired episodes to download.").to_owned()
                } else {
                    tf(format!(
                        "Download the next {n} episodes you don't have yet."
                    ))
                })
                .clicked()
            {
                ask = Some((GrabScope::Next(n), count));
            }
        }
        if theme::Btn::new(t("Choose…"), theme::Kind::Secondary)
            .size(theme::Size::Small)
            .show(ui)
            .on_hover_text(t("Pick the episodes to download."))
            .clicked()
        {
            super::choose::open(ui, &title.id, false);
        }
    });
    // Room between the controls and the episodes they act on.
    ui.add_space(26.0);
    if let Some((scope, count)) = ask {
        let needed = planner::estimate_bytes(&known, runtime, count);
        if planner::fits_on_disk(snap.free_space, needed) {
            actions.push(Action::Send(Command::DownloadEpisodes {
                title: title.id.clone(),
                scope,
            }));
        } else {
            ui.data_mut(|d| d.insert_temp(confirm_id, (scope_code(scope), needed)));
        }
    }
    let pending: Option<(i64, u64)> = ui.data(|d| d.get_temp(confirm_id));
    let Some((code, needed)) = pending else {
        return;
    };
    let mut answer = None;
    egui::Modal::new(confirm_id.with("modal"))
        .frame(theme::dialog_frame(ui))
        .show(ui.ctx(), |ui| {
            ui.set_width(380.0);
            ui.label(RichText::new(t("Not enough space?")).size(17.0).strong());
            ui.add_space(6.0);
            ui.label(
            RichText::new(tf(format!(
                "This needs about {}, and the drive has {} free. Downloads stop when it fills up.",
                theme::format_bytes(needed),
                theme::format_bytes(snap.free_space.unwrap_or(0)),
            )))
            .color(theme::muted()),
        );
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                if theme::Btn::new(t("Download anyway"), theme::Kind::Primary)
                    .show(ui)
                    .clicked()
                {
                    answer = Some(true);
                }
                if theme::Btn::new(t("Cancel"), theme::Kind::Secondary)
                    .show(ui)
                    .clicked()
                {
                    answer = Some(false);
                }
            });
        });
    if let Some(go) = answer {
        ui.data_mut(|d| d.remove::<(i64, u64)>(confirm_id));
        if go {
            actions.push(Action::Send(Command::DownloadEpisodes {
                title: title.id.clone(),
                scope: scope_of(code),
            }));
        }
    }
}

/// A scope kept in egui's memory as one number: a season as itself, the
/// next N as -N.
pub(super) fn scope_code(scope: torrent::planner::GrabScope) -> i64 {
    match scope {
        torrent::planner::GrabScope::Season(s) => i64::from(s),
        torrent::planner::GrabScope::Next(n) => -i64::try_from(n).unwrap_or(1),
    }
}

pub(super) fn scope_of(code: i64) -> torrent::planner::GrabScope {
    if code < 0 {
        torrent::planner::GrabScope::Next(usize::try_from(-code).unwrap_or(1))
    } else {
        torrent::planner::GrabScope::Season(u32::try_from(code).unwrap_or(1))
    }
}
