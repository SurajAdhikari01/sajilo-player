//! A title's page for anything found through search or an add-on: backdrop,
//! poster and details, then the episodes (or the film) with the stream picker.
//!
//! Every title opens here, from search, Discover or the library. Episodes a
//! torrent in the library holds are marked and play from disk with one click;
//! the rest play the best stream, or list them all on right-click.

use crate::ui::i18n::{t, tf};
use eframe::egui::{self, Color32, FontId, Rect, RichText, Sense, Ui, pos2, vec2};
use torrent::controller::{Command, LocalVideo, Snapshot, StreamRequest};
use torrent::discovery::TitleCard;
use torrent::library::{MOVIE_KEY, Title, TitleKind, episode_key};
use torrent::planner::QualityProfile;

use super::Action;
use super::episode_tile;
use super::icons::{self, Icon};
use super::stream_picker;
use super::theme::{self, ACCENT, MARGIN};

mod audio;
mod choose;
mod fix_match;
use fix_match::{fix_match_modal, open_fix_match_modal};
mod episodes;
use episodes::episodes;
mod peek;
pub use peek::{card_clicks, peek};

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
                    t("This title isn't rated for kids, so it can't be played on a Kids profile."),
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
                RichText::new(tf(format!("Couldn't load all details: {error}")))
                    .size(12.5)
                    .color(theme::muted()),
            );
            ui.add_space(8.0);
            if ui.link(RichText::new(t("Try again")).size(12.5)).clicked() {
                actions.push(load_again(title));
            }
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
                            .map(|(s, e)| tf(format!("Where to watch S{s} · E{e}")))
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

/// Asks for a title's details again, after they failed to come.
fn load_again(title: &Title) -> Action {
    let meta = title.metadata.clone().unwrap_or_default();
    Action::Send(Command::OpenTitle(Box::new(TitleCard {
        id: title.id.clone(),
        kind: title.kind,
        name: title.name.clone(),
        year: meta.year,
        poster: meta.poster_url,
        overview: meta.overview,
        source: String::new(),
        rating: None,
        genres: Vec::new(),
        popularity: 0,
    })))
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
        let first = if title.kind == TitleKind::Movie {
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
        if let Some(key) = first.clone()
            && theme::primary_button(ui, &icons::with_label(Icon::Play, t("Play")))
                .on_hover_text(t(
                    "Play the best stream using your quality profile and settings",
                ))
                .clicked()
        {
            *selected = Some(key.clone());
            actions.push(find(title, &key, true));
        }
        if let Some(key) = &first {
            audio::button(ui, snap, title, key, selected, actions);
        }
        return None;
    };
    // A copy without the language chosen isn't the one to play.
    let on_disk = local(snap, &next.key).filter(|_| audio::plays_here(snap, title, &next.key));
    let verb = if next.resume {
        t("Continue")
    } else {
        t("Play")
    };
    let mut label = if next.label.is_empty() {
        verb.to_owned()
    } else {
        format!("{verb} {}", next.label)
    };
    if let Some(name) = next.name.as_ref().filter(|n| !n.is_empty()) {
        label = format!("{label} · {name}");
    }
    let play = theme::primary_button(ui, &icons::with_label(Icon::Play, &label)).clicked();
    let start_over = next.resume
        && theme::secondary_button(ui, &icons::icon(Icon::RotateCcw))
            .on_hover_text(t("Play from the beginning"))
            .clicked();
    if start_over {
        actions.push(Action::Send(Command::StartOver {
            title: title.id.clone(),
            key: next.key.clone(),
        }));
    }
    if play || start_over {
        if let Some(video) = on_disk {
            play_local(title, video, actions);
        } else {
            *selected = Some(next.key.clone());
            actions.push(find(title, &next.key, true));
        }
    }
    if theme::secondary_button(ui, &icons::with_label(Icon::ListVideo, t("More streams")))
        .on_hover_text(t("Every way to watch it, to pick one yourself."))
        .clicked()
    {
        *selected = Some(next.key.clone());
        actions.push(find(title, &next.key, false));
    }
    audio::button(ui, snap, title, &next.key, selected, actions);
    let note = if next.resume && next.duration_secs > 0.0 {
        tf(format!(
            "{} left",
            theme::format_time((next.duration_secs - next.position_secs).max(0.0))
        ))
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
            .map_or_else(|| t("Default profile"), |p| p.name.as_str())
            .to_owned()
    };
    egui::ComboBox::from_id_salt(("title-profile", &title.id))
        .selected_text(icons::with_label(Icon::SlidersHorizontal, &name(current)))
        .show_ui(ui, |ui| {
            let mut choice = current.map(str::to_owned);
            ui.selectable_value(&mut choice, None, t("Default profile"));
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
        .on_hover_text(t("The quality profile this title's streams are ranked by."));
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
        ui.label(
            RichText::new(t("Pick an episode to see where to watch it.")).color(theme::muted()),
        );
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
    if let Some(logo) = meta.logo_url.as_deref() {
        // Loaded ahead, so the loading screen has it from its first moment.
        let _size = theme::artwork_size(ui, logo);
    }
    let full = ui.available_width();
    let top = ui.cursor().top();
    let band = Rect::from_min_size(pos2(ui.max_rect().left(), top), vec2(full, BACKDROP_H));
    let bg = theme::bg();
    // The page takes a little of the artwork's own colour.
    let tint = theme::art_colors(meta.poster_url.as_deref(), &title.name).0;
    let tint = bg.lerp_to_gamma(tint, if theme::is_light() { 0.10 } else { 0.24 });
    if let Some(url) = meta.backdrop_url.as_deref() {
        theme::paint_cover(ui, url, band, 16.0 / 9.0, 0);
        ui.painter().rect_filled(band, 0, tint.gamma_multiply(0.62));
        let left = Rect::from_min_size(band.min, vec2(band.width() * 0.6, band.height()));
        theme::horizontal_gradient(ui, left, bg, Color32::TRANSPARENT);
        let below = Rect::from_min_max(
            pos2(band.left(), band.height().mul_add(-0.65, band.bottom())),
            band.max,
        );
        theme::vertical_gradient(ui, below, Color32::TRANSPARENT, bg);
    } else {
        theme::vertical_gradient(ui, band, tint, bg);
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
        if !super::flight::arriving(ui, poster, 2.0 / 3.0, 12) {
            theme::cover_or_colors(
                ui,
                meta.poster_url.as_deref(),
                poster,
                2.0 / 3.0,
                12,
                (top_color, bottom_color),
            );
        }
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
            let quality = snap
                .titles
                .iter()
                .find(|t| t.id == title.id)
                .map_or(&[][..], |t| &t.quality);
            facts(ui, title, &meta, (detail, quality), actions);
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

/// `4K` or `HDR` in a thin outline: what your copy offers.
fn quality_badge(ui: &mut Ui, text: &str) {
    let galley = ui.painter().layout_no_wrap(
        text.to_owned(),
        egui::FontId::new(11.0, theme::semibold()),
        theme::text_soft(),
    );
    let (rect, response) = ui.allocate_exact_size(galley.size() + vec2(12.0, 6.0), Sense::hover());
    ui.painter().rect_stroke(
        rect,
        theme::RADIUS_XS,
        egui::Stroke::new(1.0, theme::muted()),
        egui::StrokeKind::Inside,
    );
    ui.painter()
        .galley(rect.min + vec2(6.0, 3.0), galley, theme::text_soft());
    response.on_hover_text(tf(format!("Your copy is in {text}")));
}

/// Trailers and other videos about a title, which open in the browser.
fn extras_button(ui: &mut Ui, meta: &torrent::metadata::Metadata) {
    let watch = |ui: &Ui, key: &str| {
        ui.ctx().open_url(egui::OpenUrl::new_tab(format!(
            "https://www.youtube.com/watch?v={key}"
        )));
    };
    // Details fetched before extras were kept know only the trailer.
    if meta.extras.len() < 2 {
        let only = meta.extras.first().map(|e| e.key.as_str());
        if let Some(key) = only.or(meta.trailer_key.as_deref())
            && action_icon(
                ui,
                Icon::Clapperboard,
                false,
                "Watch the trailer in your browser",
            )
            .clicked()
        {
            watch(ui, key);
        }
        return;
    }
    let button = action_icon(
        ui,
        Icon::Clapperboard,
        false,
        t("Trailers and extras, in your browser"),
    );
    egui::Popup::menu(&button).width(320.0).show(|ui| {
        egui::ScrollArea::vertical()
            .max_height(340.0)
            .show(ui, |ui| {
                let mut kind = "";
                for extra in &meta.extras {
                    if extra.kind != kind {
                        kind = &extra.kind;
                        ui.add_space(4.0);
                        ui.label(RichText::new(kind).size(12.0).color(theme::muted()));
                    }
                    let name = if extra.name.is_empty() {
                        kind
                    } else {
                        &extra.name
                    };
                    let row = egui::Button::new(name).truncate();
                    if ui.add(row).on_hover_text(name).clicked() {
                        watch(ui, &extra.key);
                        ui.close();
                    }
                }
            });
    });
}

/// Year, kind, rating and genres on one quiet line, the genres opening
/// their pages, then whether it's in the library.
fn facts(
    ui: &mut Ui,
    title: &Title,
    meta: &torrent::metadata::Metadata,
    (detail, quality): (&torrent::controller::DetailView, &[&str]),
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
                TitleKind::Movie => t("Movie"),
                TitleKind::Series => t("Series"),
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
                    .on_hover_text(tf(format!("Browse {genre}")))
                    .clicked()
                {
                    actions.push(Action::OpenGenre(known.name.to_owned()));
                }
            }
        }
        if !quality.is_empty() {
            ui.add_space(14.0);
            for badge in quality {
                quality_badge(ui, badge);
                ui.add_space(6.0);
            }
        }
        if detail.in_library {
            ui.add_space(16.0);
            // Goes to the next line whole.
            ui.add(
                egui::Label::new(
                    RichText::new(icons::with_label(Icon::CircleCheck, t("In your library")))
                        .size(13.0)
                        .color(theme::good()),
                )
                .extend(),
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
                t("On your Watchlist. Click to remove.")
            } else {
                "Add to Watchlist"
            },
        ),
        (
            TitleList::Favorites,
            title.favorite,
            Icon::Heart,
            if title.favorite {
                t("A favorite. Click to remove.")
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
                t("Following: new episodes show up in Following and the calendar. Click to stop.")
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
            t("Shuffling: episodes play in random order. Click to play them in order again.")
        } else {
            t("Shuffle: play a random episode, then keep picking at random")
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
        let choosing =
            !saved && title.kind == TitleKind::Series && meta.episodes.iter().any(|e| e.season > 0);
        let tip = if choosing {
            t("Download for offline: a whole season, or the episodes you pick.")
        } else if saved {
            t(
                "What is downloaded stays on this device, even once watched. Click to stop keeping it.",
            )
        } else {
            t("Keep what is downloaded for 30 days, even once watched. This downloads nothing new.")
        };
        let icon = if saved {
            Icon::HardDrive
        } else {
            Icon::HardDriveDownload
        };
        let clicked = action_icon(ui, icon, saved, tip).clicked();
        if clicked && choosing {
            choose::open(ui, &title.id, true);
        } else if clicked {
            actions.push(Action::Send(Command::SetOffline {
                title: title.id.clone(),
                expiry: (!saved).then_some(torrent::planner::OfflineExpiry::Days(30)),
            }));
        }
    }
    extras_button(ui, meta);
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
        ui.label(
            RichText::new(t("Link copied"))
                .size(12.5)
                .color(theme::good()),
        );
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
    let from = theme::mark(ui);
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
    theme::sink(ui, from, &response);
    theme::pop(ui, from, &response, on);
    response
}

/// How long a title saved offline is kept.
fn offline_expiry(ui: &mut Ui, title: &Title, actions: &mut Vec<Action>) {
    use torrent::planner::OfflineExpiry;
    let until = title.offline_until.map_or_else(
        || t("until removed").to_owned(),
        |until| torrent::planner::expires_label(until, torrent::library::now_secs()),
    );
    egui::ComboBox::from_id_salt(("offline-expiry", &title.id))
        .selected_text(icons::with_label(
            Icon::HardDrive,
            &tf(format!("Kept · {until}")),
        ))
        .show_ui(ui, |ui| {
            for (label, expiry) in [
                ("7 days", OfflineExpiry::Days(7)),
                ("30 days", OfflineExpiry::Days(30)),
                (t("Until removed"), OfflineExpiry::Forever),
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
        .on_hover_text(t("How long its files stay on this device"));
}

fn cast_row(ui: &mut Ui, cast: &[torrent::metadata::CastMember], actions: &mut Vec<Action>) {
    super::widgets::section_header(ui, t("Cast & Crew"), None);
    let arrow_y = 87.0;
    super::carousel::show(ui, "detail-cast", 20.0, arrow_y, |ui| {
        for member in cast {
            let (rect, response) = ui.allocate_exact_size(vec2(116.0, 222.0), Sense::click());
            let response = crate::ui::access::button(response, &member.name);
            let response = response
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(format!("Search filmography for {}", member.name));
            let img_rect = Rect::from_min_size(rect.min, vec2(116.0, 174.0));
            if let Some(url) = &member.profile_url {
                theme::paint_cover(ui, url, img_rect, 2.0 / 3.0, 10);
            } else {
                ui.painter()
                    .rect_filled(img_rect, theme::RADIUS_MD, theme::surface());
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
                    theme::RADIUS_MD,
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
    super::widgets::section_header(ui, t("More Like This"), None);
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
                ..torrent::discovery::TitleCard::default()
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
            if super::widgets::card(ui, t("More Like This"), &c)
                .0
                .clicked()
            {
                actions.push(Action::OpenTitle(Box::new(card)));
            }
        }
    });
}

/// The quieter row under the actions: outside ratings, Remind me for the
/// next episode not out yet, how long it stays offline, its quality profile,
/// and Fix match.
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
            icons::with_label(
                Icon::BellRing,
                &tf(format!("Reminding you · {label} {when}")),
            )
        } else {
            icons::with_label(Icon::Bell, &tf(format!("Remind me · {label} {when}")))
        };
        if theme::pill(ui, &text, on)
            .on_hover_text(t("Get a notice in Sajilo the day this episode comes out."))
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
    if can_fix_match
        && theme::pill(ui, &icons::with_label(Icon::Search, t("Fix match")), false)
            .on_hover_text(t("Match this title to the right movie or series on TMDB"))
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
    use super::episodes::{here_or_coming, scope_code, scope_of};
    use torrent::controller::{EpisodeView, LocalVideo, ShowView, Snapshot};
    use torrent::planner::GrabScope;

    /// A season's torrent lists all its episodes but fetches only the next few.
    #[test]
    fn an_episode_only_listed_in_a_torrent_can_be_downloaded() {
        let mut snap = Snapshot::default();
        let file = |file_id, downloaded, wanted, asked| EpisodeView {
            file_id,
            size: 10,
            downloaded,
            wanted,
            asked,
            ..EpisodeView::default()
        };
        snap.shows.push(ShowView {
            id: "pack".to_owned(),
            episodes: vec![
                file(0, 10, false, false),
                file(1, 2, true, false),
                file(2, 1, false, false),
                file(3, 0, false, true),
            ],
            ..ShowView::default()
        });
        snap.detail.local = (0..4)
            .map(|file_id| LocalVideo {
                key: format!("1:{}", file_id + 1),
                show: "pack".to_owned(),
                file_id,
                deleted: false,
                file: false,
            })
            .collect();
        let held = |key: &str| here_or_coming(&snap, key);
        assert!(held("1:1") && held("1:2") && held("1:4"));
        assert!(!held("1:3") && !held("1:5"));
    }

    #[test]
    fn scopes_survive_egui_memory() {
        for scope in [GrabScope::Season(3), GrabScope::Next(5)] {
            assert_eq!(scope_of(scope_code(scope)), scope);
        }
    }
}
