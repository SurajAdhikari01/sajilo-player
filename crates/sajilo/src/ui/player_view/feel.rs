//! How the player answers: a short note for every key, a hold for double
//! speed, steps that grow while an arrow is held, and the way back from a jump.

use super::{
    Align2, Color32, FontId, Icon, Rect, Remote, SKIP_SECS, Status, Ui, alpha, egui, format_speed,
    icons, pos2, theme, vec2,
};
use crate::ui::i18n::{t, tf};
use torrent::player::PlayerState;

/// How long a note stays after the last key.
const NOTE_SECS: f64 = 1.4;
/// The way back is offered a little longer: it has to be read first.
const BACK_NOTE_SECS: f64 = 4.0;

/// What a note is about. Its text is read from the player when it is drawn, so
/// it always tells what really happened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Note {
    Volume,
    Speed,
    SubtitleDelay,
    Subtitles,
    /// The place before the last jump can be returned to.
    Back,
}

fn note_id() -> egui::Id {
    egui::Id::NULL.with("player-note")
}

/// Shows `note` over the video for a moment.
pub(super) fn tell(ctx: &egui::Context, note: Note) {
    let now = ctx.input(|i| i.time);
    ctx.data_mut(|d| d.insert_temp(note_id(), (note, now)));
    ctx.request_repaint();
}

/// The note's icon and words, or `None` when there is nothing to say.
fn note_text(note: Note, state: &PlayerState, back: Option<f64>) -> Option<(Icon, String)> {
    Some(match note {
        Note::Volume if state.muted || state.volume < 0.5 => (Icon::VolumeX, t("Muted").to_owned()),
        Note::Volume => (Icon::Volume2, format!("{:.0}%", state.volume)),
        Note::Speed => (Icon::Gauge, format_speed(state.speed)),
        Note::SubtitleDelay => (Icon::Captions, delay_text(state.sub_delay)),
        Note::Subtitles => (
            Icon::Captions,
            super::menus::showing_track(state, "sub", "sid").map_or_else(
                || t("Subtitles off").to_owned(),
                |name| tf(format!("Subtitles: {name}")),
            ),
        ),
        Note::Back => (
            Icon::Undo2,
            tf(format!("Back to {}  ·  U", theme::format_time(back?))),
        ),
    })
}

/// "Subtitles 0.3 s later".
fn delay_text(delay: f64) -> String {
    if delay.abs() < 0.05 {
        t("Subtitles on time").to_owned()
    } else {
        format!(
            "Subtitles {:.1} s {}",
            delay.abs(),
            if delay > 0.0 { "later" } else { "earlier" }
        )
    }
}

/// Draws the note, if one is up. Clicking the way back goes back.
pub(super) fn show_note(ui: &Ui, rect: Rect, mpv: &Remote, state: &PlayerState) {
    let Some((note, at)) = ui.ctx().data(|d| d.get_temp::<(Note, f64)>(note_id())) else {
        return;
    };
    let lasts = if note == Note::Back {
        BACK_NOTE_SECS
    } else {
        NOTE_SECS
    };
    let left = lasts - (ui.input(|i| i.time) - at);
    let back = jumps(ui.ctx()).back;
    let text = note_text(note, state, back).filter(|_| left > 0.0);
    let Some((icon, text)) = text else {
        ui.ctx().data_mut(|d| d.remove::<(Note, f64)>(note_id()));
        return;
    };
    ui.ctx().request_repaint();
    #[expect(clippy::cast_possible_truncation, reason = "a fraction")]
    let fade = (left / 0.25).clamp(0.0, 1.0) as f32;
    let white = Color32::WHITE.gamma_multiply(fade);
    let galley = ui
        .painter()
        .layout_no_wrap(text, FontId::proportional(15.0), white);
    let pill = Rect::from_center_size(
        pos2(rect.center().x, rect.top() + 72.0),
        vec2(galley.size().x + 62.0, 40.0),
    );
    let response = (note == Note::Back).then(|| {
        ui.interact(pill, note_id(), egui::Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
    });
    let shade = if response.as_ref().is_some_and(egui::Response::hovered) {
        235.0
    } else {
        195.0
    };
    let painter = ui.painter_at(rect);
    painter.rect_filled(pill, 20.0, Color32::from_black_alpha(alpha(shade * fade)));
    painter.text(
        pos2(pill.left() + 26.0, pill.center().y),
        Align2::CENTER_CENTER,
        icons::icon(icon),
        FontId::proportional(17.0),
        white,
    );
    painter.galley(
        pos2(pill.left() + 44.0, pill.center().y - galley.size().y / 2.0),
        galley,
        white,
    );
    if response.is_some_and(|r| r.clicked()) {
        undo_jump(ui.ctx(), mpv, state);
    }
}

/// Fewest seconds between skips while an arrow is held.
const HELD_EVERY: f64 = 0.2;

/// Seconds to skip at once after an arrow was held for `held` seconds: a tap
/// stays exact, a long hold crosses a film in well under a minute.
fn held_step(held: f64) -> f64 {
    match held {
        h if h < 1.0 => SKIP_SECS,
        h if h < 2.5 => 10.0,
        h if h < 5.0 => 20.0,
        _ => 40.0,
    }
}

/// An arrow key being held.
#[derive(Clone, Copy)]
struct Held {
    key: egui::Key,
    since: f64,
    last: f64,
}

/// How far `key` skips now; `None` while a held key waits for its next step.
pub(super) fn arrow_skip(
    ctx: &egui::Context,
    key: egui::Key,
    first: bool,
    now: f64,
) -> Option<f64> {
    let id = egui::Id::NULL.with("player-held-arrow");
    ctx.data_mut(|d| {
        let held = d.get_temp::<Held>(id).filter(|h| !first && h.key == key);
        let since = held.map_or(now, |h| h.since);
        if held.is_some_and(|h| now - h.last < HELD_EVERY) {
            return None;
        }
        d.insert_temp(
            id,
            Held {
                key,
                since,
                last: now,
            },
        );
        Some(held_step(now - since))
    })
}

/// A move of the position larger than this is a jump worth undoing.
const JUMP_SECS: f64 = 20.0;
/// Jumps this close together (dragging along the bar) count as one.
const ONE_JUMP_SECS: f64 = 4.0;

/// Remembers where the viewer was before the last jump.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Jumps {
    video: String,
    position: f64,
    seen: f64,
    jumped: f64,
    pub(super) back: Option<f64>,
}

impl Jumps {
    /// Takes in the position at `now`; true when a jump just began.
    fn observe(&mut self, video: &str, position: f64, speed: f64, now: f64) -> bool {
        if self.video != video {
            *self = Self {
                video: video.to_owned(),
                position,
                seen: now,
                ..Self::default()
            };
            return false;
        }
        let (from, seen) = (self.position, self.seen);
        self.position = position;
        self.seen = now;
        let played = (now - seen).max(0.0) * speed.max(1.0);
        let jumped = position - from > JUMP_SECS + played || from - position > JUMP_SECS;
        // Leaving the first seconds is the start of a video, not a jump.
        if !jumped || from < 10.0 {
            return false;
        }
        let begins = self.back.is_none() || now - self.jumped > ONE_JUMP_SECS;
        if begins {
            self.back = Some(from);
        }
        self.jumped = now;
        begins
    }

    /// Goes back; the place left becomes the next way back.
    const fn undo(&mut self, position: f64, now: f64) -> Option<f64> {
        let to = self.back.replace(position);
        if to.is_none() {
            self.back = None;
        }
        self.jumped = now;
        to
    }
}

fn jumps_id() -> egui::Id {
    egui::Id::NULL.with("player-jumps")
}

fn jumps(ctx: &egui::Context) -> Jumps {
    ctx.data(|d| d.get_temp(jumps_id())).unwrap_or_default()
}

/// Watches the position for jumps, whatever made them.
pub(super) fn watch_jumps(ctx: &egui::Context, state: &PlayerState) {
    let Some(video) = state.path.as_deref() else {
        return;
    };
    if !state.position_known || state.duration <= 0.0 {
        return;
    }
    let now = ctx.input(|i| i.time);
    let jumped = ctx.data_mut(|d| {
        d.get_temp_mut_or_default::<Jumps>(jumps_id()).observe(
            video,
            state.position,
            state.speed,
            now,
        )
    });
    if jumped {
        tell(ctx, Note::Back);
    }
}

/// Returns to the place before the last jump.
pub(super) fn undo_jump(ctx: &egui::Context, mpv: &Remote, state: &PlayerState) {
    let now = ctx.input(|i| i.time);
    let to = ctx.data_mut(|d| {
        d.get_temp_mut_or_default::<Jumps>(jumps_id())
            .undo(state.position, now)
    });
    if let Some(to) = to {
        mpv.command("seek", &[&format!("{to:.3}"), "absolute"]);
        tell(ctx, Note::Back);
    }
}

/// How long the mouse is held on the video before it plays at double speed.
const HOLD_SECS: f64 = 0.45;

/// Plays at double speed while the mouse is held on the video. True while it
/// does and when it ends, so letting go doesn't count as a click.
pub(super) fn hold_for_speed(
    ui: &Ui,
    response: &egui::Response,
    mpv: &Remote,
    status: &Status,
    allowed: bool,
) -> bool {
    let id = egui::Id::NULL.with("player-speed-held");
    let ctx = ui.ctx();
    let (now, down, since) = ui.input(|i| {
        (
            i.time,
            i.pointer.primary_down(),
            i.pointer.press_start_time(),
        )
    });
    if let Some(before) = ctx.data(|d| d.get_temp::<f64>(id)) {
        if down {
            tell(ctx, Note::Speed);
        } else {
            mpv.set_property("speed", before);
            ctx.data_mut(|d| d.remove::<f64>(id));
        }
        return true;
    }
    if !allowed || !down || status.paused || !response.is_pointer_button_down_on() {
        return false;
    }
    let held = since.map_or(0.0, |s| now - s);
    if held < HOLD_SECS {
        ctx.request_repaint_after(std::time::Duration::from_millis(60));
        return false;
    }
    ctx.data_mut(|d| d.insert_temp(id, status.speed));
    mpv.set_property("speed", 2.0);
    tell(ctx, Note::Speed);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_say_what_the_player_reports() {
        let state = PlayerState {
            volume: 65.0,
            speed: 1.5,
            sub_delay: -0.3,
            ..PlayerState::default()
        };
        let say = |note, state: &PlayerState| note_text(note, state, None).map(|n| n.1);
        assert_eq!(say(Note::Volume, &state).as_deref(), Some("65%"));
        assert_eq!(
            say(Note::SubtitleDelay, &state).as_deref(),
            Some("Subtitles 0.3 s earlier")
        );
        assert_eq!(
            say(Note::Subtitles, &state).as_deref(),
            Some("Subtitles off")
        );
        let muted = PlayerState {
            muted: true,
            ..state
        };
        assert_eq!(say(Note::Volume, &muted).as_deref(), Some("Muted"));
        assert_eq!(say(Note::Back, &muted), None);
        assert_eq!(
            note_text(Note::Back, &muted, Some(754.0)).map(|n| n.1),
            Some("Back to 12:34  ·  U".to_owned())
        );
    }

    #[test]
    fn a_held_arrow_speeds_up_and_a_tap_stays_exact() {
        let ctx = egui::Context::default();
        let key = egui::Key::ArrowRight;
        assert_eq!(arrow_skip(&ctx, key, true, 10.0), Some(SKIP_SECS));
        assert_eq!(arrow_skip(&ctx, key, false, 10.05), None);
        assert_eq!(arrow_skip(&ctx, key, false, 10.3), Some(SKIP_SECS));
        assert_eq!(arrow_skip(&ctx, key, false, 12.0), Some(10.0));
        assert_eq!(arrow_skip(&ctx, key, false, 16.0), Some(40.0));
        // Pressed again, or the other way: from the start.
        assert_eq!(arrow_skip(&ctx, key, true, 16.1), Some(SKIP_SECS));
        assert_eq!(
            arrow_skip(&ctx, egui::Key::ArrowLeft, false, 16.2),
            Some(SKIP_SECS)
        );
    }

    #[test]
    fn a_jump_can_be_undone_and_redone() {
        let mut jumps = Jumps::default();
        assert!(!jumps.observe("a", 0.0, 1.0, 0.0));
        // Resuming a video isn't a jump, nor is playing on while out of sight.
        assert!(!jumps.observe("a", 600.0, 1.0, 1.0));
        assert!(!jumps.observe("a", 900.0, 1.0, 301.0));
        assert!(!jumps.observe("a", 905.0, 1.0, 302.0));
        // Dragging along the bar is one jump.
        assert!(jumps.observe("a", 2000.0, 1.0, 303.0));
        assert!(!jumps.observe("a", 3000.0, 1.0, 304.0));
        assert_eq!(jumps.back, Some(905.0));
        assert_eq!(jumps.undo(3010.0, 310.0), Some(905.0));
        assert!(!jumps.observe("a", 905.0, 1.0, 310.5));
        assert_eq!(jumps.undo(906.0, 312.0), Some(3010.0));
        // Another video starts afresh.
        assert!(!jumps.observe("b", 50.0, 1.0, 313.0));
        assert_eq!(jumps.back, None);
        assert_eq!(jumps.undo(50.0, 314.0), None);
        assert_eq!(jumps.back, None);
    }
}
