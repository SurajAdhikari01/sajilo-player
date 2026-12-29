//! Keyboard shortcuts in the player and the shortcuts overlay.

use super::{
    ACCENT, Align2, Color32, FontId, Icon, Note, Rect, Remote, SKIP_SECS, Stroke, Ui, arrow_skip,
    egui, icon_button, note_skip, player_menu, pos2, seek_relative, tell, theme, toggle_pause,
    toggle_shortcuts, undo_jump, vec2,
};
use crate::ui::i18n::{t, tf};

/// Keyboard shortcuts while a video is playing. Returns true when F was pressed.
/// Result of handling player keyboard shortcuts for one frame.
#[derive(Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent one-frame key flags"
)]
pub struct KeyResult {
    pub toggle_fullscreen: bool,
    pub toggle_pip: bool,
    /// Shift+P: float the video on top of other windows.
    pub toggle_pop_out: bool,
    pub toggle_stats: bool,
    /// N was pressed and there is a next episode.
    pub next_episode: bool,
}

pub fn handle_keys(
    ctx: &egui::Context,
    mpv: &Remote,
    state: &torrent::player::PlayerState,
) -> KeyResult {
    if ctx.egui_wants_keyboard_input() {
        return KeyResult::default();
    }
    // Read the keys first and act after: calling into egui (or mpv, whose callbacks
    // ask egui to repaint) while `ctx.input` holds its lock deadlocked the app.
    // `keys` counts again while held, for the ones that move a value; `fresh`
    // holds only new presses, so holding M doesn't flicker the sound.
    let (now, keys, fresh, shift, texts) = ctx.input(|i| {
        let mut keys = Vec::new();
        let mut fresh = Vec::new();
        for event in &i.events {
            if let egui::Event::Key {
                key,
                pressed: true,
                repeat,
                ..
            } = event
            {
                keys.push(*key);
                if !repeat {
                    fresh.push(*key);
                }
            }
        }
        let texts: Vec<String> = i
            .events
            .iter()
            .filter_map(|e| match e {
                egui::Event::Text(t) => Some(t.clone()),
                _ => None,
            })
            .collect();
        (i.time, keys, fresh, i.modifiers.shift, texts)
    });
    let pressed = |key: egui::Key| fresh.contains(&key);
    let held = |key: egui::Key| keys.contains(&key);
    let typed = |text: &str| texts.iter().any(|t| t == text);
    if pressed(egui::Key::Questionmark) || (pressed(egui::Key::Slash) && shift) || typed("?") {
        toggle_shortcuts(ctx);
    }
    if pressed(egui::Key::Space) || pressed(egui::Key::K) {
        toggle_pause(mpv, state.paused);
    }
    for (key, way) in [(egui::Key::ArrowLeft, -1.0), (egui::Key::ArrowRight, 1.0)] {
        if held(key)
            && let Some(secs) = arrow_skip(ctx, key, pressed(key), now)
        {
            seek_relative(mpv, secs * way);
            note_skip(ctx, way > 0.0, secs, now);
        }
    }
    for (key, secs) in [
        (egui::Key::J, -jump_secs(ctx)),
        (egui::Key::L, jump_secs(ctx)),
    ] {
        if held(key) {
            seek_relative(mpv, secs);
            note_skip(ctx, secs > 0.0, secs.abs(), now);
        }
    }
    if pressed(egui::Key::U) {
        undo_jump(ctx, mpv, state);
    }
    // Shift with , or . (that is < and >) changes speed; alone they step frames.
    let slower = typed("<") || (shift && pressed(egui::Key::Comma));
    let faster = typed(">") || (shift && pressed(egui::Key::Period));
    if slower || faster {
        mpv.set_property("speed", step_speed(state.speed, faster));
        tell(ctx, Note::Speed);
    } else {
        if held(egui::Key::Comma) {
            mpv.command("frame-back-step", &[]);
        }
        if held(egui::Key::Period) {
            mpv.command("frame-step", &[]);
        }
    }
    // Keys that nudge a value, and the note that shows it.
    for (key, order, args, note) in NUDGES {
        if held(key) {
            mpv.command(order, args);
            tell(ctx, note);
        }
    }
    if pressed(egui::Key::M) {
        mpv.command("cycle", &["mute"]);
        tell(ctx, Note::Volume);
    }
    if pressed(egui::Key::C) {
        toggle_subtitles(ctx, mpv, state.sid);
        tell(ctx, Note::Subtitles);
    }
    let digit = DIGITS
        .iter()
        .zip(0u8..)
        .find_map(|(&key, n)| pressed(key).then_some(n));
    if let Some(digit) = digit
        && let Some(at) = percent_target(digit, state.duration)
    {
        mpv.command("seek", &[&format!("{at:.3}"), "absolute"]);
    }
    let (has_next, intro_end) = ctx.data(|d| {
        (
            d.get_temp::<bool>(next_available_id()).unwrap_or(false),
            d.get_temp::<Option<f64>>(intro_available_id()).flatten(),
        )
    });
    if pressed(egui::Key::S)
        && let Some(end) = intro_end
    {
        mpv.command("seek", &[&format!("{end:.3}"), "absolute"]);
    }
    KeyResult {
        toggle_fullscreen: pressed(egui::Key::F),
        toggle_pip: !shift && pressed(egui::Key::P),
        toggle_pop_out: shift && pressed(egui::Key::P),
        toggle_stats: pressed(egui::Key::I),
        next_episode: has_next && pressed(egui::Key::N),
    }
}

/// The player's keys while a TV plays: they drive the TV.
pub fn cast_keys(
    ctx: &egui::Context,
    cast: &torrent::controller::CastView,
) -> (KeyResult, Option<torrent::controller::CastControlAction>) {
    use torrent::controller::CastControlAction;
    if ctx.egui_wants_keyboard_input() {
        return (KeyResult::default(), None);
    }
    let pressed = |key: egui::Key| ctx.input(|i| i.key_pressed(key));
    let jump = jump_secs(ctx);
    let action = if pressed(egui::Key::Space) || pressed(egui::Key::K) {
        Some(super::cast_toggle(cast))
    } else if cast.has_next && pressed(egui::Key::N) {
        Some(CastControlAction::Next)
    } else if let Some(volume) = cast.volume
        && let Some(action) = [(egui::Key::ArrowUp, 5), (egui::Key::ArrowDown, -5)]
            .into_iter()
            .find_map(|(key, by)| pressed(key).then(|| super::cast::cast_louder(volume, by)))
            .or_else(|| pressed(egui::Key::M).then_some(CastControlAction::Mute(!volume.muted)))
    {
        Some(action)
    } else {
        [
            (egui::Key::ArrowLeft, -SKIP_SECS),
            (egui::Key::ArrowRight, SKIP_SECS),
            (egui::Key::J, -jump),
            (egui::Key::L, jump),
        ]
        .into_iter()
        .find_map(|(key, secs)| pressed(key).then(|| super::cast_jump(cast, secs)))
    };
    let keys = KeyResult {
        toggle_fullscreen: pressed(egui::Key::F),
        toggle_pip: !ctx.input(|i| i.modifiers.shift) && pressed(egui::Key::P),
        ..KeyResult::default()
    };
    (keys, action)
}

/// The number keys, 0 to 9, for jumping to a tenth of the video.
pub(super) const DIGITS: [egui::Key; 10] = [
    egui::Key::Num0,
    egui::Key::Num1,
    egui::Key::Num2,
    egui::Key::Num3,
    egui::Key::Num4,
    egui::Key::Num5,
    egui::Key::Num6,
    egui::Key::Num7,
    egui::Key::Num8,
    egui::Key::Num9,
];

/// The jump lengths offered in Settings.
pub(super) const JUMP_CHOICES: [u32; 4] = [5, 10, 15, 30];

/// Seconds J, L and the on-screen buttons jump for the `jump_secs` setting;
/// anything not offered means the default 10.
pub(super) fn jump_length(setting: u32) -> f64 {
    f64::from(if JUMP_CHOICES.contains(&setting) {
        setting
    } else {
        10
    })
}

pub(super) fn jump_secs_id() -> egui::Id {
    egui::Id::NULL.with("player-jump-secs")
}

/// Keeps the jump length setting where the keys and buttons find it; set
/// each frame before the player draws.
pub fn set_jump_secs(ctx: &egui::Context, setting: u32) {
    ctx.data_mut(|d| d.insert_temp(jump_secs_id(), jump_length(setting)));
}

/// Seconds J, L and the on-screen buttons jump.
pub(super) fn jump_secs(ctx: &egui::Context) -> f64 {
    ctx.data(|d| d.get_temp(jump_secs_id())).unwrap_or(10.0)
}

/// The shortcut list's row for J and L, which follows the setting.
pub(super) const JUMP_ROW: &str = "Back or forward 10 seconds";

/// A key that nudges a value: what it sends mpv, and the note that shows it.
type Nudge = (egui::Key, &'static str, &'static [&'static str], Note);

const NUDGES: [Nudge; 6] = [
    (egui::Key::ArrowUp, "add", &["volume", "5"], Note::Volume),
    (egui::Key::ArrowDown, "add", &["volume", "-5"], Note::Volume),
    (
        egui::Key::OpenBracket,
        "multiply",
        &["speed", "0.9"],
        Note::Speed,
    ),
    (
        egui::Key::CloseBracket,
        "multiply",
        &["speed", "1.1111"],
        Note::Speed,
    ),
    (
        egui::Key::Z,
        "add",
        &["sub-delay", "-0.1"],
        Note::SubtitleDelay,
    ),
    (
        egui::Key::X,
        "add",
        &["sub-delay", "0.1"],
        Note::SubtitleDelay,
    ),
];

/// The playback speeds offered, slowest first.
pub(super) const SPEEDS: [f64; 7] = [0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0];

/// The next speed step up or down from `current`; a speed between steps moves to
/// the nearest step in that direction, and the ends stay put.
pub(super) fn step_speed(current: f64, faster: bool) -> f64 {
    const NEAR: f64 = 0.01;
    let next = if faster {
        SPEEDS.iter().copied().find(|&s| s > current + NEAR)
    } else {
        SPEEDS.iter().rev().copied().find(|&s| s < current - NEAR)
    };
    next.unwrap_or(if faster {
        SPEEDS[SPEEDS.len() - 1]
    } else {
        SPEEDS[0]
    })
}

/// Where digit `n` jumps: `n` tenths of the way in; nothing until the length is known.
pub(super) fn percent_target(digit: u8, duration: f64) -> Option<f64> {
    (duration > 0.0 && digit <= 9).then(|| duration * f64::from(digit) / 10.0)
}

/// Turns subtitles off, or back on with the track that was showing before.
pub(super) fn toggle_subtitles(ctx: &egui::Context, mpv: &Remote, current: Option<i64>) {
    let last_id = egui::Id::NULL.with("player-last-subtitle");
    if let Some(id) = current {
        ctx.data_mut(|d| d.insert_temp(last_id, id));
        mpv.set_property("sid", "no");
    } else {
        match ctx.data(|d| d.get_temp::<i64>(last_id)) {
            Some(id) => {
                mpv.set_property("sid", id);
            }
            None => {
                mpv.set_property("sid", "auto");
            }
        }
    }
}

/// Set each frame by the player: whether N can play a next episode.
pub(super) fn next_available_id() -> egui::Id {
    egui::Id::NULL.with("player-next-available")
}

/// Set each frame by the player: where S skips to while Skip intro shows.
pub(super) fn intro_available_id() -> egui::Id {
    egui::Id::NULL.with("player-intro-available")
}

/// The keys for the box that opens anything (`palette.rs`).
const QUICK_OPEN: &str = if cfg!(target_os = "macos") {
    "⌘K"
} else {
    "Ctrl K"
};

/// The shortcuts, by group: what each does and its keys.
pub(super) const SHORTCUTS: [(&str, &[(&str, &[&str])]); 4] = [
    (
        "Playback",
        &[
            ("Play or pause", &["Space", "K"]),
            ("Back or forward (hold to go faster)", &["←", "→"]),
            (JUMP_ROW, &["J", "L"]),
            ("Jump to 0%–90%", &["0–9"]),
            ("Undo a jump", &["U"]),
            ("Double speed", &["Hold the mouse"]),
            ("Slower or faster", &["<", ">"]),
            ("Fine speed steps", &["[", "]"]),
            ("Previous or next frame", &[",", "."]),
        ],
    ),
    (
        "Episodes",
        &[
            ("Next episode", &["N"]),
            ("Skip intro (when shown)", &["S"]),
        ],
    ),
    (
        "Sound and subtitles",
        &[
            ("Volume", &["↑", "↓"]),
            ("Mute", &["M"]),
            ("Subtitles on or off", &["C"]),
            ("Subtitles earlier or later", &["Z", "X"]),
        ],
    ),
    (
        "Window",
        &[
            ("Full screen", &["F", "F11"]),
            ("Mini-player", &["P"]),
            ("Float on top of other windows", &["Shift", "P"]),
            ("Stats for nerds", &["I"]),
            ("Search", &["/"]),
            ("Go to any title, page or setting", &[QUICK_OPEN]),
            ("This list", &["?"]),
            ("Back, or leave full screen", &["Esc"]),
        ],
    ),
];

pub(super) fn shortcuts_overlay(ui: &Ui, rect: Rect, help_id: egui::Id) {
    const PAD: f32 = 24.0;
    const HEADER: f32 = 44.0;
    const GROUP: f32 = 30.0;
    const ROW: f32 = 28.0;
    const COLUMN: f32 = 340.0;
    const GAP: f32 = 32.0;
    // Two columns when the window is wide enough, so the list never runs off screen.
    let two = rect.width() >= 2.0f32.mul_add(COLUMN, 2.0f32.mul_add(PAD, GAP + 24.0));
    let split = if two { 2 } else { SHORTCUTS.len() };
    let (left, right) = SHORTCUTS.split_at(split);
    let column_height = |groups: &[(&str, &[(&str, &[&str])])]| {
        let rows: usize = groups.iter().map(|(_, rows)| rows.len()).sum();
        #[expect(clippy::cast_precision_loss, reason = "a few dozen rows")]
        let height = ROW.mul_add(rows as f32, GROUP * groups.len() as f32);
        height
    };
    let rows_height = column_height(left).max(column_height(right));
    let height = 2.0f32.mul_add(PAD, HEADER + 6.0) + rows_height;
    let width = if two {
        2.0f32.mul_add(COLUMN, 2.0f32.mul_add(PAD, GAP))
    } else {
        2.0f32.mul_add(PAD, COLUMN)
    };
    let box_rect = Rect::from_center_size(
        rect.center(),
        vec2(
            width.min(rect.width() - 24.0),
            height.min(rect.height() - 24.0),
        ),
    );
    // Dim the video behind, then the card.
    ui.painter()
        .rect_filled(rect, 0, Color32::from_black_alpha(110));
    let painter = ui.painter().with_clip_rect(box_rect);
    painter.rect_filled(box_rect, theme::RADIUS_LG, player_menu::PANEL_FILL);
    painter.rect_stroke(
        box_rect,
        theme::RADIUS_LG,
        Stroke::new(1.0, theme::border()),
        egui::StrokeKind::Inside,
    );
    let inner = box_rect.shrink(PAD);
    painter.text(
        pos2(inner.left(), inner.top() + 14.0),
        Align2::LEFT_CENTER,
        t("Keyboard shortcuts"),
        FontId::proportional(18.0),
        Color32::WHITE,
    );
    let close = Rect::from_center_size(
        pos2(inner.right() - 12.0, inner.top() + 14.0),
        vec2(28.0, 28.0),
    );
    if icon_button(ui, close, Icon::X, t("Close")).clicked() {
        ui.ctx().data_mut(|d| d.insert_temp(help_id, false));
    }
    let column_width = if two {
        (inner.width() - GAP) / 2.0
    } else {
        inner.width()
    };
    // A list taller than the window scrolls under its heading.
    let rows_rect = Rect::from_min_max(pos2(box_rect.left(), inner.top() + HEADER), box_rect.max);
    let most = (rows_height + PAD - rows_rect.height()).max(0.0);
    let moved = ui.input(|i| i.smooth_scroll_delta().y);
    let scrolled = ui.ctx().data_mut(|d| {
        let at = d.get_temp_mut_or_default::<f32>(help_id.with("scrolled"));
        *at = (*at - moved).clamp(0.0, most);
        *at
    });
    let painter = painter.with_clip_rect(rows_rect.shrink(1.0));
    for (index, groups) in [left, right].into_iter().enumerate() {
        #[expect(clippy::cast_precision_loss, reason = "column 0 or 1")]
        let x = (column_width + GAP).mul_add(index as f32, inner.left());
        let column = Rect::from_min_size(
            pos2(x, inner.top() + HEADER - scrolled),
            vec2(column_width, inner.height() - HEADER),
        );
        shortcut_column(&painter, column, groups, GROUP, ROW);
    }
}

/// One column of the shortcuts sheet: group titles, then each action with its keys.
pub(super) fn shortcut_column(
    painter: &egui::Painter,
    column: Rect,
    groups: &[(&str, &[(&str, &[&str])])],
    group_height: f32,
    row: f32,
) {
    let mut y = column.top();
    for &(group, rows) in groups {
        y += group_height / 2.0 + 4.0;
        painter.text(
            pos2(column.left(), y),
            Align2::LEFT_CENTER,
            t(group).to_uppercase(),
            FontId::proportional(11.0),
            ACCENT,
        );
        y += group_height / 2.0 - 4.0;
        for (what, keys) in rows {
            let mid = y + row / 2.0;
            let what = if *what == JUMP_ROW {
                tf(format!(
                    "Back or forward {} seconds",
                    jump_secs(painter.ctx())
                ))
            } else {
                t(what).to_owned()
            };
            painter.text(
                pos2(column.left(), mid),
                Align2::LEFT_CENTER,
                what,
                FontId::proportional(13.5),
                Color32::from_gray(225),
            );
            player_menu::keycaps(
                painter,
                column.right(),
                mid,
                keys,
                Color32::from_white_alpha(16),
            );
            y += row;
        }
    }
}
