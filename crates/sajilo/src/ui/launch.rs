//! The screen shown the moment something is asked to play, before its video
//! exists: the title over its backdrop, with what it's about and who is in it
//! to read while it starts. The player takes its place once it starts.

use std::time::Instant;

use eframe::egui::{self, Color32, FontId, Rect, RichText, Sense, Ui, pos2, vec2};
use torrent::controller::{LoadingPhase, Snapshot};
use torrent::library::Title;

use super::icons::{self, Icon};
use super::theme::{self, ACCENT};

/// A video being started.
pub struct Launch {
    pub title_id: String,
    pub video_key: String,
    pub name: String,
    /// `S05E07 · Hitting Home` for an episode, the year for a film.
    pub detail: String,
    backdrop: Option<String>,
    backdrop_aspect: f32,
    since: Instant,
    /// Smoothed progress value in `0.0..=1.0`.
    lerped_progress: f32,
    /// When `LoadingPhase::Ready` was first observed, for the 200ms fade-out.
    ready_at: Option<Instant>,
    /// The last error when this started, so only a new one counts.
    error_before: Option<String>,
    about: About,
}

/// What the loading screen shows to read while the video starts: all of it
/// known before the first byte arrives.
#[derive(Default)]
struct About {
    /// Rating, length, and where it resumes: `★ 8.4 · 52 min · Resuming at 23:14`.
    facts: String,
    /// The episode's synopsis, else the title's.
    overview: String,
    /// `With A, B and C`.
    cast: String,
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
        let mut facts = Vec::new();
        if let Some(rating) = meta.and_then(|m| m.rating).filter(|r| *r > 0.0) {
            facts.push(format!("★ {rating:.1}"));
        }
        if let Some(minutes) = episode.and_then(|e| e.runtime).filter(|m| *m > 0) {
            facts.push(format!("{minutes} min"));
        }
        let resume = snap
            .titles
            .iter()
            .find(|t| t.id == title.id)
            .and_then(|t| t.up_next.as_ref())
            .filter(|n| n.key == video_key && n.resume && n.position_secs >= 15.0);
        if let Some(next) = resume {
            facts.push(format!(
                "Resuming at {}",
                theme::format_time(next.position_secs)
            ));
        }
        let overview = episode
            .map(|e| e.overview.trim())
            .filter(|o| !o.is_empty())
            .or_else(|| meta.map(|m| m.overview.trim()))
            .unwrap_or_default()
            .to_owned();
        let names: Vec<&str> = meta
            .map(|m| m.cast.iter().take(3).map(|c| c.name.as_str()).collect())
            .unwrap_or_default();
        let cast = match names.as_slice() {
            [] => String::new(),
            [one] => format!("With {one}"),
            [rest @ .., last] => format!("With {} and {last}", rest.join(", ")),
        };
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
                    format!("Previously on S{:02}E{:02}", prev.season, prev.episode)
                } else {
                    format!(
                        "Previously on S{:02}E{:02} · {}",
                        prev.season, prev.episode, prev.name
                    )
                };
                Some((label, ov.to_owned()))
            })
        } else {
            None
        };
        Self {
            facts: facts.join("  ·  "),
            overview,
            cast,
            previously,
        }
    }

    /// Keeps what is known, taking anything newer that has more to say.
    fn merge(&mut self, newer: Self) {
        for (old, new) in [
            (&mut self.facts, newer.facts),
            (&mut self.overview, newer.overview),
            (&mut self.cast, newer.cast),
        ] {
            if !new.is_empty() {
                *old = new;
            }
        }
    }
}

impl Launch {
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
        let episode_still = torrent::library::parse_episode_key(video_key).and_then(|(s, e)| {
            meta.and_then(|m| {
                m.episodes
                    .iter()
                    .find(|ep| ep.season == s && ep.episode == e)
                    .and_then(|ep| ep.still_url.clone())
            })
        });
        // A wide still or backdrop when there is one, else the 2:3 poster.
        let (backdrop, backdrop_aspect) = episode_still
            .or_else(|| meta.and_then(|m| m.backdrop_url.clone()))
            .map_or_else(
                || (meta.and_then(|m| m.poster_url.clone()), 2.0 / 3.0),
                |wide| (Some(wide), 16.0 / 9.0),
            );
        Self {
            title_id: title.id.clone(),
            video_key: video_key.to_owned(),
            name: title.name.clone(),
            detail,
            backdrop,
            backdrop_aspect,
            since: Instant::now(),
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
        let episode_still = torrent::library::parse_episode_key(video_key).and_then(|(s, e)| {
            meta.and_then(|m| {
                m.episodes
                    .iter()
                    .find(|ep| ep.season == s && ep.episode == e)
                    .and_then(|ep| ep.still_url.clone())
            })
        });
        if let Some(still) = episode_still {
            self.backdrop = Some(still);
            self.backdrop_aspect = 16.0 / 9.0;
        } else if let Some(bd) = meta.and_then(|m| m.backdrop_url.clone()) {
            self.backdrop = Some(bd);
            self.backdrop_aspect = 16.0 / 9.0;
        } else if self.backdrop.is_none() {
            self.backdrop = meta.and_then(|m| m.poster_url.clone());
            self.backdrop_aspect = 2.0 / 3.0;
        }
    }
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

/// Renders the Netflix-style loading overlay strictly inside `video_rect` using
/// proportion-based layout.
pub fn show_in_video_rect(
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

    let is_ready = video_fresh_frame
        && state.map_or_else(
            || snap.now_playing.is_some() || snap.now_playing_direct.is_some(),
            |s| matches!(s.phase, LoadingPhase::Ready),
        );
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
    let (ambient_top, ambient_bottom) = theme::title_colors(&launch.name);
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
            ui.painter().rect_filled(
                rect,
                0,
                Color32::from_rgba_unmultiplied(0x0E, 0x10, 0x14, 208),
            );
        } else {
            // 16:9 still/fanart with a Ken Burns push-in and drift + ~72% #0E1014 scrim.
            let (zoom, drift) = ken_burns(elapsed_all);
            let bg_rect = Rect::from_center_size(
                rect.center() + vec2(rect.width() * drift, 0.0),
                rect.size() * zoom,
            );
            theme::paint_cover(&ui, url, bg_rect, launch.backdrop_aspect, 0);
            ui.painter().rect_filled(
                rect,
                0,
                Color32::from_rgba_unmultiplied(0x0E, 0x10, 0x14, 184),
            );
        }
    } else {
        ui.painter().rect_filled(
            rect,
            0,
            Color32::from_rgba_unmultiplied(0x0E, 0x10, 0x14, 196),
        );
    }

    // Dimmed (~35% opacity), non-interactive bottom playback controls placeholder
    // so frame 1 has zero layout jump.
    paint_dimmed_controls_placeholder(&ui, rect, fade);

    // Smoothly lerp progress toward the backend target.
    let elapsed = state.map_or_else(|| launch.since.elapsed().as_secs_f32(), |s| s.elapsed_secs);
    let target_progress =
        state.map_or_else(|| elapsed.mul_add(0.25, 0.25).min(0.92), |s| s.progress);
    let dt = ui.input(|i| i.stable_dt).clamp(0.001, 0.05);
    launch.lerped_progress = ease_progress(launch.lerped_progress, target_progress, dt);

    // Centered stack at (50% width, 46% height) of video_rect.
    let stack_w = (rect.width() * 0.45).clamp(220.0, 560.0);
    let max_title_h = rect.height() * 0.14;
    let title_size = (rect.height() * 0.052).clamp(18.0, 34.0).min(max_title_h);
    let center = pos2(
        rect.width().mul_add(0.5, rect.left()),
        rect.height().mul_add(0.46, rect.top()),
    );
    let stack_rect = Rect::from_center_size(center, vec2(stack_w, rect.height() * 0.56));
    let mut stack = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(stack_rect)
            .layout(egui::Layout::top_down(egui::Align::Center)),
    );

    let mut outcome = Outcome::Wait;
    stack.vertical_centered(|ui| {
        ui.add(
            egui::Label::new(
                RichText::new(&launch.name)
                    .size(title_size)
                    .strong()
                    .color(theme::text()),
            )
            .wrap(),
        );
        if !launch.detail.is_empty() {
            ui.add_space(4.0);
            ui.label(
                RichText::new(&launch.detail)
                    .size((rect.height() * 0.025).clamp(12.5, 16.0))
                    .color(theme::text_soft()),
            );
        }
        // Something to read while it starts, in a gentle cascade.
        let about = &launch.about;
        let shown = |step: f32| (0.12f32.mul_add(-step, elapsed_all) / 0.24).clamp(0.0, 1.0);
        if !about.facts.is_empty() {
            ui.add_space(6.0);
            ui.label(
                RichText::new(&about.facts)
                    .size(12.5)
                    .color(theme::muted().gamma_multiply(shown(1.0))),
            );
        }
        if !about.overview.is_empty() && rect.height() >= 360.0 {
            ui.add_space(12.0);
            let rows = if rect.height() >= 520.0 { 3 } else { 2 };
            ui.label(wrapped(
                &about.overview,
                13.5,
                theme::text_soft().gamma_multiply(shown(2.0)),
                stack_w,
                rows,
            ));
        }
        if !about.cast.is_empty() && rect.height() >= 420.0 {
            ui.add_space(6.0);
            ui.label(wrapped(
                &about.cast,
                12.5,
                theme::muted().gamma_multiply(shown(3.0)),
                stack_w,
                1,
            ));
        }
        if let Some((prev_label, prev_overview)) = &about.previously
            && rect.height() >= 460.0
        {
            ui.add_space(10.0);
            ui.label(
                RichText::new(prev_label)
                    .size(12.0)
                    .strong()
                    .color(ACCENT.gamma_multiply(shown(3.0))),
            );
            ui.add_space(2.0);
            ui.label(wrapped(
                prev_overview,
                12.0,
                theme::muted().gamma_multiply(shown(3.0)),
                stack_w,
                2,
            ));
        }

        ui.add_space((rect.height() * 0.032).clamp(12.0, 22.0));

        // Thin crimson determinate progress bar (width = 35% of video_rect.width).
        let bar_w = (rect.width() * 0.35).clamp(160.0, 440.0);
        let (bar_rect, _) = ui.allocate_exact_size(vec2(bar_w, 4.0), Sense::hover());
        ui.painter().rect_filled(bar_rect, 2, theme::border());
        let fill_w = (bar_rect.width() * launch.lerped_progress.clamp(0.0, 1.0)).max(0.0);
        if fill_w > 0.0 {
            let fill_rect = Rect::from_min_size(bar_rect.min, vec2(fill_w, bar_rect.height()));
            ui.painter().rect_filled(fill_rect, 2, ACCENT);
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

        if let Some(err) = failed_msg {
            ui.add_space(14.0);
            ui.label(RichText::new(err).size(13.0).color(theme::error()));
            ui.add_space(12.0);
            let retry = icons::with_label(Icon::RotateCw, "Retry");
            let another = icons::with_label(Icon::ListVideo, "Try another version");
            let width = 150.0f32.mul_add(2.0, 10.0);
            ui.allocate_ui_with_layout(
                vec2(width, 36.0),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    if theme::Btn::new(&retry, theme::Kind::Primary)
                        .size(theme::Size::Medium)
                        .min_width(150.0)
                        .show(ui)
                        .clicked()
                    {
                        outcome = Outcome::Retry;
                    }
                    if theme::Btn::new(&another, theme::Kind::Secondary)
                        .size(theme::Size::Medium)
                        .min_width(150.0)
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
                Some((LoadingPhase::SwitchingSource, _)) => "Switching to a faster source…",
                Some((LoadingPhase::StartingDecoder, _)) => "Starting…",
                Some((LoadingPhase::Buffering, p)) if p >= 0.60 => "Almost ready…",
                Some((LoadingPhase::RacingSources, _)) => "Finding the best version…",
                Some(_) => "Getting it ready…",
                None => "Opening…",
            };
            ui.add_space(12.0);
            ui.label(
                RichText::new(status_copy)
                    .size(13.0)
                    .color(theme::muted().gamma_multiply(text_alpha)),
            );
            if state.is_some_and(|s| s.show_switch_button) {
                ui.add_space(12.0);
                if theme::pill(
                    ui,
                    &icons::with_label(Icon::ListVideo, "Try Another Stream"),
                    false,
                )
                .clicked()
                {
                    outcome = Outcome::ChooseStream;
                }
            }
        }
    });

    if stats_for_nerds && let Some(s) = state {
        paint_stats_for_nerds(&ui, rect, s);
    }

    outcome
}

fn paint_dimmed_controls_placeholder(ui: &Ui, rect: Rect, fade: f32) {
    let alpha = 0.35 * fade;
    let bar_y = rect.bottom() - 56.0;
    let track = Rect::from_min_max(
        pos2(rect.left() + 20.0, bar_y),
        pos2(rect.right() - 20.0, bar_y + 4.0),
    );
    ui.painter()
        .rect_filled(track, 2, Color32::WHITE.gamma_multiply(0.18 * alpha));
    let btn_y = rect.bottom() - 28.0;
    for i in 0..3 {
        let cx = (i as f32).mul_add(34.0, rect.left() + 34.0);
        ui.painter().circle_filled(
            pos2(cx, btn_y),
            8.0,
            Color32::WHITE.gamma_multiply(0.25 * alpha),
        );
    }
    let pill = Rect::from_min_size(pos2(rect.right() - 180.0, btn_y - 12.0), vec2(160.0, 24.0));
    ui.painter()
        .rect_filled(pill, 12, Color32::WHITE.gamma_multiply(0.15 * alpha));
}

/// Compact debug overlay shown only when the user toggles `I` ("Stats for Nerds").
pub fn paint_stats_for_nerds(ui: &Ui, rect: Rect, state: &torrent::controller::LoadingSnapshot) {
    let box_rect = Rect::from_min_size(rect.left_top() + vec2(16.0, 16.0), vec2(320.0, 66.0));
    ui.painter()
        .rect_filled(box_rect, 8, Color32::from_black_alpha(180));
    let text = format!(
        "Source: {}\nPeers: {} · Speed: {:.1} Mbps · Buffer: {:.0}%",
        if state.source_name.is_empty() {
            "—"
        } else {
            &state.source_name
        },
        state.peers,
        state.speed_mbps,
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
    use super::{CREEP_CAP, ease_progress, ken_burns};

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
