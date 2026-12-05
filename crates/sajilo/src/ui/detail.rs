//! A title's page for anything found through search or an add-on: backdrop,
//! poster and details, then the episodes (or the film) with the stream picker.
//!
//! Unwatched episode stills are veiled so they don't give the plot away; hovering
//! one shows it. Episodes a torrent in the library holds are marked and play from
//! disk with one click; the rest open the stream picker.

use eframe::egui::{self, Color32, FontId, Rect, RichText, Sense, Ui, pos2, vec2};
use torrent::controller::{Command, LocalVideo, Snapshot, StreamRequest};
use torrent::library::{MOVIE_KEY, Title, TitleKind, episode_key};
use torrent::planner::QualityProfile;

use super::Action;
use super::icons::{self, Icon};
use super::stream_picker;
use super::theme::{self, ACCENT, BG, GOOD, MARGIN, MUTED, SURFACE, TEXT};

const STILL: egui::Vec2 = egui::vec2(160.0, 90.0);

pub fn show(
    ui: &mut Ui,
    snap: &Snapshot,
    id: &str,
    focus: &mut Option<(String, String)>,
    actions: &mut Vec<Action>,
) {
    let detail = &snap.detail;
    let Some(title) = detail.title.as_ref().filter(|_| detail.id == id) else {
        ui.add_space(80.0);
        ui.vertical_centered(|ui| {
            ui.spinner();
        });
        return;
    };
    header(ui, title, detail, &snap.settings.profiles, actions);
    if let Some(error) = &detail.error {
        ui.horizontal(|ui| {
            ui.add_space(MARGIN);
            ui.label(
                RichText::new(format!("Couldn't load all details: {error}"))
                    .size(12.5)
                    .color(MUTED),
            );
        });
    }
    ui.add_space(18.0);

    let selected_id = ui.scope_id().with(("selected-video", id));
    let mut selected: Option<String> = ui.data_mut(|d| d.get_temp(selected_id));
    // Opened from Continue watching or Next up: jump to that video.
    let jump = focus.as_ref().is_some_and(|(t, _)| t == id);
    if jump && let Some((_, key)) = focus.take() {
        selected = Some(key);
    }
    // A film has one video: look for its streams straight away.
    if title.kind == TitleKind::Movie && selected.is_none() {
        selected = Some(MOVIE_KEY.to_owned());
    }

    up_next(ui, snap, title, &mut selected, actions);

    let width = 2.0f32.mul_add(-MARGIN, ui.available_width());
    let side_by_side = width > 1150.0 && title.kind == TitleKind::Series;
    ui.horizontal_top(|ui| {
        ui.add_space(MARGIN);
        if title.kind == TitleKind::Series {
            let list_width = if side_by_side { width * 0.48 } else { width };
            ui.allocate_ui(vec2(list_width, 0.0), |ui| {
                ui.set_width(list_width);
                ui.vertical(|ui| episodes(ui, snap, title, id, &mut selected, jump, actions));
            });
            if side_by_side {
                ui.add_space(24.0);
                let picker_width = width - list_width - 24.0;
                ui.allocate_ui(vec2(picker_width, 0.0), |ui| {
                    ui.set_width(picker_width);
                    ui.vertical(|ui| picker(ui, snap, title, selected.as_deref(), actions));
                });
            }
        } else {
            ui.allocate_ui(vec2(width, 0.0), |ui| {
                ui.set_width(width);
                ui.vertical(|ui| picker(ui, snap, title, selected.as_deref(), actions));
            });
        }
    });
    if title.kind == TitleKind::Series && !side_by_side && selected.is_some() {
        ui.add_space(18.0);
        ui.horizontal(|ui| {
            ui.add_space(MARGIN);
            ui.allocate_ui(vec2(width, 0.0), |ui| {
                ui.set_width(width);
                ui.vertical(|ui| picker(ui, snap, title, selected.as_deref(), actions));
            });
        });
    }
    ui.data_mut(|d| d.insert_temp(selected_id, selected));
    if let Some(meta) = title.metadata.as_ref() {
        if !meta.cast.is_empty() {
            ui.add_space(28.0);
            cast_row(ui, &meta.cast, actions);
        }
        if !meta.recommendations.is_empty() {
            ui.add_space(24.0);
            related_row(ui, &meta.recommendations, actions);
        }
    }
    ui.add_space(48.0);
}

/// The copy of `key` a torrent of the open title holds: on disk, else deleted
/// after watching (playing it downloads it again).
fn local<'a>(snap: &'a Snapshot, key: &str) -> Option<&'a LocalVideo> {
    snap.detail.local.iter().find(|v| v.key == key)
}

/// How much of a local video is downloaded, 0–1, once its torrent is loaded.
fn downloaded(snap: &Snapshot, video: &LocalVideo) -> Option<f32> {
    let episode = snap
        .shows
        .iter()
        .find(|s| s.id == video.show && !s.loading)?
        .episodes
        .iter()
        .find(|e| e.file_id == video.file_id)?;
    #[expect(clippy::cast_precision_loss, reason = "a 0–1 fraction")]
    let fraction = episode.downloaded as f32 / episode.size.max(1) as f32;
    Some(fraction.clamp(0.0, 1.0))
}

/// Plays a video from disk and goes to its torrent's page.
fn play_local(video: &LocalVideo, actions: &mut Vec<Action>) {
    actions.push(Action::Play {
        show: video.show.clone(),
        file_id: video.file_id,
    });
    actions.push(Action::Open(video.show.clone()));
}

/// Continue (or start) the film or episode up next: from disk when a torrent
/// has it, else by finding its streams.
fn up_next(
    ui: &mut Ui,
    snap: &Snapshot,
    title: &Title,
    selected: &mut Option<String>,
    actions: &mut Vec<Action>,
) {
    let Some(next) = snap
        .titles
        .iter()
        .find(|t| t.id == title.id)
        .and_then(|t| t.up_next.as_ref())
    else {
        return;
    };
    let on_disk = local(snap, &next.key);
    let verb = if next.resume { "Continue" } else { "Play" };
    let mut label = if next.label.is_empty() {
        verb.to_owned()
    } else {
        format!("{verb} {}", next.label)
    };
    if let Some(name) = next.name.as_ref().filter(|n| !n.is_empty()) {
        label = format!("{label} · {name}");
    }
    ui.horizontal(|ui| {
        ui.add_space(MARGIN);
        let auto = snap.settings.auto_play;
        if theme::primary_button(ui, &icons::with_label(Icon::Play, &label)).clicked() {
            if let Some(video) = on_disk {
                play_local(video, actions);
            } else {
                *selected = Some(next.key.clone());
                actions.push(find(title, &next.key, auto));
            }
        }
        if (auto || on_disk.is_some())
            && theme::secondary_button(ui, &icons::with_label(Icon::ListVideo, "More streams"))
                .on_hover_text("Every way to watch it, to pick one yourself.")
                .clicked()
        {
            *selected = Some(next.key.clone());
            actions.push(find(title, &next.key, false));
        }
        let note = if next.resume && next.duration_secs > 0.0 {
            format!(
                "{} left",
                theme::format_time((next.duration_secs - next.position_secs).max(0.0))
            )
        } else {
            String::new()
        };
        let source = if on_disk.is_some_and(|v| v.deleted) {
            "downloads again from your library"
        } else if on_disk.is_some() {
            "from your library"
        } else {
            "choose a stream"
        };
        let text = if note.is_empty() {
            source.to_owned()
        } else {
            format!("{note} · {source}")
        };
        ui.label(RichText::new(text).size(13.0).color(MUTED));
    });
    ui.add_space(14.0);
}

/// Find streams for `key`; with `auto_play` the best one plays by itself.
fn find(title: &Title, key: &str, auto_play: bool) -> Action {
    Action::Send(Command::FindStreams(Box::new(StreamRequest {
        title: title.clone(),
        video_key: key.to_owned(),
        auto_play,
    })))
}

/// Which quality profile the title's streams are ranked by.
fn profile_choice(
    ui: &mut Ui,
    title: &Title,
    profiles: &[QualityProfile],
    actions: &mut Vec<Action>,
) {
    let current = title.profile.as_deref();
    let name = |id: Option<&str>| {
        id.and_then(|id| profiles.iter().find(|p| p.id == id))
            .map_or("Default profile", |p| p.name.as_str())
            .to_owned()
    };
    egui::ComboBox::from_id_salt(("title-profile", &title.id))
        .selected_text(icons::with_label(Icon::SlidersHorizontal, &name(current)))
        .show_ui(ui, |ui| {
            let mut choice = current.map(str::to_owned);
            ui.selectable_value(&mut choice, None, "Default profile");
            for profile in profiles
                .iter()
                .filter(|p| p.id != torrent::planner::DEFAULT_PROFILE)
            {
                ui.selectable_value(&mut choice, Some(profile.id.clone()), &profile.name);
            }
            if choice.as_deref() != current {
                actions.push(Action::Send(Command::SetTitleProfile {
                    title: title.id.clone(),
                    profile: choice,
                }));
            }
        })
        .response
        .on_hover_text("The quality profile this title's streams are ranked by.");
}

fn picker(
    ui: &mut Ui,
    snap: &Snapshot,
    title: &Title,
    selected: Option<&str>,
    actions: &mut Vec<Action>,
) {
    let Some(key) = selected else {
        ui.add_space(12.0);
        ui.label(RichText::new("Pick an episode to see where to watch it.").color(MUTED));
        return;
    };
    let request = StreamRequest {
        title: title.clone(),
        video_key: key.to_owned(),
        auto_play: false,
    };
    if snap.streams.title_id == title.id && snap.streams.video_key == key {
        stream_picker::show(ui, snap, &request, actions);
        return;
    }
    // Showing another video's streams (e.g. after coming back): ask once.
    let asked_id = ui.scope_id().with("asked");
    let wanted = (title.id.clone(), key.to_owned());
    if ui.data_mut(|d| d.get_temp::<(String, String)>(asked_id)) != Some(wanted.clone()) {
        ui.data_mut(|d| d.insert_temp(asked_id, wanted));
        actions.push(find(title, key, false));
    }
    ui.spinner();
}

fn header(
    ui: &mut Ui,
    title: &Title,
    detail: &torrent::controller::DetailView,
    profiles: &[QualityProfile],
    actions: &mut Vec<Action>,
) {
    let (in_library, loading) = (detail.in_library, detail.loading);
    let meta = title.metadata.clone().unwrap_or_default();
    let full = ui.available_width();
    let height = (ui.ctx().content_rect().height() * 0.36).clamp(260.0, 420.0);
    let (rect, _) = ui.allocate_exact_size(vec2(full, height), Sense::hover());
    if let Some(url) = meta.backdrop_url.as_deref().or(meta.poster_url.as_deref()) {
        theme::paint_cover(ui, url, rect, 16.0 / 9.0, 0);
    } else {
        let (top, bottom) = theme::title_colors(&title.name);
        theme::vertical_gradient(ui, rect, top, bottom);
    }
    // Fade the picture into the page.
    theme::vertical_gradient(ui, rect, Color32::from_black_alpha(60), BG);
    theme::horizontal_gradient(
        ui,
        Rect::from_min_size(rect.min, vec2(rect.width() * 0.6, rect.height())),
        BG.gamma_multiply(0.9),
        Color32::TRANSPARENT,
    );

    let poster = Rect::from_min_size(
        pos2(rect.left() + MARGIN, rect.bottom() - 220.0),
        vec2(140.0, 210.0),
    );
    if let Some(url) = &meta.poster_url {
        theme::paint_cover(ui, url, poster, 2.0 / 3.0, 8);
    }
    let text_left = if meta.poster_url.is_some() {
        poster.right() + 24.0
    } else {
        rect.left() + MARGIN
    };
    let text = Rect::from_min_max(
        pos2(text_left, poster.top()),
        pos2(rect.right() - MARGIN, rect.bottom() - 8.0),
    );
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(text));
    child.label(RichText::new(&title.name).size(34.0).strong().color(TEXT));
    let mut line = Vec::new();
    if let Some(year) = meta.year {
        line.push(year.to_string());
    }
    line.push(match title.kind {
        TitleKind::Movie => "Film".to_owned(),
        TitleKind::Series => "Series".to_owned(),
    });
    if let Some(rating) = meta.rating {
        line.push(format!("★ {rating:.1}"));
    }
    child.horizontal(|ui| {
        ui.label(RichText::new(line.join("  ·  ")).size(14.0).color(MUTED));
        if in_library {
            ui.label(
                RichText::new(icons::with_label(Icon::Check, "In your library"))
                    .size(13.0)
                    .color(GOOD),
            );
        }
        if loading {
            ui.spinner();
        }
    });
    child.add_space(4.0);
    child.horizontal(|ui| {
        use torrent::controller::{Command, TitleList};
        let mut lists = vec![
            (
                TitleList::Watchlist,
                title.watchlist,
                Icon::Bookmark,
                "Watchlist",
                "On your Watchlist",
            ),
            (
                TitleList::Favorites,
                title.favorite,
                Icon::Heart,
                "Favorite",
                "Favorite",
            ),
        ];
        if title.kind == torrent::library::TitleKind::Series {
            lists.push((
                TitleList::Follow,
                title.follow,
                if title.follow {
                    Icon::BellRing
                } else {
                    Icon::Bell
                },
                "Follow",
                "Following",
            ));
        }
        for (list, on, icon, off_text, on_text) in lists {
            let text = icons::with_label(icon, if on { on_text } else { off_text });
            if theme::pill(ui, &text, on).clicked() {
                actions.push(Action::Send(Command::SetTitleList {
                    title: title.id.clone(),
                    list,
                    on: !on,
                }));
            }
        }
        if in_library {
            offline_control(ui, title, actions);
        }
        if let Some(trailer) = meta.trailer_key.as_deref()
            && theme::pill(ui, &icons::with_label(Icon::Play, "Watch Trailer"), false)
                .on_hover_text("Open the official trailer in your browser")
                .clicked()
        {
            ui.ctx().open_url(egui::OpenUrl::new_tab(format!(
                "https://www.youtube.com/watch?v={trailer}"
            )));
        }
        if in_library && profiles.len() > 1 {
            profile_choice(ui, title, profiles, actions);
        }
    });
    child.add_space(6.0);
    if !meta.overview.is_empty() {
        theme::expandable_text(
            &mut child,
            &meta.overview,
            14.0,
            TEXT.gamma_multiply(0.85),
            3,
        );
    }
}

fn offline_control(ui: &mut Ui, title: &Title, actions: &mut Vec<Action>) {
    use torrent::planner::OfflineExpiry;
    if title.keep_downloaded {
        let label = icons::with_label(Icon::HardDrive, "Saved offline");
        if theme::pill(ui, &label, true)
            .on_hover_text("Protected from cache cleanup. Click to remove offline protection.")
            .clicked()
        {
            actions.push(Action::Send(Command::SetOffline {
                title: title.id.clone(),
                expiry: None,
            }));
        }
        egui::ComboBox::from_id_salt(("offline-expiry", &title.id))
            .selected_text(match title.offline_until {
                Some(_) => "Auto-expire",
                None => "Until removed",
            })
            .show_ui(ui, |ui| {
                for (label, expiry) in [
                    ("7 days", OfflineExpiry::Days(7)),
                    ("30 days", OfflineExpiry::Days(30)),
                    ("Until removed", OfflineExpiry::Forever),
                ] {
                    if ui.button(label).clicked() {
                        actions.push(Action::Send(Command::SetOffline {
                            title: title.id.clone(),
                            expiry: Some(expiry),
                        }));
                    }
                }
            });
    } else if theme::pill(
        ui,
        &icons::with_label(Icon::Download, "Download for Offline"),
        false,
    )
    .on_hover_text("Keep downloaded files on this device (defaults to 30 days).")
    .clicked()
    {
        actions.push(Action::Send(Command::SetOffline {
            title: title.id.clone(),
            expiry: Some(OfflineExpiry::Days(30)),
        }));
    }
}

fn cast_row(ui: &mut Ui, cast: &[torrent::metadata::CastMember], actions: &mut Vec<Action>) {
    super::widgets::section_header(ui, "Cast & Crew", None);
    let arrow_y = 60.0;
    super::carousel::show(ui, "detail-cast", 20.0, arrow_y, |ui| {
        for member in cast {
            let (rect, response) = ui.allocate_exact_size(vec2(124.0, 168.0), Sense::click());
            let response = response
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(format!("Search filmography for {}", member.name));
            let img_rect = Rect::from_min_size(rect.min, vec2(124.0, 124.0));
            if let Some(url) = &member.profile_url {
                theme::paint_cover(ui, url, img_rect, 1.0, 12);
            } else {
                ui.painter().rect_filled(img_rect, 12, theme::SURFACE);
                let initials: String = member
                    .name
                    .split_whitespace()
                    .filter_map(|w| w.chars().next())
                    .take(2)
                    .collect();
                ui.painter().text(
                    img_rect.center(),
                    egui::Align2::CENTER_CENTER,
                    initials,
                    FontId::proportional(24.0),
                    MUTED,
                );
            }
            if response.hovered() {
                ui.painter().rect_stroke(
                    img_rect,
                    12,
                    egui::Stroke::new(1.5, ACCENT),
                    egui::StrokeKind::Inside,
                );
            }
            ui.painter().text(
                pos2(rect.left(), img_rect.bottom() + 8.0),
                egui::Align2::LEFT_TOP,
                &member.name,
                FontId::proportional(13.0),
                TEXT,
            );
            if !member.role.is_empty() {
                ui.painter().text(
                    pos2(rect.left(), img_rect.bottom() + 26.0),
                    egui::Align2::LEFT_TOP,
                    &member.role,
                    FontId::proportional(11.5),
                    MUTED,
                );
            }
            if response.clicked() {
                actions.push(Action::SearchTitles(member.name.clone()));
            }
            ui.add_space(12.0);
        }
    });
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "rating out of 10 scaled to tenths fits u8"
)]
fn related_row(ui: &mut Ui, items: &[torrent::metadata::RelatedTitle], actions: &mut Vec<Action>) {
    super::widgets::section_header(ui, "More Like This", None);
    let arrow_y = super::widgets::CARD_IMAGE_HEIGHT / 2.0;
    super::carousel::show(ui, "detail-related", 24.0, arrow_y, |ui| {
        for item in items {
            let kind = if item.kind == "series" {
                TitleKind::Series
            } else {
                TitleKind::Movie
            };
            let card = torrent::discovery::TitleCard {
                id: item.id.clone(),
                kind,
                name: item.title.clone(),
                year: item.year,
                poster: item.poster_url.clone(),
                overview: String::new(),
                source: "TMDB".to_owned(),
                rating: item
                    .rating
                    .map(|r| (r * 10.0).round().clamp(0.0, 100.0) as u8),
            };
            let subtitle = card.year.map(|y| y.to_string()).unwrap_or_default();
            let c = super::widgets::Card {
                id: &card.id,
                title: &card.name,
                subtitle: &subtitle,
                image: super::widgets::CardImage {
                    url: card.poster.as_deref(),
                    aspect: 2.0 / 3.0,
                },
                badge: card
                    .rating
                    .map(|r| (format!("★ {:.1}", f32::from(r) / 10.0), ACCENT)),
                progress: None,
            };
            if super::widgets::card(ui, "More Like This", &c).0.clicked() {
                actions.push(Action::OpenTitle(Box::new(card)));
            }
        }
    });
}

fn episodes(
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
        ui.label(
            RichText::new(
                "No episode list yet. Install a metadata add-on or add a TMDB key in Settings.",
            )
            .color(MUTED),
        );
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
    ui.horizontal_wrapped(|ui| {
        for s in &seasons {
            let text = RichText::new(format!("Season {s}")).size(13.5);
            if ui.selectable_label(season == *s, text).clicked() {
                season = *s;
            }
        }
    });
    ui.data_mut(|d| d.insert_temp(season_id, season));
    ui.add_space(10.0);
    let next = snap
        .titles
        .iter()
        .find(|t| t.id == title.id)
        .and_then(|t| t.up_next.as_ref())
        .map(|n| n.key.as_str());
    for episode in meta.episodes.iter().filter(|e| e.season == season) {
        let key = episode_key(episode.season, episode.episode);
        let on_disk = local(snap, &key);
        let row = episode_row(
            ui,
            episode,
            &Row {
                progress: title.progress.get(&key),
                selected: selected.as_deref() == Some(key.as_str()),
                up_next: next == Some(key.as_str()),
                held: match on_disk {
                    Some(v) if v.deleted => Held::Refetch,
                    Some(_) => Held::OnDisk,
                    None => Held::No,
                },
                downloaded: on_disk
                    .filter(|v| !v.deleted)
                    .and_then(|v| downloaded(snap, v)),
            },
        );
        if row.clicked() {
            if let Some(video) = on_disk {
                play_local(video, actions);
            } else {
                *selected = Some(key.clone());
                actions.push(find(title, &key, snap.settings.auto_play));
            }
        } else if row.secondary_clicked() {
            // Right-click: other ways to watch it, even when it is on disk.
            *selected = Some(key.clone());
            actions.push(find(title, &key, false));
        }
        ui.add_space(6.0);
    }
}

/// Whether a torrent in the library has an episode.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Held {
    No,
    /// On disk.
    OnDisk,
    /// Deleted after watching; playing it downloads it again from the torrent.
    Refetch,
}

/// What an episode row shows besides the episode itself.
struct Row<'a> {
    progress: Option<&'a torrent::library::Progress>,
    selected: bool,
    /// The episode to watch next.
    up_next: bool,
    /// Whether a torrent in the library has it.
    held: Held,
    /// How much of it is downloaded, once its torrent is loaded.
    downloaded: Option<f32>,
}

fn episode_row(ui: &mut Ui, episode: &torrent::metadata::EpisodeMeta, row: &Row) -> egui::Response {
    let (progress, selected) = (row.progress, row.selected);
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(vec2(width, STILL.y + 16.0), Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let fill = if selected {
        ACCENT.gamma_multiply(0.18)
    } else if response.hovered() {
        theme::SURFACE_HOVER
    } else {
        SURFACE
    };
    ui.painter().rect_filled(rect, 10, fill);
    let still = Rect::from_min_size(rect.min + vec2(8.0, 8.0), STILL);
    let watched = progress.is_some_and(|p| p.watched);
    ui.painter()
        .rect_filled(still, 6, Color32::from_black_alpha(120));
    if let Some(url) = &episode.still_url {
        theme::paint_cover(ui, url, still, 16.0 / 9.0, 6);
        // Spoiler veil on unwatched episodes; hover to peek.
        if !watched && !response.hovered() {
            ui.painter()
                .rect_filled(still, 6, Color32::from_rgba_unmultiplied(14, 16, 19, 225));
            ui.painter().text(
                still.center(),
                egui::Align2::CENTER_CENTER,
                icons::icon(Icon::EyeOff),
                FontId::proportional(16.0),
                MUTED,
            );
        }
    }
    if let Some(p) =
        progress.filter(|p| p.duration_secs > 0.0 && !p.watched && p.position_secs > 0.0)
    {
        #[expect(clippy::cast_possible_truncation, reason = "a 0–1 fraction")]
        let fraction = (p.position_secs / p.duration_secs).clamp(0.0, 1.0) as f32;
        let bar = Rect::from_min_size(
            pos2(still.left(), still.bottom() - 3.0),
            vec2(still.width(), 3.0),
        );
        theme::progress_line(ui, bar, fraction, ACCENT);
    }
    let text_left = still.right() + 14.0;
    ui.painter().text(
        pos2(text_left, still.top() + 4.0),
        egui::Align2::LEFT_TOP,
        format!("E{:02}", episode.episode),
        FontId::proportional(12.0),
        MUTED,
    );
    let name = if episode.name.is_empty() {
        format!("Episode {}", episode.episode)
    } else {
        episode.name.clone()
    };
    let name_rect = Rect::from_min_max(
        pos2(text_left, still.top() + 22.0),
        pos2(rect.right() - 90.0, still.top() + 44.0),
    );
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(name_rect));
    child.add(egui::Label::new(RichText::new(name).size(14.5).color(TEXT)).truncate());
    let status = match progress {
        Some(p) if p.watched => (icons::with_label(Icon::Check, "Watched"), GOOD),
        Some(p) if p.in_progress() => (
            format!(
                "{} left",
                theme::format_time((p.duration_secs - p.position_secs).max(0.0))
            ),
            ACCENT,
        ),
        _ if row.up_next => ("Up next".to_owned(), ACCENT),
        _ => (String::new(), MUTED),
    };
    let disk = match (row.held == Held::OnDisk, row.downloaded) {
        (true, Some(f)) if f < 0.999 => {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "a percentage"
            )]
            let percent = (f * 100.0).round() as u32;
            format!("Preparing ({percent}%)")
        }
        (true, _) => icons::with_label(Icon::HardDrive, "Ready offline"),
        (false, _) if row.held == Held::Refetch => {
            icons::with_label(Icon::RotateCw, "Ready to re-fetch")
        }
        (false, _) => String::new(),
    };
    let status = match (status.0.is_empty(), disk.is_empty()) {
        (_, true) => status,
        (true, false) => (disk, MUTED),
        (false, false) => (format!("{}   ·   {disk}", status.0), status.1),
    };
    ui.painter().text(
        pos2(text_left, still.bottom() - 4.0),
        egui::Align2::LEFT_BOTTOM,
        status.0,
        FontId::proportional(12.0),
        status.1,
    );
    ui.painter().text(
        pos2(rect.right() - 16.0, rect.center().y),
        egui::Align2::RIGHT_CENTER,
        if row.held == Held::No {
            icons::with_label(Icon::Play, "Streams")
        } else {
            icons::with_label(Icon::Play, "Play")
        },
        FontId::proportional(13.0),
        if row.held == Held::OnDisk {
            GOOD
        } else if row.held == Held::Refetch {
            theme::TEXT_SOFT
        } else if selected {
            ACCENT
        } else {
            MUTED
        },
    );
    if row.held == Held::OnDisk {
        response.on_hover_text("Play from your library. Right-click for other streams.")
    } else if row.held == Held::Refetch {
        response.on_hover_text(
            "Deleted after watching. Plays by downloading it again from the same torrent. Right-click for other streams.",
        )
    } else {
        response
    }
}
