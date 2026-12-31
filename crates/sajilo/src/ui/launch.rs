//! The screen shown the moment something is asked to play, before its video
//! exists: its logo over its backdrop, filling up as the video loads, with one
//! line saying what the wait is about. A long wait adds something to read. The
//! player takes its place once it starts.

use crate::ui::i18n::{t, tf};
use std::time::Instant;

use eframe::egui::{self, Color32, FontId, Rect, RichText, Ui, pos2, vec2};
use torrent::controller::{LoadingPhase, Snapshot};
use torrent::library::Title;

use super::icons::{self, Icon};
use super::theme;

/// A video being started.
pub struct Launch {
    pub title_id: String,
    pub video_key: String,
    pub name: String,
    /// `S05E07 · Hitting Home` for an episode, the year for a film.
    pub detail: String,
    /// The title drawn as its logo, when it has one.
    logo: Option<String>,
    /// Whether the logo or the written name shows, once chosen.
    mark: Option<Mark>,
    backdrop: Option<String>,
    backdrop_aspect: f32,
    since: Instant,
    /// mpv plays this video already: the controller can be a while in saying so.
    shown: bool,
    /// Smoothed progress value in `0.0..=1.0`.
    lerped_progress: f32,
    /// When `LoadingPhase::Ready` was first observed, for the 200ms fade-out.
    ready_at: Option<Instant>,
    /// The last error when this started, so only a new one counts.
    error_before: Option<String>,
    about: About,
}

/// How the title is drawn. Chosen once per start, so it never changes from
/// one lettering to another while the viewer watches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mark {
    Logo,
    Name,
}

/// How long the logo may take to load before the written name shows instead.
const LOGO_WITHIN_SECS: f32 = 0.7;

/// What to draw for the title, `secs` into the start: what was `chosen`
/// before, else the logo once `logo_ready`, else the name when time is up.
/// Nothing while the logo may still come.
fn choose_mark(chosen: Option<Mark>, logo_ready: bool, secs: f32) -> Option<Mark> {
    chosen.or(if logo_ready {
        Some(Mark::Logo)
    } else if secs >= LOGO_WITHIN_SECS {
        Some(Mark::Name)
    } else {
        None
    })
}

/// What the loading screen shows to read, all of it known before the first
/// byte arrives.
#[derive(Default)]
struct About {
    /// `Resuming at 23:14`, when it does.
    resume: String,
    /// The episode's synopsis, else the title's.
    overview: String,
    /// Previous episode recap when resuming after > 7 days (`label`, `overview`).
    previously: Option<(String, String)>,
}

impl About {
    fn of(title: &Title, video_key: &str, snap: &Snapshot) -> Self {
        let meta = title.metadata.as_ref();
        let episode = torrent::library::parse_episode_key(video_key).and_then(|(s, e)| {
            meta?
                .episodes
                .iter()
                .find(|ep| ep.season == s && ep.episode == e)
        });
        let resume = snap
            .titles
            .iter()
            .find(|t| t.id == title.id)
            .and_then(|t| t.up_next.as_ref())
            .filter(|n| n.key == video_key && n.resume && n.position_secs >= 15.0);
        let resume = resume.map_or_else(String::new, |next| {
            tf(format!(
                "Resuming at {}",
                theme::format_time(next.position_secs)
            ))
        });
        let overview = episode
            .map(|e| e.overview.trim())
            .filter(|o| !o.is_empty())
            .or_else(|| meta.map(|m| m.overview.trim()))
            .unwrap_or_default()
            .to_owned();
        let previously = if torrent::planner::show_previously(
            title.last_watched_at,
            torrent::library::now_secs(),
        ) {
            torrent::library::parse_episode_key(video_key).and_then(|(s, e)| {
                let eps = &meta?.episodes;
                let idx = eps
                    .iter()
                    .position(|ep| ep.season == s && ep.episode == e)?;
                let prev = idx.checked_sub(1).and_then(|i| eps.get(i))?;
                let ov = prev.overview.trim();
                if ov.is_empty() {
                    return None;
                }
                let label = if prev.name.is_empty() {
                    tf(format!(
                        "Previously on S{:02}E{:02}",
                        prev.season, prev.episode
                    ))
                } else {
                    tf(format!(
                        "Previously on S{:02}E{:02} · {}",
                        prev.season, prev.episode, prev.name
                    ))
                };
                Some((label, ov.to_owned()))
            })
        } else {
            None
        };
        Self {
            resume,
            overview,
            previously,
        }
    }

    /// Keeps what is known, taking anything newer that has more to say.
    fn merge(&mut self, newer: Self) {
        for (old, new) in [
            (&mut self.resume, newer.resume),
            (&mut self.overview, newer.overview),
        ] {
            if !new.is_empty() {
                *old = new;
            }
        }
    }
}

impl Launch {
    /// Takes note once mpv shows a file it opened after Play was pressed.
    /// Returns whether that is news.
    pub fn follow(&mut self, player: &torrent::player::PlayerState) -> bool {
        let before = self.shown;
        self.shown = player.shown && player.opened_at.is_some_and(|at| at >= self.since);
        self.shown && !before
    }

    /// Whether mpv shows this video. Until then its picture is of the one before.
    #[must_use]
    pub const fn shown(&self) -> bool {
        self.shown
    }

    /// Whether this starts the same video as `other`.
    #[must_use]
    pub fn same_video(&self, other: &Self) -> bool {
        self.title_id == other.title_id && self.video_key == other.video_key
    }

    /// How long since Play was pressed.
    #[must_use]
    pub fn waited(&self) -> std::time::Duration {
        self.since.elapsed()
    }

    pub fn new(title: &Title, video_key: &str, snap: &Snapshot) -> Self {
        let meta = title.metadata.as_ref();
        let detail = torrent::library::parse_episode_key(video_key).map_or_else(
            || {
                meta.and_then(|m| m.year)
                    .map(|y| y.to_string())
                    .unwrap_or_default()
            },
            |(season, episode)| {
                let name = meta
                    .and_then(|m| {
                        m.episodes
                            .iter()
                            .find(|e| e.season == season && e.episode == episode)
                    })
                    .map(|e| e.name.clone())
                    .filter(|n| !n.is_empty());
                name.map_or_else(
                    || format!("S{season:02}E{episode:02}"),
                    |name| format!("S{season:02}E{episode:02} · {name}"),
                )
            },
        );
        let (backdrop, backdrop_aspect) = backdrop_of(title, video_key);
        Self {
            title_id: title.id.clone(),
            video_key: video_key.to_owned(),
            name: title.name.clone(),
            detail,
            logo: meta.and_then(|m| m.logo_url.clone()),
            mark: None,
            backdrop,
            backdrop_aspect,
            since: Instant::now(),
            shown: false,
            lerped_progress: 0.04,
            ready_at: None,
            error_before: snap.last_error.clone(),
            about: About::of(title, video_key, snap),
        }
    }

    /// Starts the overlay over for a retry: the clock, the bar, and which error
    /// is old news.
    pub fn restart(&mut self, snap: &Snapshot) {
        self.since = Instant::now();
        self.shown = false;
        self.lerped_progress = 0.04;
        self.ready_at = None;
        self.error_before.clone_from(&snap.last_error);
    }

    /// Updates metadata (e.g. richer still/backdrop or episode name) without
    /// resetting `since` or `lerped_progress`.
    pub fn enrich(&mut self, title: &Title, video_key: &str, snap: &Snapshot) {
        if self.title_id != title.id {
            return;
        }
        self.about.merge(About::of(title, video_key, snap));
        video_key.clone_into(&mut self.video_key);
        let meta = title.metadata.as_ref();
        if let Some((season, episode)) = torrent::library::parse_episode_key(video_key) {
            let name = meta
                .and_then(|m| {
                    m.episodes
                        .iter()
                        .find(|e| e.season == season && e.episode == episode)
                })
                .map(|e| e.name.clone())
                .filter(|n| !n.is_empty());
            self.detail = name.map_or_else(
                || format!("S{season:02}E{episode:02}"),
                |name| format!("S{season:02}E{episode:02} · {name}"),
            );
        }
        if self.logo.is_none() {
            self.logo = meta.and_then(|m| m.logo_url.clone());
        }
        let (backdrop, aspect) = backdrop_of(title, video_key);
        if backdrop.is_some() && (self.backdrop.is_none() || aspect > 1.0) {
            self.backdrop = backdrop;
            self.backdrop_aspect = aspect;
        }
    }
}

/// The picture behind the loading screen and its shape: the title's backdrop,
/// which is sharp at full size, else the episode's still, else the poster.
fn backdrop_of(title: &Title, video_key: &str) -> (Option<String>, f32) {
    let Some(meta) = title.metadata.as_ref() else {
        return (None, 16.0 / 9.0);
    };
    let still = || {
        let (season, episode) = torrent::library::parse_episode_key(video_key)?;
        meta.episode(season, episode)?.still_url.clone()
    };
    meta.backdrop_url.clone().or_else(still).map_or_else(
        || (meta.poster_url.clone(), 2.0 / 3.0),
        |wide| (Some(wide), 16.0 / 9.0),
    )
}

/// What happened on the loading overlay this frame.
pub enum Outcome {
    Wait,
    /// Open the Streams drawer so the viewer can pick another stream.
    ChooseStream,
    /// Try the same video again, from where the viewer left off.
    Retry,
    /// Fade-out finished after frame 1; clear the launch state.
    Finished,
}

/// Renders the loading overlay strictly inside `video_rect`, in proportion to it.
/// It lies on a darkened picture, so its text is light in either look.
pub fn show_in_video_rect(
    ui: &mut Ui,
    rect: Rect,
    launch: &mut Launch,
    snap: &Snapshot,
    video_fresh_frame: bool,
    stats_for_nerds: bool,
) -> Outcome {
    theme::on_dark(|| draw(ui, rect, launch, snap, video_fresh_frame, stats_for_nerds))
}

fn draw(
    ui: &mut Ui,
    rect: Rect,
    launch: &mut Launch,
    snap: &Snapshot,
    video_fresh_frame: bool,
    stats_for_nerds: bool,
) -> Outcome {
    let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    ui.set_clip_rect(rect.intersect(ui.clip_rect()));

    let state = snap
        .loading_state
        .as_ref()
        .filter(|s| s.title_id == launch.title_id && s.video_key == launch.video_key);

    let playing = snap.now_playing.is_some() || snap.now_playing_direct.is_some();
    // `playing` alone can still mean the video before this one.
    let is_ready = video_fresh_frame && playing && launch.shown;
    if is_ready {
        launch.ready_at.get_or_insert_with(Instant::now);
        launch.lerped_progress = 1.0;
    }

    let enter_fade = (launch.since.elapsed().as_secs_f32() / 0.2).clamp(0.0, 1.0);
    let exit_fade = launch.ready_at.map_or(1.0, |t| {
        1.0 - (t.elapsed().as_secs_f32() / 0.2).clamp(0.0, 1.0)
    });
    if exit_fade <= 0.0 {
        return Outcome::Finished;
    }
    let fade = enter_fade * exit_fade;
    if fade < 1.0 {
        ui.multiply_opacity(fade);
    }
    ui.ctx().request_repaint();

    // Backdrop: never stretch a 2:3 portrait poster to 16:9.
    let elapsed_all = launch.since.elapsed().as_secs_f32();
    let (ambient_top, ambient_bottom) = theme::art_colors(launch.backdrop.as_deref(), &launch.name);
    theme::vertical_gradient(
        &ui,
        rect,
        ambient_top.gamma_multiply(0.45),
        ambient_bottom.gamma_multiply(0.35),
    );
    if let Some(url) = &launch.backdrop {
        if launch.backdrop_aspect < 1.0 {
            // Portrait poster fallback: keep true 2:3 aspect-fill + stronger dark scrim.
            theme::paint_cover(&ui, url, rect, launch.backdrop_aspect, 0);
            ui.painter().rect_filled(rect, 0, theme::scrim(208));
        } else {
            // A Ken Burns push-in and drift, dark enough at the bottom to read on.
            let (zoom, drift) = ken_burns(elapsed_all);
            let bg_rect = Rect::from_center_size(
                rect.center() + vec2(rect.width() * drift, 0.0),
                rect.size() * zoom,
            );
            theme::paint_cover(&ui, url, bg_rect, launch.backdrop_aspect, 0);
            theme::vertical_gradient(&ui, rect, theme::scrim(130), theme::scrim(205));
        }
    } else {
        ui.painter().rect_filled(rect, 0, theme::scrim(196));
    }

    // Smoothly lerp progress toward the backend target.
    let elapsed = state.map_or_else(|| launch.since.elapsed().as_secs_f32(), |s| s.elapsed_secs);
    let target_progress =
        state.map_or_else(|| elapsed.mul_add(0.25, 0.25).min(0.92), |s| s.progress);
    let dt = ui.input(|i| i.stable_dt).clamp(0.001, 0.05);
    launch.lerped_progress = ease_progress(launch.lerped_progress, target_progress, dt);

    if let Some(logo) = state.and_then(|s| s.logo_url.as_ref()) {
        launch.logo.get_or_insert_with(|| logo.clone());
    }
    // The logo sits just above the middle; everything else goes under it.
    let mark = Rect::from_center_size(
        pos2(rect.center().x, rect.height().mul_add(0.42, rect.top())),
        vec2(
            (rect.width() * 0.46).clamp(200.0, 560.0),
            (rect.height() * 0.24).clamp(72.0, 200.0),
        ),
    );
    let logo_shown = paint_mark(&mut ui, launch, mark, elapsed_all);

    let stack_rect = Rect::from_min_max(
        pos2(
            mark.center().x - (rect.width() * 0.36).clamp(150.0, 320.0),
            mark.bottom() + (rect.height() * 0.03).clamp(10.0, 24.0),
        ),
        pos2(
            mark.center().x + (rect.width() * 0.36).clamp(150.0, 320.0),
            rect.bottom(),
        ),
    );
    let mut stack = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(stack_rect)
            .layout(egui::Layout::top_down(egui::Align::Center)),
    );

    let mut outcome = Outcome::Wait;
    let mut failed = false;
    stack.vertical_centered(|ui| {
        // A logo can be hard to read, so the name is written out under it too.
        let caption = [
            if logo_shown { launch.name.as_str() } else { "" },
            launch.detail.as_str(),
            launch.about.resume.as_str(),
        ]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("  ·  ");
        if !caption.is_empty() {
            ui.label(
                RichText::new(caption)
                    .size((rect.height() * 0.025).clamp(13.0, 17.0))
                    .color(theme::text()),
            );
        }

        // Progressive disclosure: no status at first (the details above are
        // enough), then one calm plain-language line if it takes a moment.
        let new_error = snap
            .last_error
            .as_ref()
            .filter(|e| Some(*e) != launch.error_before.as_ref());
        let failed_msg = state
            .and_then(|s| match &s.phase {
                LoadingPhase::Failed(msg) => Some(msg.as_str()),
                _ => None,
            })
            .or_else(|| new_error.map(String::as_str));

        failed = failed_msg.is_some();
        if let Some(err) = failed_msg {
            ui.add_space(14.0);
            ui.label(RichText::new(err).size(13.0).color(theme::error()));
            ui.add_space(12.0);
            let retry = icons::with_label(Icon::RotateCw, t("Retry"));
            let another = icons::with_label(Icon::ListVideo, t("Try another version"));
            // Wide enough for the longer label, so the pair stays centred.
            let each = 180.0f32;
            let width = each.mul_add(2.0, 10.0);
            ui.allocate_ui_with_layout(
                vec2(width, 36.0),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    if theme::Btn::new(&retry, theme::Kind::Primary)
                        .size(theme::Size::Medium)
                        .min_width(each)
                        .show(ui)
                        .clicked()
                    {
                        outcome = Outcome::Retry;
                    }
                    if theme::Btn::new(&another, theme::Kind::Secondary)
                        .size(theme::Size::Medium)
                        .min_width(each)
                        .show(ui)
                        .clicked()
                    {
                        outcome = Outcome::ChooseStream;
                    }
                },
            );
        } else if (elapsed >= STATUS_AFTER_SECS || (state.is_none() && elapsed >= 0.8)) && !is_ready
        {
            let threshold = if state.is_none() {
                0.8
            } else {
                STATUS_AFTER_SECS
            };
            let text_alpha = ((elapsed - threshold) / 0.35).clamp(0.0, 1.0);
            let status_copy = match state.map(|s| (&s.phase, s.progress)) {
                Some((LoadingPhase::SwitchingSource, _)) => t("Trying another source…"),
                Some((LoadingPhase::StartingDecoder, _)) => t("Starting…"),
                Some((LoadingPhase::Buffering, p)) if p >= 0.60 => t("Almost ready…"),
                Some((LoadingPhase::RacingSources, _)) => t("Finding the best version…"),
                Some(_) => t("Getting it ready…"),
                None => t("Opening…"),
            };
            ui.add_space(10.0);
            let line = state
                .and_then(|s| swarm_line(s.elapsed_secs, s.peers, s.speed_mibps))
                .map_or_else(
                    || status_copy.to_owned(),
                    |swarm| format!("{status_copy}  {swarm}"),
                );
            let line = state
                .filter(|s| s.elapsed_secs >= DETAILS_AFTER_SECS)
                .and_then(|s| wait_words(s.wait_secs?))
                .map_or_else(|| line.clone(), |wait| format!("{line}  ·  {wait}"));
            ui.label(
                RichText::new(line)
                    .size(13.5)
                    .color(theme::text_soft().gamma_multiply(text_alpha)),
            );
            if state.is_some_and(|s| s.show_switch_button) {
                ui.add_space(12.0);
                if theme::pill(
                    ui,
                    &icons::with_label(Icon::ListVideo, t("Try another version")),
                    false,
                )
                .clicked()
                {
                    outcome = Outcome::ChooseStream;
                }
            }
        }
    });

    if !failed {
        something_to_read(
            &ui,
            rect,
            stack.min_rect().bottom(),
            &launch.about,
            elapsed_all,
        );
    }

    if stats_for_nerds && let Some(s) = state {
        paint_stats_for_nerds(&ui, rect, s);
    }

    outcome
}

/// Paints the title's logo in the middle of `area`, or its name when the logo
/// didn't load in time (see [`choose_mark`]): faint, and lit from the left as far as the video has loaded.
/// Returns whether the logo is what shows.
fn paint_mark(ui: &mut Ui, launch: &mut Launch, area: Rect, secs: f32) -> bool {
    const FAINT: f32 = 0.28;
    let progress = launch.lerped_progress.clamp(0.0, 1.0);
    // A slow breath, so a quiet wait still looks alive.
    let breath = if theme::reduce_motion() {
        1.0
    } else {
        0.09f32.mul_add((secs * std::f32::consts::TAU / 2.6).cos(), 0.91)
    };
    let clip = ui.clip_rect();
    let lit = |shape: Rect| {
        Rect::from_min_max(
            pos2(shape.left(), area.top()),
            pos2(shape.width().mul_add(progress, shape.left()), area.bottom()),
        )
        .intersect(clip)
    };

    let logo = launch
        .logo
        .as_deref()
        .and_then(|url| Some((url, theme::artwork_size(ui, url)?)));
    launch.mark = choose_mark(launch.mark, logo.is_some(), secs);
    let Some(mark) = launch.mark else {
        return false;
    };
    let shown = ui.ctx().animate_bool_with_time(
        ui.scope_id().with(("launch-mark", launch.since)),
        true,
        0.25,
    );
    if mark == Mark::Logo
        && let Some((url, size)) = logo
    {
        let scale = (area.width() / size.x).min(area.height() / size.y);
        let at = Rect::from_center_size(area.center(), size * scale);
        let tint = |alpha: f32| Color32::WHITE.gamma_multiply(alpha * breath * shown);
        theme::paint_whole(ui, url, at, tint(FAINT));
        let mut bright = ui.new_child(egui::UiBuilder::new().max_rect(area));
        bright.set_clip_rect(lit(at));
        theme::paint_whole(&bright, url, at, tint(1.0));
    }
    if mark == Mark::Name {
        let size = (area.height() * 0.36).clamp(26.0, 60.0);
        let galley = ui.painter().layout_job(wrapped(
            &launch.name,
            size,
            Color32::PLACEHOLDER,
            area.width(),
            2,
        ));
        let at = pos2(area.center().x, area.center().y - galley.size().y / 2.0);
        let ink = |alpha: f32| Color32::WHITE.gamma_multiply(alpha * breath * shown);
        let shape = galley.rect.translate(at.to_vec2());
        ui.painter().galley(at, galley.clone(), ink(FAINT));
        ui.painter()
            .with_clip_rect(lit(shape))
            .galley(at, galley, ink(1.0));
    }
    mark == Mark::Logo
}

/// Seconds into a start before the recap or synopsis joins, at the bottom.
const READ_AFTER_SECS: f32 = 8.0;

/// A recap of the last episode, or what this one is about, for a longer wait.
/// Nothing when it would run into what is above `clear_from`.
fn something_to_read(ui: &Ui, rect: Rect, clear_from: f32, about: &About, secs: f32) {
    let alpha = ((secs - READ_AFTER_SECS) / 0.6).clamp(0.0, 1.0);
    let (label, text) = match &about.previously {
        Some((label, text)) => (label.as_str(), text.as_str()),
        // Beside the page, the strip under the video already tells it.
        None if rect.height() + 1.0 < ui.ctx().content_rect().height() => return,
        None => ("", about.overview.as_str()),
    };
    if alpha <= 0.0 || text.is_empty() {
        return;
    }
    let width = (rect.width() - 48.0).min(640.0);
    let body = ui
        .painter()
        .layout_job(wrapped(text, 13.5, Color32::PLACEHOLDER, width, 3));
    let top = rect.bottom() - (rect.height() * 0.05).clamp(16.0, 40.0) - body.size().y;
    if top - 40.0 < clear_from {
        return;
    }
    let x = rect.center().x;
    if !label.is_empty() {
        ui.painter().text(
            pos2(x, top - 6.0),
            egui::Align2::CENTER_BOTTOM,
            label,
            FontId::proportional(12.5),
            theme::text().gamma_multiply(alpha),
        );
    }
    ui.painter()
        .galley(pos2(x, top), body, theme::text_soft().gamma_multiply(alpha));
}

/// Compact debug overlay shown only when the user toggles `I` ("Stats for Nerds").
pub fn paint_stats_for_nerds(ui: &Ui, rect: Rect, state: &torrent::controller::LoadingSnapshot) {
    let box_rect = Rect::from_min_size(rect.left_top() + vec2(16.0, 16.0), vec2(320.0, 66.0));
    ui.painter()
        .rect_filled(box_rect, theme::RADIUS_SM, Color32::from_black_alpha(180));
    let text = format!(
        "Source: {}\nPeers: {} · Speed: {:.1} MB/s · Buffer: {:.0}%",
        if state.source_name.is_empty() {
            "—"
        } else {
            &state.source_name
        },
        state.peers,
        state.speed_mibps,
        state.buffer_pct,
    );
    ui.painter().text(
        box_rect.left_top() + vec2(10.0, 10.0),
        egui::Align2::LEFT_TOP,
        text,
        FontId::monospace(11.0),
        theme::text_soft(),
    );
}

/// Seconds into a start before the numbers behind the wait are shown.
const DETAILS_AFTER_SECS: f32 = 4.0;
/// Seconds with nobody connected before the wait says so.
const QUIET_AFTER_SECS: f32 = 8.0;

/// What a slow start is waiting for: who is sharing the video and how fast it
/// comes in. `speed` is in MiB a second. A direct link has no peers, so then
/// only its speed shows.
pub(super) fn swarm_line(elapsed: f32, peers: usize, speed: f64) -> Option<String> {
    if elapsed < DETAILS_AFTER_SECS {
        return None;
    }
    let rate = if speed >= 1.0 {
        Some(format!("{speed:.1} MB/s"))
    } else if speed >= 0.01 {
        Some(format!("{:.0} KB/s", speed * 1024.0))
    } else {
        None
    };
    let sharing = match peers {
        0 => None,
        1 => Some("1 person sharing".to_owned()),
        n => Some(tf(format!("{n} people sharing"))),
    };
    match (sharing, rate) {
        (Some(sharing), Some(rate)) => Some(format!("{sharing}  ·  {rate}")),
        (Some(sharing), None) => Some(tf(format!("{sharing}  ·  waiting for them to send"))),
        (None, Some(rate)) => Some(rate),
        (None, None) => (elapsed >= QUIET_AFTER_SECS)
            .then(|| t("Looking for people sharing it. This can take a minute.").to_owned()),
    }
}

/// A wait of `secs` in words, rounded so it doesn't flicker; `None` when it is
/// all but over.
pub(super) fn wait_words(secs: u32) -> Option<String> {
    match secs {
        0..=4 => None,
        5..=55 => Some(tf(format!("about {} seconds", secs.div_ceil(5) * 5))),
        56..=90 => Some("about a minute".to_owned()),
        _ => Some(tf(format!("about {} minutes", secs.div_ceil(60)))),
    }
}

/// How long the loading screen shows only the title and details before a
/// plain-language status line joins them.
const STATUS_AFTER_SECS: f32 = 1.5;
/// The bar creeps toward this while nothing new is known, so it never looks stuck.
const CREEP_CAP: f32 = 0.9;
/// Share of the remaining way to [`CREEP_CAP`] the bar creeps per second.
const CREEP_RATE: f32 = 0.035;

/// `text` centred in up to `rows` lines of `width`, the last cut with `…`.
fn wrapped(
    text: &str,
    size: f32,
    color: Color32,
    width: f32,
    rows: usize,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::single_section(
        text.to_owned(),
        egui::TextFormat::simple(FontId::proportional(size), color),
    );
    job.wrap = egui::text::TextWrapping {
        max_rows: rows,
        break_anywhere: false,
        ..egui::text::TextWrapping::truncate_at_width(width)
    };
    job.halign = egui::Align::Center;
    job
}

/// The backdrop's scale and horizontal offset (as a fraction of the width) after
/// `secs`: a slow push-in that eases out, never reversing, with a drift that stays
/// inside the zoomed margin so no edge ever shows.
fn ken_burns(secs: f32) -> (f32, f32) {
    let settle = 1.0 - (-secs.max(0.0) / 12.0).exp();
    (0.06f32.mul_add(settle, 1.0), 0.012 * settle)
}

/// Moves the bar toward `target` without ever going backwards, even when the
/// backend's estimate drops (a race candidate falling out, a new phase).
/// Between updates it creeps on slowly, so a quiet moment never looks stuck.
fn ease_progress(shown: f32, target: f32, dt: f32) -> f32 {
    let target = target.clamp(0.0, 1.0).max(shown);
    let eased = (target - shown).mul_add((dt * 6.0).min(1.0), shown);
    let creep = (CREEP_CAP - shown).max(0.0).mul_add(CREEP_RATE * dt, shown);
    eased.max(creep).min(1.0)
}

#[cfg(test)]
mod tests {
    use super::{
        CREEP_CAP, LOGO_WITHIN_SECS, Mark, backdrop_of, choose_mark, ease_progress, ken_burns,
        swarm_line, wait_words,
    };
    use torrent::library::Title;
    use torrent::metadata::{EpisodeMeta, Metadata};

    #[test]
    fn the_title_never_changes_lettering_once_shown() {
        // The logo is there in time: it shows, and stays even if its image is
        // dropped and has to load again.
        assert_eq!(choose_mark(None, true, 0.0), Some(Mark::Logo));
        assert_eq!(choose_mark(Some(Mark::Logo), false, 5.0), Some(Mark::Logo));
        // Still loading: nothing yet, rather than a name that would be replaced.
        assert_eq!(choose_mark(None, false, 0.1), None);
        // Too late: the name shows, and a logo that turns up doesn't replace it.
        let late = choose_mark(None, false, LOGO_WITHIN_SECS);
        assert_eq!(late, Some(Mark::Name));
        assert_eq!(choose_mark(late, true, 3.0), Some(Mark::Name));
    }

    #[test]
    fn the_video_before_never_ends_the_loading_screen() {
        let snap = torrent::controller::Snapshot::default();
        let opened = std::time::Instant::now();
        let mut player = torrent::player::PlayerState {
            shown: true,
            opened_at: Some(opened),
            ..Default::default()
        };
        std::thread::sleep(std::time::Duration::from_millis(2));
        let mut launch = super::Launch::new(&Title::default(), "movie", &snap);
        assert!(!launch.follow(&player), "that is the one still playing");
        assert!(!launch.shown());
        player.opened_at = Some(std::time::Instant::now());
        player.shown = false;
        assert!(!launch.follow(&player), "opened, but no picture yet");
        player.shown = true;
        assert!(launch.follow(&player) && launch.shown());
        assert!(!launch.follow(&player), "told once");
    }

    #[test]
    fn a_slow_start_says_what_it_waits_for() {
        let line = |elapsed, peers, speed| swarm_line(elapsed, peers, speed).unwrap_or_default();
        assert_eq!(line(1.0, 9, 5.0), "", "a quick start stays calm");
        assert_eq!(line(5.0, 3, 1.25), "3 people sharing  ·  1.2 MB/s");
        assert_eq!(line(5.0, 1, 0.25), "1 person sharing  ·  256 KB/s");
        assert_eq!(
            line(5.0, 2, 0.0),
            "2 people sharing  ·  waiting for them to send"
        );
        assert_eq!(line(5.0, 0, 4.0), "4.0 MB/s", "a direct link has no peers");
        assert_eq!(line(5.0, 0, 0.0), "");
        assert!(line(9.0, 0, 0.0).starts_with("Looking for people"));
    }

    #[test]
    fn a_wait_is_said_in_round_words() {
        let words = |secs| wait_words(secs).unwrap_or_default();
        assert_eq!(words(3), "");
        assert_eq!(words(11), "about 15 seconds");
        assert_eq!(words(55), "about 55 seconds");
        assert_eq!(words(70), "about a minute");
        assert_eq!(words(91), "about 2 minutes");
    }

    #[test]
    fn the_backdrop_wins_over_a_still_and_a_poster() {
        let with = |backdrop: Option<&str>, still: Option<&str>| Title {
            metadata: Some(Metadata {
                poster_url: Some("poster".into()),
                backdrop_url: backdrop.map(str::to_owned),
                episodes: vec![EpisodeMeta {
                    season: 1,
                    episode: 2,
                    still_url: still.map(str::to_owned),
                    ..EpisodeMeta::default()
                }],
                ..Metadata::default()
            }),
            ..Title::default()
        };
        let pick = |title: &Title| backdrop_of(title, "1:2").0.unwrap_or_default();
        assert_eq!(pick(&with(Some("wide"), Some("still"))), "wide");
        assert_eq!(pick(&with(None, Some("still"))), "still");
        assert_eq!(pick(&with(None, None)), "poster");
    }

    #[test]
    fn launch_progress_never_goes_backwards() {
        let mut shown = 0.0;
        for target in [0.3, 0.6, 0.2, 0.0, 0.7, 1.0] {
            let next = ease_progress(shown, target, 0.016);
            assert!(next >= shown, "{next} < {shown}");
            shown = next;
        }
        assert!(shown <= 1.0);

        // With nothing new to show, it still moves, but never past the cap.
        let still = ease_progress(0.3, 0.3, 0.1);
        assert!(still > 0.3);
        let mut shown = 0.3;
        for _ in 0..100_000 {
            shown = ease_progress(shown, 0.3, 0.1);
        }
        assert!(shown <= CREEP_CAP + f32::EPSILON);
    }

    #[test]
    fn ken_burns_drift_stays_inside_the_zoom() {
        for secs in [0.0, 1.0, 5.0, 30.0, 600.0] {
            let (zoom, drift) = ken_burns(secs);
            assert!((1.0..=1.06).contains(&zoom));
            assert!(drift.abs() <= (zoom - 1.0) / 2.0 + f32::EPSILON);
        }
        assert!(ken_burns(10.0).0 > ken_burns(1.0).0);
    }
}
