//! Chapters, the next-episode countdown and the skip-intro prompt.

use super::{
    ACCENT, Align2, Color32, FontId, Icon, PlayerAction, Rect, Remote, Sense, Status, Stroke, Ui,
    access, egui, icons, pos2, theme, vec2,
};
use crate::ui::i18n::{t, tf};

/// Chapter start times and titles, if the file has chapters.
pub(super) fn chapters(state: &torrent::player::PlayerState) -> Vec<(f64, String)> {
    state
        .chapters
        .iter()
        .map(|c| (c.start, c.title.clone()))
        .collect()
}

/// Seconds before the end the "Next episode" button appears when the file has no
/// credits chapter.
pub(super) const CREDITS_FALLBACK_SECS: f64 = 45.0;

/// Where the end credits start: the credits chapter the core found, else a fixed
/// time before the end. `None` while the length is unknown.
pub(super) fn credits_start(marks: torrent::player::Marks, duration: f64) -> Option<f64> {
    if duration <= 0.0 {
        return None;
    }
    let fallback = if duration > 600.0 {
        CREDITS_FALLBACK_SECS
    } else {
        15.0
    };
    Some(marks.credits.unwrap_or(duration - fallback))
}

/// What the Next episode card needs to know about the video.
#[derive(Clone, Copy)]
pub(super) struct NextPrompt {
    pub(super) marks: torrent::player::Marks,
    /// Seconds to count down from once the credits start; 0 for none.
    pub(super) countdown: u32,
}

/// Whole seconds left on a `secs`-second countdown that started with the
/// credits at `start`; `Some(0)` means it has run out. `None` when there is no
/// countdown or the credits haven't started. It follows the position, so
/// pausing holds it.
pub(super) fn countdown_left(position: f64, start: f64, secs: u32) -> Option<u32> {
    if secs == 0 || position < start {
        return None;
    }
    let left = (f64::from(secs) - (position - start))
        .ceil()
        .clamp(0.0, f64::from(secs));
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to 0..=secs"
    )]
    Some(left as u32)
}

/// A "Next episode" button in the bottom-right corner during the end credits. With
/// a countdown it reads "Next episode in 8", fills as the seconds pass and plays
/// the episode when they run out; a click anywhere else on the video stops it.
/// Without one, the fill tracks how much of the credits has passed. It rides above
/// the control bar while that shows.
pub(super) fn next_episode_prompt(
    ui: &Ui,
    rect: Rect,
    prompt: NextPrompt,
    status: &Status,
    controls: f32,
    actions: &mut Vec<PlayerAction>,
) {
    let Some(start) = credits_start(prompt.marks, status.duration) else {
        return;
    };
    let showing = status.position >= start && status.position < status.duration - 0.5;
    // Set once the countdown is stopped or has played the episode; cleared when
    // the credits are left (seeking back, or the next video).
    let stopped_id = ui.scope_id().with("next-countdown-stopped");
    let mut stopped = showing && ui.ctx().data(|d| d.get_temp(stopped_id).unwrap_or(false));
    let shown = ui
        .ctx()
        .animate_bool_with_time(ui.scope_id().with("next-prompt"), showing, 0.24);
    if shown <= 0.0 {
        ui.ctx().data_mut(|d| d.insert_temp(stopped_id, false));
        return;
    }
    let seconds_left =
        countdown_left(status.position, start, prompt.countdown).filter(|_| !stopped);
    let label = seconds_left.map_or_else(
        || t("Next episode").to_owned(),
        |n| tf(format!("Next episode in {n}")),
    );
    let size = vec2(if seconds_left.is_some() { 236.0 } else { 196.0 }, 48.0);
    let lift = 96.0f32.mul_add(controls, 28.0);
    let min = pos2(
        rect.right() - size.x - 28.0,
        12.0f32.mul_add(1.0 - shown, rect.bottom() - size.y - lift),
    );
    let button = Rect::from_min_size(min, size);
    let response = ui
        .interact(button, ui.scope_id().with("next-episode"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(t("Play the next episode now"));
    let response = access::button(response, t("Play the next episode now"));
    let hover = ui
        .ctx()
        .animate_bool_with_time(response.id, response.hovered(), theme::HOVER_SECS);
    let painter = ui.painter();
    painter.rect_filled(
        button,
        theme::RADIUS_MD,
        theme::OVER_VIDEO.gamma_multiply(0.92 * shown),
    );
    let span = if seconds_left.is_some() {
        f64::from(prompt.countdown)
    } else {
        status.duration - start
    };
    #[expect(clippy::cast_possible_truncation, reason = "a 0..=1 fraction")]
    let progress = ((status.position - start) / span.max(1.0)).clamp(0.0, 1.0) as f32;
    let fill = Rect::from_min_max(
        button.min,
        pos2(
            button.width().mul_add(progress, button.left()),
            button.bottom(),
        ),
    );
    painter.rect_filled(
        fill,
        theme::RADIUS_MD,
        ACCENT.gamma_multiply(0.25f32.mul_add(hover, 0.45) * shown),
    );
    painter.rect_stroke(
        button,
        theme::RADIUS_MD,
        Stroke::new(1.0, Color32::WHITE.gamma_multiply(0.25 * shown)),
        egui::StrokeKind::Inside,
    );
    painter.text(
        pos2(button.left() + 26.0, button.center().y),
        Align2::CENTER_CENTER,
        icons::icon(Icon::SkipForward),
        FontId::proportional(18.0),
        Color32::WHITE.gamma_multiply(shown),
    );
    painter.text(
        pos2(button.left() + 46.0, button.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(16.0),
        Color32::WHITE.gamma_multiply(shown),
    );
    let clicked_elsewhere = ui.input(|i| {
        i.pointer.primary_clicked() && i.pointer.interact_pos().is_some_and(|p| rect.contains(p))
    }) && !response.hovered();
    if showing && (response.clicked() || seconds_left == Some(0)) {
        actions.push(PlayerAction::NextEpisode);
        stopped = true;
    } else if seconds_left.is_some() && clicked_elsewhere {
        stopped = true;
    }
    ui.ctx().data_mut(|d| d.insert_temp(stopped_id, stopped));
}

/// A "Skip intro" button in the bottom-right corner during the opening, which jumps
/// to its end. It rides above the control bar while that shows.
/// Where S jumps to: the end of the recap or opening playing now.
pub(super) fn skip_target(marks: torrent::player::Marks, position: f64) -> Option<f64> {
    [marks.recap, marks.intro]
        .into_iter()
        .flatten()
        .find(|(start, end)| position >= *start && position < end - 1.0)
        .map(|(_, end)| end)
}

/// A "Skip intro" or "Skip recap" button while that part plays.
/// How far into a recap or intro playback may be for it to be skipped by
/// itself: starting in the middle of one (resuming, seeking back) leaves the
/// Skip button instead.
pub(super) const AUTO_SKIP_WINDOW: f64 = 2.0;

/// Where to jump when skipping automatically: the end of the recap or intro
/// that playback has just entered.
pub(super) fn auto_skip_target(marks: torrent::player::Marks, position: f64) -> Option<f64> {
    [marks.recap, marks.intro]
        .into_iter()
        .flatten()
        .find(|(start, end)| {
            position >= *start && position < start + AUTO_SKIP_WINDOW && position < end - 1.0
        })
        .map(|(_, end)| end)
}

pub(super) fn skip_prompt(
    ui: &Ui,
    rect: Rect,
    mpv: &Remote,
    range: Option<(f64, f64)>,
    label: &str,
    tip: &str,
    status: &Status,
    controls: f32,
) {
    let Some((start, end)) = range else {
        return;
    };
    let showing = status.position >= start && status.position < end - 1.0;
    let t = ui
        .ctx()
        .animate_bool_with_time(ui.scope_id().with((label, "prompt")), showing, 0.24);
    if t <= 0.0 {
        return;
    }
    let size = vec2(156.0, 48.0);
    let lift = 96.0f32.mul_add(controls, 28.0);
    let min = pos2(
        rect.right() - size.x - 28.0,
        12.0f32.mul_add(1.0 - t, rect.bottom() - size.y - lift),
    );
    let button = Rect::from_min_size(min, size);
    let response = ui
        .interact(button, ui.scope_id().with((label, "skip")), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tip);
    let response = access::button(response, label);
    let hover = ui
        .ctx()
        .animate_bool_with_time(response.id, response.hovered(), theme::HOVER_SECS);
    let painter = ui.painter();
    painter.rect_filled(
        button,
        theme::RADIUS_MD,
        theme::OVER_VIDEO.gamma_multiply((0.08f32.mul_add(hover, 0.92)) * t),
    );
    painter.rect_stroke(
        button,
        theme::RADIUS_MD,
        Stroke::new(
            1.0,
            Color32::WHITE.gamma_multiply(0.25f32.mul_add(hover, 0.25) * t),
        ),
        egui::StrokeKind::Inside,
    );
    painter.text(
        pos2(button.left() + 26.0, button.center().y),
        Align2::CENTER_CENTER,
        icons::icon(Icon::SkipForward),
        FontId::proportional(18.0),
        Color32::WHITE.gamma_multiply(t),
    );
    painter.text(
        pos2(button.left() + 46.0, button.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(16.0),
        Color32::WHITE.gamma_multiply(t),
    );
    if showing && response.clicked() {
        mpv.command("seek", &[&format!("{end:.3}"), "absolute"]);
    }
}
