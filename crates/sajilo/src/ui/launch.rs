//! The screen shown the moment something is asked to play, before its video
//! exists: the title over its backdrop and what is happening (finding a
//! stream, connecting to peers). The player takes its place once it starts.

use std::time::Instant;

use eframe::egui::{self, Color32, FontId, Rect, RichText, Sense, Ui, pos2, vec2};
use torrent::controller::{LoadingPhase, Snapshot};
use torrent::library::Title;

use super::icons::{self, Icon};
use super::theme::{self, ACCENT, ERROR, MUTED, TEXT, TEXT_SOFT};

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
}

impl Launch {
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
        }
    }

    /// Updates metadata (e.g. richer still/backdrop or episode name) without
    /// resetting `since` or `lerped_progress`.
    pub fn enrich(&mut self, title: &Title, video_key: &str) {
        if self.title_id != title.id {
            return;
        }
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
    let stack_rect = Rect::from_center_size(center, vec2(stack_w, rect.height() * 0.42));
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
                    .color(TEXT),
            )
            .wrap(),
        );
        if !launch.detail.is_empty() {
            ui.add_space(4.0);
            ui.label(
                RichText::new(&launch.detail)
                    .size((rect.height() * 0.025).clamp(12.5, 16.0))
                    .color(TEXT_SOFT),
            );
        }

        ui.add_space((rect.height() * 0.032).clamp(12.0, 22.0));

        // Thin crimson determinate progress bar (width = 35% of video_rect.width).
        let bar_w = (rect.width() * 0.35).clamp(160.0, 440.0);
        let (bar_rect, _) = ui.allocate_exact_size(vec2(bar_w, 4.0), Sense::hover());
        ui.painter()
            .rect_filled(bar_rect, 2, Color32::from_rgb(0x25, 0x2B, 0x37));
        let fill_w = (bar_rect.width() * launch.lerped_progress.clamp(0.0, 1.0)).max(0.0);
        if fill_w > 0.0 {
            let fill_rect = Rect::from_min_size(bar_rect.min, vec2(fill_w, bar_rect.height()));
            ui.painter().rect_filled(fill_rect, 2, ACCENT);
        }

        // Progressive disclosure:
        // 0.0s - 3.5s: no status text.
        // >= 3.5s: fade in a single calm human-language line below the bar.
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
            ui.label(RichText::new(err).size(13.0).color(ERROR));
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
        } else if (elapsed >= 3.5 || (state.is_none() && elapsed >= 0.8)) && !is_ready {
            let threshold = if state.is_none() { 0.8 } else { 3.5 };
            let text_alpha = ((elapsed - threshold) / 0.35).clamp(0.0, 1.0);
            let status_copy = match state.map(|s| (&s.phase, s.progress)) {
                Some((LoadingPhase::SwitchingSource, _)) => "Trying a faster source…",
                Some((LoadingPhase::StartingDecoder, _)) => "Almost ready…",
                Some((LoadingPhase::Buffering, p)) if p >= 0.60 => "Almost ready…",
                Some(_) => "Preparing stream…",
                None => "Opening from library…",
            };
            ui.add_space(12.0);
            ui.label(
                RichText::new(status_copy)
                    .size(13.0)
                    .color(MUTED.gamma_multiply(text_alpha)),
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
        TEXT_SOFT,
    );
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
fn ease_progress(shown: f32, target: f32, dt: f32) -> f32 {
    let target = target.clamp(0.0, 1.0).max(shown);
    (target - shown).mul_add((dt * 6.0).min(1.0), shown)
}

#[cfg(test)]
mod tests {
    use super::{ease_progress, ken_burns};

    #[test]
    fn launch_progress_never_goes_backwards() {
        let mut shown = 0.0;
        for target in [0.3, 0.6, 0.2, 0.0, 0.7, 1.0] {
            let next = ease_progress(shown, target, 0.016);
            assert!(next >= shown, "{next} < {shown}");
            shown = next;
        }
        assert!(shown <= 1.0);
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
