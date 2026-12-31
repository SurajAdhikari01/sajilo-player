//! When the mouse is at rest over the video, so its controls stay out of sight.

use eframe::egui::{self, Rect, Ui, Vec2};

/// Seconds without mouse movement before the controls hide.
const HIDE_AFTER_SECS: f64 = 2.5;

/// Whether the mouse has been still over the video (but not on its control bar) for
/// `HIDE_AFTER_SECS`.
pub(super) fn pointer_resting(ui: &Ui, rect: Rect) -> bool {
    let id = ui.scope_id().with("pointer-last-moved");
    let (now, moved) = ui.input(|i| {
        (
            i.time,
            i.pointer.delta() != Vec2::ZERO || i.pointer.any_down(),
        )
    });
    let last = if moved {
        ui.ctx().data_mut(|d| d.insert_temp(id, now));
        now
    } else {
        ui.ctx().data_mut(|d| *d.get_temp_mut_or(id, now))
    };
    let on_bar = ui
        .ctx()
        .pointer_hover_pos()
        .is_some_and(|p| p.y >= rect.bottom() - 96.0);
    let idle = now - last;
    if idle < HIDE_AFTER_SECS {
        #[expect(clippy::cast_possible_truncation, reason = "a few seconds")]
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs_f32(
                (HIDE_AFTER_SECS - idle) as f32,
            ));
    }
    !on_bar && idle >= HIDE_AFTER_SECS
}

/// How far the mouse moves, in points, before the controls come back.
const STIR: f32 = 6.0;

/// Whether the mouse is where it was when the video landed in or out of full
/// screen. The click that sent it there would else bring the controls' dark
/// shades back for a moment.
pub(super) fn still_since_landing(ctx: &egui::Context, moving: bool) -> bool {
    let id = egui::Id::NULL.with("player-landed-pointer");
    let at = ctx.pointer_latest_pos();
    if moving {
        ctx.data_mut(|d| d.insert_temp(id, at));
        return true;
    }
    let Some(landed) = ctx.data(|d| d.get_temp::<Option<egui::Pos2>>(id)) else {
        return false;
    };
    let still = match (landed, at) {
        (Some(then), Some(now)) => then.distance(now) < STIR,
        (then, now) => then == now,
    };
    if !still {
        ctx.data_mut(|d| d.remove_temp::<Option<egui::Pos2>>(id));
    }
    still
}

#[cfg(test)]
mod tests {
    use eframe::egui::pos2;

    use super::*;

    #[test]
    fn the_controls_stay_away_until_the_mouse_moves_after_landing() {
        let ctx = egui::Context::default();
        let frame = |x: f32, moving: bool| {
            let mut still = false;
            let input = egui::RawInput {
                events: vec![egui::Event::PointerMoved(pos2(x, 50.0))],
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                still = still_since_landing(ui.ctx(), moving);
            });
            output.textures_delta.clear();
            still
        };
        assert!(!frame(100.0, false), "nothing has moved yet");
        assert!(frame(100.0, true));
        assert!(frame(102.0, false), "a click's jitter is not a move");
        assert!(!frame(140.0, false));
        assert!(!frame(100.0, false), "and it is over once it moved");
    }
}
