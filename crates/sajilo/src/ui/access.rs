//! Accessibility: names for controls drawn without words, so screen readers
//! (through accesskit) say "Next episode" rather than nothing or an icon
//! glyph, and a focus ring that shows where Tab has moved to.

use eframe::egui::{self, Id, Key, LayerId, Order, Response, Role, Stroke, StrokeKind};

use super::theme::ACCENT;

/// What a screen reader should say for a label: icon glyphs (from the icon
/// font's private-use area) left out and spaces tidied.
pub fn spoken(text: &str) -> String {
    text.chars()
        .filter(|c| !('\u{E000}'..='\u{F8FF}').contains(c))
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Names a control for screen readers.
pub fn name(response: Response, role: Role, label: &str) -> Response {
    let enabled = response.enabled();
    let label = spoken(label);
    response.widget_info(|| egui::WidgetInfo::labeled(role, enabled, &label));
    response
}

/// Names a button for screen readers.
pub fn button(response: Response, label: &str) -> Response {
    name(response, Role::Button, label)
}

/// Names a button in a builder chain: `.on_hover_text(tip).pipe_name(tip)`.
pub trait Named {
    #[must_use]
    fn pipe_name(self, label: &str) -> Self;
}

impl Named for Response {
    fn pipe_name(self, label: &str) -> Self {
        button(self, label)
    }
}

/// Whether the focus ring shows: from a keyboard move until the pointer is
/// used again, so clicking doesn't leave rings behind.
const fn ring_wanted(was: bool, moved_by_keyboard: bool, pointer_used: bool) -> bool {
    if pointer_used {
        false
    } else {
        moved_by_keyboard || was
    }
}

/// Draws a ring around the focused control while the viewer moves with the
/// keyboard. Call once a frame, after the UI is laid out.
pub fn paint_focus_ring(ctx: &egui::Context) {
    let (keyboard, pointer) = ctx.input(|i| {
        let keys = [
            Key::Tab,
            Key::ArrowUp,
            Key::ArrowDown,
            Key::ArrowLeft,
            Key::ArrowRight,
        ];
        (
            keys.iter().any(|k| i.key_pressed(*k)),
            i.pointer.any_pressed(),
        )
    });
    let mode = Id::NULL.with("access::keyboard_focus");
    let was = ctx.data(|d| d.get_temp::<bool>(mode).unwrap_or(false));
    let on = ring_wanted(was, keyboard, pointer);
    if on != was {
        ctx.data_mut(|d| d.insert_temp(mode, on));
    }
    if !on {
        return;
    }
    let Some(focused) = ctx.memory(egui::Memory::focused) else {
        return;
    };
    let Some(response) = ctx.read_response(focused) else {
        return;
    };
    let rect = response.interact_rect;
    if !rect.is_positive() {
        return;
    }
    ctx.layer_painter(LayerId::new(
        Order::Foreground,
        Id::NULL.with("access::focus_ring"),
    ))
    .rect_stroke(
        rect.expand(2.0),
        8,
        Stroke::new(2.0, ACCENT),
        StrokeKind::Outside,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speaks_labels_without_icons() {
        let icon = char::from(super::super::icons::Icon::Play);
        assert_eq!(spoken(&format!("{icon}  Play S1E2")), "Play S1E2");
        assert_eq!(spoken(&icon.to_string()), "");
    }

    #[test]
    fn ring_follows_the_keyboard_until_the_pointer_is_used() {
        assert!(!ring_wanted(false, false, false));
        assert!(ring_wanted(false, true, false));
        assert!(ring_wanted(true, false, false));
        assert!(!ring_wanted(true, false, true));
        assert!(!ring_wanted(true, true, true));
    }
}
