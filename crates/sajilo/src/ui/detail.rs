//! A title's page for anything found through search or an add-on: backdrop,
//! poster and details, then the episodes (or the film) with the stream picker.
//!
//! Every title opens here, from search, Discover or the library. Episodes a
//! torrent in the library holds are marked and play from disk with one click;
//! the rest play the best stream, or list them all on right-click.

use eframe::egui::{self, Color32, FontId, Rect, RichText, Sense, Ui, pos2, vec2};
use torrent::controller::{Command, LocalVideo, Snapshot, StreamRequest};
use torrent::library::{MOVIE_KEY, Title, TitleKind, episode_key};
use torrent::planner::QualityProfile;

use super::Action;
use super::episode_tile;
use super::icons::{self, Icon};
use super::stream_picker;
use super::theme::{self, ACCENT, MARGIN};

pub fn show(
    ui: &mut Ui,
    snap: &Snapshot,
    id: &str,
    focus: &mut Option<(String, String)>,
    actions: &mut Vec<Action>,
) {
    let detail = &snap.detail;
    let Some(title) = detail.title.as_ref().filter(|_| detail.id == id) else {
        loading_skeleton(ui);
        return;
    };
    let shuffling = snap.shuffling.as_deref() == Some(title.id.as_str());
    let title_view = snap.titles.iter().find(|t| t.id == title.id);
    let can_fix_match = title.id.starts_with("folder:")
        || title_view.is_some_and(|v| v.needs_match || !v.file_keys.is_empty());
    let meta = title.metadata.as_ref();
    let playable = !snap.active_profile.kids_safe
        || meta.is_some_and(|m| {
            torrent::metadata::kids_allowed(m.certification.as_deref(), &m.genres)
        });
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
    let hero = Hero {
        snap,
        title,
        shuffling,
        can_fix_match,
        playable,
    };
    header(ui, &hero, &mut selected, actions);
    fix_match_modal(ui, snap, title, actions);
    if !playable {
        ui.add_space(18.0);
        ui.horizontal(|ui| {
            ui.add_space(MARGIN);
            ui.label(
                RichText::new(icons::with_label(
                    Icon::ShieldAlert,
                    "This title isn't rated for kids, so it can't be played on a Kids profile.",
                ))
                .size(14.0)
                .color(theme::warn()),
            );
        });
        ui.data_mut(|d| d.insert_temp(selected_id, selected));
        return;
    }
    if let Some(error) = &detail.error {
        ui.horizontal(|ui| {
            ui.add_space(MARGIN);
            ui.label(
                RichText::new(format!("Couldn't load all details: {error}"))
                    .size(12.5)
                    .color(theme::muted()),
            );
        });
    }
    ui.add_space(28.0);

    let width = 2.0f32.mul_add(-MARGIN, ui.available_width());
    // Where to watch the picked video, then the episodes.
    if selected.is_some() {
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.add_space(MARGIN);
            ui.allocate_ui(vec2(width, 0.0), |ui| {
                ui.set_width(width);
                ui.vertical(|ui| {
                    if title.kind == TitleKind::Series {
                        let name = selected
                            .as_deref()
                            .and_then(torrent::library::parse_episode_key)
                            .map(|(s, e)| format!("Where to watch S{s} · E{e}"))
                            .unwrap_or_default();
                        ui.label(RichText::new(name).size(22.0).strong().color(theme::text()));
                        ui.add_space(10.0);
                    }
                    picker(ui, snap, title, selected.as_deref(), actions);
                });
            });
        });
        ui.add_space(24.0);
    }
    if title.kind == TitleKind::Series {
        ui.add_space(10.0);
        episodes(ui, snap, title, id, &mut selected, jump, actions);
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

fn loading_skeleton(ui: &mut Ui) {
    let full = ui.available_width();
    ui.add_space(20.0);
    let (rect, _) = ui.allocate_exact_size(vec2(full, 224.0), Sense::hover());
    let poster = Rect::from_min_size(pos2(rect.left() + MARGIN, rect.top()), vec2(144.0, 216.0));
    theme::shimmer_rect(ui, poster, 10);

    let left = poster.right() + 24.0;
    let max_w = (rect.right() - MARGIN - left).max(200.0);
    // Title, metadata line, 3 overview lines, action buttons
    theme::shimmer_rect(
        ui,
        Rect::from_min_size(pos2(left, poster.top() + 4.0), vec2(max_w.min(260.0), 28.0)),
        6,
    );
    theme::shimmer_rect(
        ui,
        Rect::from_min_size(
            pos2(left, poster.top() + 44.0),
            vec2(max_w.min(210.0), 14.0),
        ),
        5,
    );
    for (idx, w_frac) in [0.92, 0.84, 0.60].iter().enumerate() {
        #[expect(clippy::cast_precision_loss, reason = "3 lines")]
        let y = (idx as f32).mul_add(20.0, poster.top() + 78.0);
        theme::shimmer_rect(
            ui,
            Rect::from_min_size(pos2(left, y), vec2((max_w * w_frac).min(560.0), 12.0)),
            4,
        );
    }
    for (idx, btn_w) in [180.0, 120.0, 110.0].iter().enumerate() {
        #[expect(clippy::cast_precision_loss, reason = "3 buttons")]
        let x = (idx as f32).mul_add(132.0, left) + if idx > 0 { 52.0 } else { 0.0 };
        if x + btn_w < rect.right() - MARGIN {
            theme::shimmer_rect(
                ui,
                Rect::from_min_size(pos2(x, poster.top() + 154.0), vec2(*btn_w, 36.0)),
                8,
            );
        }
    }

    ui.add_space(28.0);
    episodes_skeleton(ui);
}

fn episodes_skeleton(ui: &mut Ui) {
    let full = ui.available_width();
    let (hdr, _) = ui.allocate_exact_size(vec2(full, 36.0), Sense::hover());
    theme::shimmer_rect(
        ui,
        Rect::from_min_size(pos2(hdr.left() + MARGIN, hdr.top() + 6.0), vec2(96.0, 22.0)),
        6,
    );
    theme::shimmer_rect(
        ui,
        Rect::from_min_size(
            pos2(hdr.left() + MARGIN + 112.0, hdr.top() + 4.0),
            vec2(150.0, 28.0),
        ),
        8,
    );
    ui.add_space(14.0);

    let row_w = 2.0f32.mul_add(-MARGIN, full).max(240.0);
    for _ in 0..4 {
        let (row, _) = ui.allocate_exact_size(vec2(full, 116.0), Sense::hover());
        let row_left = row.left() + MARGIN;
        theme::shimmer_rect(
            ui,
            Rect::from_min_size(
                pos2(row_left + 44.0, row.center().y - 49.5),
                vec2(176.0, 99.0),
            ),
            8,
        );
        let text_x = row_left + 240.0;
        let text_w = (row_left + row_w - text_x - 16.0).max(120.0);
        theme::shimmer_rect(
            ui,
            Rect::from_min_size(
                pos2(text_x, row.center().y - 26.0),
                vec2(text_w.min(220.0), 16.0),
            ),
            5,
        );
        theme::shimmer_rect(
            ui,
            Rect::from_min_size(
                pos2(text_x, row.center().y + 2.0),
                vec2(text_w.min(480.0), 12.0),
            ),
            4,
        );
        theme::shimmer_rect(
            ui,
            Rect::from_min_size(
                pos2(text_x, row.center().y + 20.0),
                vec2(text_w.min(340.0), 12.0),
            ),
            4,
        );
    }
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

/// Plays a video from disk; the page with the player opens once it starts.
fn play_local(title: &Title, video: &LocalVideo, actions: &mut Vec<Action>) {
    actions.push(if video.file {
        Action::PlayFile {
            title: title.id.clone(),
            key: video.key.clone(),
        }
    } else {
        Action::Play {
            show: video.show.clone(),
            file_id: video.file_id,
        }
    });
}

/// Continue (or start) the film or episode up next: from disk when a torrent
/// has it, else by finding its streams.
fn up_next(
    ui: &mut Ui,
    snap: &Snapshot,
    title: &Title,
    selected: &mut Option<String>,
    actions: &mut Vec<Action>,
) -> Option<String> {
    let next = snap
        .titles
        .iter()
        .find(|t| t.id == title.id)
        .and_then(|t| t.up_next.as_ref());
    let Some(next) = next else {
        let key = if title.kind == TitleKind::Movie {
            Some(MOVIE_KEY.to_owned())
        } else {
            title.metadata.as_ref().and_then(|meta| {
                meta.episodes
                    .iter()
                    .filter(|e| e.season > 0)
                    .min_by_key(|e| (e.season, e.episode))
                    .map(|e| episode_key(e.season, e.episode))
            })
        };
        if let Some(key) = key
            && theme::primary_button(ui, &icons::with_label(Icon::Play, "Play"))
                .on_hover_text("Play the best stream using your quality profile and settings")
                .clicked()
        {
            *selected = Some(key.clone());
            actions.push(find(title, &key, true));
        }
        return None;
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
    if theme::primary_button(ui, &icons::with_label(Icon::Play, &label)).clicked() {
        if let Some(video) = on_disk {
            play_local(title, video, actions);
        } else {
            *selected = Some(next.key.clone());
            actions.push(find(title, &next.key, true));
        }
    }
    if theme::secondary_button(ui, &icons::with_label(Icon::ListVideo, "More streams"))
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
        "plays the best stream"
    };
    let text = if note.is_empty() {
        let mut source = source.to_owned();
        if let Some(first) = source.get_mut(..1) {
            first.make_ascii_uppercase();
        }
        source
    } else {
        format!("{note} · {source}")
    };
    Some(text)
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
        ui.label(RichText::new("Pick an episode to see where to watch it.").color(theme::muted()));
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

/// Sub or Dub for an anime; clicking the chosen one again goes back to Settings.
fn anime_audio_choice(ui: &mut Ui, title: &Title, actions: &mut Vec<Action>) {
    use torrent::anime::AnimeAudio;
    for (choice, label, tip) in [
        (AnimeAudio::Sub, "Sub", "Japanese audio with subtitles"),
        (
            AnimeAudio::Dub,
            "Dub",
            "Audio in your language (Settings → Playback → Audio)",
        ),
    ] {
        let on = title.anime_audio == Some(choice);
        if theme::pill(ui, label, on).on_hover_text(tip).clicked() {
            actions.push(Action::Send(Command::SetAnimeAudio {
                title: title.id.clone(),
                audio: (!on).then_some(choice),
            }));
        }
    }
}

/// What the top of a title's page needs.
struct Hero<'a> {
    snap: &'a Snapshot,
    title: &'a Title,
    shuffling: bool,
    can_fix_match: bool,
    /// False on a Kids profile for a title not rated for kids: no Play.
    playable: bool,
}

/// How tall the faint backdrop behind the header runs.
const BACKDROP_H: f32 = 520.0;

/// The top of a title's page: its backdrop melting into the page, the poster
/// lifted off it, the name, facts and synopsis, then Play beside the title's
/// own actions as one row of equal-height controls.
fn header(ui: &mut Ui, hero: &Hero<'_>, selected: &mut Option<String>, actions: &mut Vec<Action>) {
    let Hero {
        snap,
        title,
        playable,
        ..
    } = *hero;
    let detail = &snap.detail;
    let meta = title.metadata.clone().unwrap_or_default();
    let full = ui.available_width();
    let top = ui.cursor().top();
    if let Some(url) = meta.backdrop_url.as_deref() {
        let band = Rect::from_min_size(pos2(ui.max_rect().left(), top), vec2(full, BACKDROP_H));
        theme::paint_cover(ui, url, band, 16.0 / 9.0, 0);
        let bg = theme::bg();
        ui.painter().rect_filled(band, 0, bg.gamma_multiply(0.62));
        let left = Rect::from_min_size(band.min, vec2(band.width() * 0.6, band.height()));
        theme::horizontal_gradient(ui, left, bg, Color32::TRANSPARENT);
        let below = Rect::from_min_max(
            pos2(band.left(), band.height().mul_add(-0.65, band.bottom())),
            band.max,
        );
        theme::vertical_gradient(ui, below, Color32::TRANSPARENT, bg);
    }
    let compact = full < 760.0;
    let poster_size = if compact {
        vec2(112.0, 168.0)
    } else {
        vec2(176.0, 264.0)
    };
    let gap = if compact { 20.0 } else { 36.0 };
    ui.add_space(if compact { 20.0 } else { 36.0 });
    ui.horizontal_top(|ui| {
        ui.add_space(MARGIN);
        let (poster, _) = ui.allocate_exact_size(poster_size, Sense::hover());
        let shadow = egui::Shadow {
            offset: [0, 14],
            blur: 36,
            spread: 0,
            color: Color32::from_black_alpha(110),
        };
        ui.painter().add(shadow.as_shape(poster, 12));
        let (top_color, bottom_color) = theme::title_colors(&title.name);
        theme::cover_or_colors(
            ui,
            meta.poster_url.as_deref(),
            poster,
            2.0 / 3.0,
            12,
            (top_color, bottom_color),
        );
        ui.add_space(gap);
        let width = (2.0f32.mul_add(-MARGIN, full) - poster_size.x - gap).max(220.0);
        ui.vertical(|ui| {
            ui.set_width(width);
            ui.add_space(if compact { 0.0 } else { 6.0 });
            ui.add(
                egui::Label::new(
                    theme::display(
                        &title.name,
                        if compact { 26.0 } else { 40.0 },
                        theme::bold(),
                    )
                    .color(theme::text()),
                )
                .wrap(),
            );
            ui.add_space(10.0);
            facts(ui, title, &meta, detail, actions);
            if !meta.overview.is_empty() {
                ui.add_space(16.0);
                ui.scope(|ui| {
                    ui.set_max_width(width.min(720.0));
                    theme::expandable_text(ui, &meta.overview, 15.0, theme::text_soft(), 3);
                });
            }
            ui.add_space(24.0);
            let mut note = None;
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(10.0, 10.0);
                if playable {
                    note = up_next(ui, snap, title, selected, actions);
                    ui.add_space(6.0);
                }
                title_actions(ui, hero, &meta, actions);
            });
            if let Some(note) = note {
                ui.add_space(10.0);
                ui.label(RichText::new(note).size(13.0).color(theme::muted()));
            }
            ui.add_space(14.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                extras_row(ui, hero, &meta, &detail.ratings, actions);
            });
        });
    });
}

/// Year, kind, rating and genres on one quiet line, the genres opening
/// their pages, then whether it's in the library.
fn facts(
    ui: &mut Ui,
    title: &Title,
    meta: &torrent::metadata::Metadata,
    detail: &torrent::controller::DetailView,
    actions: &mut Vec<Action>,
) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let dot = |ui: &mut Ui| {
            ui.label(RichText::new("   ·   ").size(14.0).color(theme::muted()));
        };
        let mut first = true;
        let mut sep = |ui: &mut Ui| {
            if !first {
                dot(ui);
            }
            first = false;
        };
        if let Some(year) = meta.year {
            sep(ui);
            ui.label(
                RichText::new(year.to_string())
                    .size(14.0)
                    .color(theme::text_soft()),
            );
        }
        sep(ui);
        ui.label(
            RichText::new(match title.kind {
                TitleKind::Movie => "Film",
                TitleKind::Series => "Series",
            })
            .size(14.0)
            .color(theme::text_soft()),
        );
        if let Some(rating) = meta.rating {
            sep(ui);
            ui.label(
                RichText::new(format!("★ {rating:.1}"))
                    .size(14.0)
                    .family(theme::semibold())
                    .color(theme::warn()),
            );
        }
        for (i, genre) in meta.genres.iter().take(3).enumerate() {
            if i == 0 {
                sep(ui);
            } else {
                ui.label(RichText::new(", ").size(14.0).color(theme::muted()));
            }
            let known = torrent::genres::named(genre);
            let response = ui.add(
                egui::Label::new(RichText::new(genre).size(14.0).color(theme::text_soft())).sense(
                    if known.is_some() {
                        Sense::click()
                    } else {
                        Sense::hover()
                    },
                ),
            );
            if let Some(known) = known {
                if response.hovered() {
                    let r = response.rect;
                    ui.painter().hline(
                        r.x_range(),
                        r.bottom(),
                        egui::Stroke::new(1.0, theme::text_soft()),
                    );
                }
                if response
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(format!("Browse {genre}"))
                    .clicked()
                {
                    actions.push(Action::OpenGenre(known.name.to_owned()));
                }
            }
        }
        if detail.in_library {
            ui.add_space(16.0);
            ui.label(
                RichText::new(icons::with_label(Icon::CircleCheck, "In your library"))
                    .size(13.0)
                    .color(theme::good()),
            );
        }
        if detail.loading {
            ui.add_space(12.0);
            ui.spinner();
        }
    });
}

/// Watchlist, Favorite, Follow, Shuffle, Offline, Trailer and Share as square
/// icon buttons the height of Play, lit in the accent when on.
fn title_actions(
    ui: &mut Ui,
    hero: &Hero<'_>,
    meta: &torrent::metadata::Metadata,
    actions: &mut Vec<Action>,
) {
    use torrent::controller::TitleList;
    let Hero {
        title,
        shuffling,
        snap,
        ..
    } = *hero;
    let in_library = snap.detail.in_library;
    let mut lists = vec![
        (
            TitleList::Watchlist,
            title.watchlist,
            if title.watchlist {
                Icon::BookmarkCheck
            } else {
                Icon::Bookmark
            },
            if title.watchlist {
                "On your Watchlist. Click to remove."
            } else {
                "Add to Watchlist"
            },
        ),
        (
            TitleList::Favorites,
            title.favorite,
            Icon::Heart,
            if title.favorite {
                "A favorite. Click to remove."
            } else {
                "Add to Favorites"
            },
        ),
    ];
    if title.kind == TitleKind::Series {
        lists.push((
            TitleList::Follow,
            title.follow,
            if title.follow {
                Icon::BellRing
            } else {
                Icon::Bell
            },
            if title.follow {
                "Following: new episodes show up in Following and the calendar. Click to stop."
            } else {
                "Follow: see new episodes in Following and the calendar"
            },
        ));
    }
    for (list, on, icon, tip) in lists {
        if action_icon(ui, icon, on, tip).clicked() {
            actions.push(Action::Send(Command::SetTitleList {
                title: title.id.clone(),
                list,
                on: !on,
            }));
        }
    }
    if in_library && title.kind == TitleKind::Series {
        let tip = if shuffling {
            "Shuffling: episodes play in random order. Click to play them in order again."
        } else {
            "Shuffle: play a random episode, then keep picking at random"
        };
        if action_icon(ui, Icon::Shuffle, shuffling, tip).clicked() {
            actions.push(if shuffling {
                Action::Send(Command::StopShuffle)
            } else {
                Action::Shuffle(title.id.clone())
            });
        }
    }
    if in_library {
        let saved = title.keep_downloaded;
        let tip = if saved {
            "Saved offline: kept on this device. Click to stop keeping it."
        } else {
            "Download for offline: keep its files on this device (30 days)"
        };
        let icon = if saved {
            Icon::HardDrive
        } else {
            Icon::HardDriveDownload
        };
        if action_icon(ui, icon, saved, tip).clicked() {
            actions.push(Action::Send(Command::SetOffline {
                title: title.id.clone(),
                expiry: (!saved).then_some(torrent::planner::OfflineExpiry::Days(30)),
            }));
        }
    }
    if let Some(trailer) = meta.trailer_key.as_deref()
        && action_icon(
            ui,
            Icon::Clapperboard,
            false,
            "Watch the trailer in your browser",
        )
        .clicked()
    {
        ui.ctx().open_url(egui::OpenUrl::new_tab(format!(
            "https://www.youtube.com/watch?v={trailer}"
        )));
    }
    let copied_id = egui::Id::NULL.with("share-copied");
    let copied: Option<f64> = ui.data(|d| d.get_temp(copied_id));
    let just_copied = copied.is_some_and(|at| ui.input(|i| i.time) - at < 2.5);
    let share = action_icon(
        ui,
        if just_copied {
            Icon::Check
        } else {
            Icon::Share2
        },
        just_copied,
        "Share: copy a link that opens this title in Sajilo, and a web link",
    );
    if share.clicked() {
        ui.ctx()
            .copy_text(share_text(&title.name, meta.year, &title.id, title.kind));
        // Read the clock first: `input` inside `data_mut` locks the context
        // twice and deadlocks the app.
        let now = ui.input(|i| i.time);
        ui.data_mut(|d| d.insert_temp(copied_id, now));
    }
    if just_copied {
        ui.label(RichText::new("Link copied").size(12.5).color(theme::good()));
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(500));
    }
}

/// A square icon button as tall as the page's Play button.
fn action_icon(ui: &mut Ui, icon: Icon, on: bool, tip: &str) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(44.0, 44.0), Sense::click());
    let response = super::access::button(response, tip)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tip);
    let hover =
        ui.ctx()
            .animate_bool_with_time(response.id.with("hover"), response.hovered(), 0.12);
    let painter = ui.painter();
    let radius = theme::CONTROL_RADIUS;
    if on {
        painter.rect_filled(rect, radius, ACCENT.gamma_multiply(0.18));
        painter.rect_stroke(
            rect,
            radius,
            egui::Stroke::new(1.0, ACCENT.gamma_multiply(0.55)),
            egui::StrokeKind::Inside,
        );
    } else {
        painter.rect_filled(rect, radius, theme::surface_hover());
        painter.rect_stroke(
            rect,
            radius,
            egui::Stroke::new(1.0, theme::border()),
            egui::StrokeKind::Inside,
        );
    }
    if hover > 0.0 {
        painter.rect_filled(rect, radius, theme::wash(14).gamma_multiply(hover));
    }
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        icons::icon(icon),
        FontId::proportional(19.0),
        if on { ACCENT } else { theme::text() },
    );
    response
}

fn fix_match_open_id(id: &str) -> egui::Id {
    egui::Id::NULL.with(("fix-match-open", id))
}

fn fix_match_search_id(id: &str) -> egui::Id {
    egui::Id::NULL.with(("fix-match-search", id))
}

fn fix_match_pending_id() -> egui::Id {
    egui::Id::NULL.with("fix-match-pending-open")
}

fn open_fix_match_modal(ctx: &egui::Context, title: &Title, actions: &mut Vec<Action>) {
    let mut state = super::search::State::default();
    state.query.clone_from(&title.name);
    let initial = state.query.trim().to_owned();
    if !initial.is_empty() {
        actions.push(Action::Send(Command::SearchTitles(initial)));
    }
    ctx.data_mut(|d| {
        d.insert_temp(fix_match_open_id(&title.id), true);
        d.insert_temp(fix_match_search_id(&title.id), state);
    });
}

fn fix_match_modal(ui: &Ui, snap: &Snapshot, title: &Title, actions: &mut Vec<Action>) {
    let ctx = ui.ctx().clone();
    if let Some(target) = ctx.data(|d| d.get_temp::<String>(fix_match_pending_id()))
        && snap.titles.iter().any(|t| t.id == target)
    {
        ctx.data_mut(|d| {
            d.remove::<String>(fix_match_pending_id());
            d.insert_temp(fix_match_open_id(&title.id), false);
        });
        actions.push(Action::OpenLibraryTitle(target));
        return;
    }

    let open = ctx.data(|d| {
        d.get_temp::<bool>(fix_match_open_id(&title.id))
            .unwrap_or(false)
    });
    if !open {
        return;
    }

    let mut state: super::search::State = ctx.data_mut(|d| {
        d.get_temp(fix_match_search_id(&title.id))
            .unwrap_or_default()
    });
    let mut close = false;
    let modal = egui::Modal::new(fix_match_open_id(&title.id).with("modal")).show(&ctx, |ui| {
        ui.set_min_width(440.0);
        ui.set_max_width(520.0);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Fix match")
                    .size(18.0)
                    .strong()
                    .color(theme::text()),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new(icons::icon(Icon::X))
                                .size(14.0)
                                .color(theme::muted()),
                        )
                        .frame(false),
                    )
                    .clicked()
                {
                    close = true;
                }
            });
        });
        ui.add_space(4.0);
        ui.label(
            RichText::new(format!("Choose the TMDB entry for \"{}\".", title.name))
                .size(13.0)
                .color(theme::muted()),
        );
        ui.add_space(10.0);

        let field = ui.add(
            egui::TextEdit::singleline(&mut state.query)
                .hint_text("Search TMDB by title…")
                .desired_width(f32::INFINITY),
        );
        if field.changed() {
            state.typed();
        }
        let entered = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if let Some(query) = state.due(entered) {
            actions.push(Action::Send(Command::SearchTitles(query)));
        } else if state.waiting() {
            ctx.request_repaint_after(std::time::Duration::from_millis(80));
        }
        ui.add_space(10.0);

        let matches: Vec<&torrent::discovery::TitleCard> = snap
            .title_search
            .results
            .iter()
            .filter(|c| c.id.starts_with("tmdb:"))
            .collect();

        if snap.title_search.loading && matches.is_empty() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(
                    RichText::new("Searching TMDB…")
                        .size(13.0)
                        .color(theme::muted()),
                );
            });
        } else if matches.is_empty() {
            ui.label(
                RichText::new("No TMDB matches yet. Try another search.")
                    .size(13.0)
                    .color(theme::muted()),
            );
        } else {
            egui::ScrollArea::vertical()
                .max_height(340.0)
                .show(ui, |ui| {
                    for card in matches {
                        if fix_match_row(ui, card).clicked() {
                            actions.push(Action::Send(Command::FixMatch {
                                title: title.id.clone(),
                                to: card.id.clone(),
                                name: card.name.clone(),
                                year: card.year,
                            }));
                            if snap.titles.iter().any(|t| t.id == card.id) {
                                actions.push(Action::OpenLibraryTitle(card.id.clone()));
                                close = true;
                            } else {
                                ctx.data_mut(|d| {
                                    d.insert_temp(fix_match_pending_id(), card.id.clone());
                                });
                            }
                        }
                    }
                });
        }
    });

    if modal.should_close() || close {
        ctx.data_mut(|d| d.insert_temp(fix_match_open_id(&title.id), false));
    } else {
        ctx.data_mut(|d| d.insert_temp(fix_match_search_id(&title.id), state));
    }
}

fn fix_match_row(ui: &mut Ui, card: &torrent::discovery::TitleCard) -> egui::Response {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(vec2(width, 64.0), Sense::click());
    if response.hovered() {
        ui.painter().rect_filled(rect, 8, theme::surface_highest());
    }
    let poster_rect = Rect::from_min_size(rect.min + vec2(6.0, 4.0), vec2(38.0, 56.0));
    if let Some(url) = card.poster.as_deref().and_then(crate::artwork::uri) {
        egui::Image::new(url)
            .corner_radius(4)
            .paint_at(ui, poster_rect);
    } else {
        ui.painter()
            .rect_filled(poster_rect, 4, theme::surface_highest());
    }
    let text_left = poster_rect.right() + 12.0;
    ui.painter().text(
        pos2(text_left, rect.center().y - 9.0),
        egui::Align2::LEFT_CENTER,
        &card.name,
        FontId::proportional(14.0),
        theme::text(),
    );
    let kind = match card.kind {
        TitleKind::Movie => "Film",
        TitleKind::Series => "Series",
    };
    let sub = card
        .year
        .map_or_else(|| kind.to_owned(), |y| format!("{kind} · {y}"));
    ui.painter().text(
        pos2(text_left, rect.center().y + 10.0),
        egui::Align2::LEFT_CENTER,
        sub,
        FontId::proportional(12.0),
        theme::muted(),
    );
    response
}

/// How long a title saved offline is kept.
fn offline_expiry(ui: &mut Ui, title: &Title, actions: &mut Vec<Action>) {
    use torrent::planner::OfflineExpiry;
    let until = title.offline_until.map_or_else(
        || "until removed".to_owned(),
        |until| torrent::planner::expires_label(until, torrent::library::now_secs()),
    );
    egui::ComboBox::from_id_salt(("offline-expiry", &title.id))
        .selected_text(icons::with_label(
            Icon::HardDrive,
            &format!("Offline · {until}"),
        ))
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
        })
        .response
        .on_hover_text("How long its files stay on this device");
}

fn cast_row(ui: &mut Ui, cast: &[torrent::metadata::CastMember], actions: &mut Vec<Action>) {
    super::widgets::section_header(ui, "Cast & Crew", None);
    let arrow_y = 87.0;
    super::carousel::show(ui, "detail-cast", 20.0, arrow_y, |ui| {
        for member in cast {
            let (rect, response) = ui.allocate_exact_size(vec2(116.0, 222.0), Sense::click());
            let response = response
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(format!("Search filmography for {}", member.name));
            let img_rect = Rect::from_min_size(rect.min, vec2(116.0, 174.0));
            if let Some(url) = &member.profile_url {
                theme::paint_cover(ui, url, img_rect, 2.0 / 3.0, 10);
            } else {
                ui.painter().rect_filled(img_rect, 12, theme::surface());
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
                    theme::muted(),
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
                theme::text(),
            );
            if !member.role.is_empty() {
                ui.painter().text(
                    pos2(rect.left(), img_rect.bottom() + 26.0),
                    egui::Align2::LEFT_TOP,
                    &member.role,
                    FontId::proportional(11.5),
                    theme::muted(),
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
        if snap.detail.loading {
            episodes_skeleton(ui);
        } else {
            ui.horizontal(|ui| {
                ui.add_space(MARGIN);
                ui.label(
                    RichText::new(
                        "No episode list yet. Install a metadata add-on or add a TMDB key in Settings.",
                    )
                    .color(theme::muted()),
                );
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
    if let Some(picked) = super::title_page::season_header(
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
            Some(p) => details.push(format!(
                "{} left",
                theme::format_time((p.duration_secs - p.position_secs).max(0.0))
            )),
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
        let state = match on_disk {
            Some(v) if v.deleted => None,
            Some(v) => Some(match downloaded(snap, v) {
                Some(f) if f < 0.999 => (format!("Downloading {:.0}%", f * 100.0), ACCENT),
                _ => ("Downloaded".to_owned(), theme::good()),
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
                format!("Episode {}", episode.episode)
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
                "Play from your library. Right-click for other streams."
            } else {
                "Play the best stream. Right-click to pick one yourself."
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
const DOWNLOAD_NEXT: [usize; 3] = [3, 5, 10];

/// Download season / Download next N, asking first when it may not fit on
/// the drive.
fn download_buttons(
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
                    held: local(snap, key).is_some_and(|v| !v.deleted),
                },
            )
        })
        .collect();
    let today = torrent::calendar::today();
    let known: Vec<u64> = snap
        .shows
        .iter()
        .filter(|s| s.title_id.as_deref() == Some(title.id.as_str()))
        .flat_map(|s| s.episodes.iter().map(|e| e.size))
        .collect();
    let runtime = episodes.iter().find_map(|e| e.runtime);
    let confirm_id = ui.scope_id().with(("download-confirm", &title.id));
    let mut ask: Option<(GrabScope, usize)> = None;
    ui.add_space(2.0);
    ui.horizontal(|ui| {
        ui.add_space(MARGIN);
        ui.spacing_mut().item_spacing.x = 8.0;
        ui.label(
            RichText::new(icons::with_label(Icon::Download, "Download"))
                .size(13.0)
                .color(theme::muted()),
        );
        ui.add_space(4.0);
        let season_count = planner::to_download(&airings, today, GrabScope::Season(season)).len();
        let label = format!("Season {season}");
        if theme::Btn::new(&label, theme::Kind::Secondary)
            .size(theme::Size::Small)
            .enabled(season_count > 0)
            .show(ui)
            .on_hover_text(if season_count == 0 {
                "Every aired episode of this season is here, watched or on its way.".to_owned()
            } else {
                format!("Fetch the {season_count} aired episodes you haven't got or watched.")
            })
            .clicked()
        {
            ask = Some((GrabScope::Season(season), season_count));
        }
        for n in DOWNLOAD_NEXT {
            let count = planner::to_download(&airings, today, GrabScope::Next(n)).len();
            let label = format!("Next {n}");
            if theme::Btn::new(&label, theme::Kind::Secondary)
                .size(theme::Size::Small)
                .enabled(count > 0)
                .show(ui)
                .on_hover_text(format!(
                    "Download the next {n} episodes after the last one you watched."
                ))
                .clicked()
            {
                ask = Some((GrabScope::Next(n), count));
            }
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
    egui::Modal::new(confirm_id.with("modal")).show(ui.ctx(), |ui| {
        ui.set_width(380.0);
        ui.label(RichText::new("Not enough space?").size(17.0).strong());
        ui.add_space(6.0);
        ui.label(
            RichText::new(format!(
                "This needs about {}, and the drive has {} free. Downloads stop when it fills up.",
                theme::format_bytes(needed),
                theme::format_bytes(snap.free_space.unwrap_or(0)),
            ))
            .color(theme::muted()),
        );
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            if theme::Btn::new("Download anyway", theme::Kind::Primary)
                .show(ui)
                .clicked()
            {
                answer = Some(true);
            }
            if theme::Btn::new("Cancel", theme::Kind::Secondary)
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
fn scope_code(scope: torrent::planner::GrabScope) -> i64 {
    match scope {
        torrent::planner::GrabScope::Season(s) => i64::from(s),
        torrent::planner::GrabScope::Next(n) => -i64::try_from(n).unwrap_or(1),
    }
}

fn scope_of(code: i64) -> torrent::planner::GrabScope {
    if code < 0 {
        torrent::planner::GrabScope::Next(usize::try_from(-code).unwrap_or(1))
    } else {
        torrent::planner::GrabScope::Season(u32::try_from(code).unwrap_or(1))
    }
}

/// The quieter row under the actions: outside ratings, Remind me for the
/// next episode not out yet, how long it stays offline, its quality profile,
/// Sub or Dub, and Fix match.
fn extras_row(
    ui: &mut Ui,
    hero: &Hero<'_>,
    meta: &torrent::metadata::Metadata,
    ratings: &[torrent::mdblist::MdblistRating],
    actions: &mut Vec<Action>,
) {
    let Hero {
        snap,
        title,
        can_fix_match,
        ..
    } = *hero;
    let in_library = snap.detail.in_library;
    for rating in ratings {
        if let Some(label) = rating.pill_label() {
            let _ = theme::Btn::new(&label, theme::Kind::Chip)
                .size(theme::Size::Chip)
                .enabled(false)
                .show(ui);
        }
    }
    if let Some((key, day)) = next_unaired(meta) {
        let on = title.reminders.contains(&key);
        let when = torrent::calendar::label(day, torrent::calendar::today());
        let label = torrent::controller::episode_label(&key);
        let text = if on {
            icons::with_label(Icon::BellRing, &format!("Reminding you · {label} {when}"))
        } else {
            icons::with_label(Icon::Bell, &format!("Remind me · {label} {when}"))
        };
        if theme::pill(ui, &text, on)
            .on_hover_text("Get a notice in Sajilo the day this episode comes out.")
            .clicked()
        {
            actions.push(Action::Send(Command::SetReminder {
                title: title.id.clone(),
                video: key,
                on: !on,
            }));
        }
    }
    if in_library && title.keep_downloaded {
        offline_expiry(ui, title, actions);
    }
    if in_library && snap.settings.profiles.len() > 1 {
        profile_choice(ui, title, &snap.settings.profiles, actions);
    }
    if in_library
        && torrent::anime::is_anime(&title.id, meta.original_language.as_deref(), &meta.genres)
    {
        anime_audio_choice(ui, title, actions);
    }
    if can_fix_match
        && theme::pill(ui, &icons::with_label(Icon::Search, "Fix match"), false)
            .on_hover_text("Match this title to the right film or series on TMDB")
            .clicked()
    {
        open_fix_match_modal(ui.ctx(), title, actions);
    }
}

/// The text Share copies: name, year, the app link and a web link.
fn share_text(name: &str, year: Option<u16>, id: &str, kind: TitleKind) -> String {
    let mut text = year.map_or_else(|| name.to_owned(), |year| format!("{name} ({year})"));
    text.push('\n');
    text.push_str(&torrent::deeplink::title_link(id, kind));
    if let Some(web) = torrent::deeplink::web_link(id) {
        text.push('\n');
        text.push_str(&web);
    }
    text
}

/// The first episode that hasn't aired yet, and the day it airs.
fn next_unaired(meta: &torrent::metadata::Metadata) -> Option<(String, i64)> {
    let today = torrent::calendar::today();
    meta.episodes
        .iter()
        .filter(|e| e.season > 0)
        .filter_map(|e| {
            let day = e.aired.as_deref().and_then(torrent::calendar::day_of)?;
            (day > today).then(|| (episode_key(e.season, e.episode), day))
        })
        .min_by_key(|(_, day)| *day)
}

#[cfg(test)]
mod share_tests {
    use super::{TitleKind, share_text};

    #[test]
    fn share_text_has_the_app_and_web_links() {
        assert_eq!(
            share_text("Dune", Some(2021), "tmdb:movie:438631", TitleKind::Movie),
            "Dune (2021)\nsajilo://title/tmdb:movie:438631?k=movie\nhttps://www.themoviedb.org/movie/438631"
        );
        assert_eq!(
            share_text("X", None, "kitsu:1", TitleKind::Series),
            "X\nsajilo://title/kitsu:1?k=series"
        );
    }
}

#[cfg(test)]
mod download_tests {
    use super::*;
    use torrent::planner::GrabScope;

    #[test]
    fn scopes_survive_egui_memory() {
        for scope in [GrabScope::Season(3), GrabScope::Next(5)] {
            assert_eq!(scope_of(scope_code(scope)), scope);
        }
    }
}
