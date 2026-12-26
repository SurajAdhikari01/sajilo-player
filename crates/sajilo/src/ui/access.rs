//! Accessibility: names for controls drawn without words, so screen readers
//! (through accesskit) say "Next episode" rather than nothing or an icon
//! glyph, and a focus ring that shows where Tab has moved to.

use eframe::egui::{self, Id, Key, LayerId, Order, Rect, Response, Role, Stroke, StrokeKind, Ui};

use super::theme::{self, ACCENT};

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
    let label = crate::ui::i18n::t(label);
    let enabled = response.enabled();
    let label = spoken(label);
    response.widget_info(|| egui::WidgetInfo::labeled(role, enabled, &label));
    response
}

/// Names a button for screen readers.
pub fn button(response: Response, label: &str) -> Response {
    name(response, Role::Button, label)
}

/// Names a bar that is dragged, such as the volume.
pub fn slider(response: Response, label: &str) -> Response {
    name(response, Role::Slider, label)
}

fn row_id() -> Id {
    Id::NULL.with("access::row")
}

/// Draws a row's `controls` with `title` as the name of the switch in it, which
/// has no words of its own.
pub fn in_row<R>(ui: &mut Ui, title: &str, controls: impl FnOnce(&mut Ui) -> R) -> R {
    let title = title.to_owned();
    ui.data_mut(|d| d.insert_temp(row_id(), title));
    let out = controls(ui);
    ui.data_mut(|d| d.remove::<String>(row_id()));
    out
}

/// The title of the row being drawn, if any.
pub fn row_title(ui: &Ui) -> String {
    ui.data(|d| d.get_temp(row_id())).unwrap_or_default()
}

/// Names a switch for screen readers, and says whether it is on.
pub fn switch(response: Response, label: &str, on: bool) -> Response {
    let enabled = response.enabled();
    let label = spoken(crate::ui::i18n::t(label));
    response.widget_info(|| egui::WidgetInfo::selected(Role::Switch, enabled, on, &label));
    response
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
    let was = by_keys(ctx);
    let on = ring_wanted(was, keyboard, pointer);
    if on != was {
        ctx.data_mut(|d| d.insert_temp(by_keys_id(), on));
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
        theme::RADIUS_SM,
        Stroke::new(if is_big(ctx) { 4.0 } else { 2.0 }, ACCENT),
        StrokeKind::Outside,
    );
}

fn by_keys_id() -> Id {
    Id::NULL.with("access::keyboard_focus")
}

/// Whether the viewer moves with the keys rather than the pointer.
fn by_keys(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp(by_keys_id())).unwrap_or(false)
}

/// A game controller was used, which counts as keys.
pub fn moved_by_keys(ctx: &egui::Context) {
    ctx.data_mut(|d| d.insert_temp(by_keys_id(), true));
}

fn big_id() -> Id {
    Id::NULL.with("access::big_screen")
}

/// Big-screen mode is on or off: the ring is bolder there.
pub fn set_big(ctx: &egui::Context, on: bool) {
    ctx.data_mut(|d| d.insert_temp(big_id(), on));
    if on {
        moved_by_keys(ctx);
    }
}

fn is_big(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp(big_id())).unwrap_or(false)
}

fn content_id() -> Id {
    Id::NULL.with("access::content")
}

/// Remembers where the page is, so moving starts there and not in the sidebar.
pub fn content_area(ctx: &egui::Context, rect: Rect) {
    ctx.data_mut(|d| d.insert_temp(content_id(), rect));
}

/// The first control to land on: the topmost, then the leftmost, of those a
/// page shows. Controls in one row differ a little in height.
fn first_of(rects: impl Iterator<Item = (Id, Rect)>, page: Rect) -> Option<Id> {
    const ROW: f32 = 24.0;
    rects
        .filter(|(_, r)| r.is_positive() && page.contains(r.center()))
        .min_by(|(_, a), (_, b)| {
            let row = |r: &Rect| (r.top() / ROW).floor();
            row(a)
                .total_cmp(&row(b))
                .then(a.left().total_cmp(&b.left()))
        })
        .map(|(id, _)| id)
}

/// Notes that float over the page. They are not something the arrow keys should
/// go into when a menu or dialog is open.
const NOTES: [&str; 5] = [
    "sajilo-toast",
    "sajilo-notice",
    "sajilo-update",
    "sajilo-vpn-banner",
    "knock-card",
];

/// The menu or dialog on top of the page, if one is open.
fn on_top(ctx: &egui::Context) -> Option<LayerId> {
    let menu = egui::Popup::is_any_open(ctx);
    ctx.memory(|m| {
        let dialog = !m.is_above_modal_layer(LayerId::background());
        if !(menu || dialog) {
            return None;
        }
        m.layer_ids()
            .filter(|l| l.order == Order::Foreground && m.areas().is_visible(l))
            .filter(|l| !dialog || m.is_above_modal_layer(*l))
            .filter(|l| !NOTES.iter().any(|name| l.id == Id::NULL.with(name)))
            .last()
    })
}

/// Gives the arrow keys somewhere to start from when nothing is chosen: egui
/// only moves on from a control that is. In an open menu or dialog they start
/// there, not on the page behind it. Call once a frame, before the UI, and not
/// while the arrows belong to the player.
pub fn start_somewhere(ctx: &egui::Context) {
    let top = on_top(ctx);
    if let Some(focused) = ctx.memory(egui::Memory::focused) {
        let layer = ctx.viewport(|v| v.prev_pass.widgets.get(focused).map(|w| w.layer_id));
        if top.is_none() || layer.is_none() || layer == top {
            return;
        }
    }
    let arrow = ctx.input(|i| {
        [
            Key::ArrowUp,
            Key::ArrowDown,
            Key::ArrowLeft,
            Key::ArrowRight,
        ]
        .iter()
        .any(|k| i.key_pressed(*k))
    });
    // On a TV something is always chosen.
    if !(arrow || (is_big(ctx) && by_keys(ctx))) {
        return;
    }
    let window = ctx.content_rect();
    let page = if top.is_some() {
        window
    } else if let Some(page) = ctx.data(|d| d.get_temp::<Rect>(content_id())) {
        page
    } else {
        return;
    };
    let first = ctx.viewport(|v| {
        let controls = v
            .prev_pass
            .widgets
            .layers()
            .filter(|(layer, _)| top.map_or(layer.order == Order::Background, |top| **layer == top))
            .flat_map(|(_, widgets)| widgets)
            // A dialog's own panel takes clicks too, but can't be chosen.
            .filter(|w| w.enabled && w.visible && w.sense.is_focusable())
            .filter(|w| w.sense.senses_click())
            // Behind a dialog the whole window takes clicks, to close it.
            .filter(|w| top.is_none() || !w.rect.contains_rect(window))
            .map(|w| (w.id, w.interact_rect));
        first_of(controls, page)
    });
    if let Some(first) = first {
        ctx.memory_mut(|m| {
            m.request_focus(first);
            // This press chose it; the next one moves on from it.
            m.move_focus(egui::FocusDirection::None);
        });
    }
}

/// Scrolls to the control the keys moved to. Call last inside a scroll area.
pub fn keep_in_sight(ui: &Ui) {
    let ctx = ui.ctx();
    let Some(focused) = ctx.memory(egui::Memory::focused).filter(|_| by_keys(ctx)) else {
        return;
    };
    let seen = ui.scope_id().with("access::seen");
    if ctx.data(|d| d.get_temp::<Id>(seen)) == Some(focused) {
        return;
    }
    let Some(response) = ctx.read_response(focused) else {
        return;
    };
    ctx.data_mut(|d| d.insert_temp(seen, focused));
    if response.layer_id == ui.layer_id() && ui.min_rect().intersects(response.rect) {
        ui.scroll_to_rect(response.rect.expand2(egui::vec2(48.0, 72.0)), None);
    }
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
    fn moving_starts_at_the_top_left_of_the_page() {
        let at = |x: f32, y: f32| Rect::from_min_size(egui::pos2(x, y), egui::vec2(40.0, 40.0));
        let (a, b, c) = (Id::unique("a"), Id::unique("b"), Id::unique("c"));
        let page = Rect::from_min_size(egui::pos2(200.0, 0.0), egui::vec2(800.0, 600.0));
        let controls = [
            (a, at(10.0, 5.0)),
            (b, at(600.0, 100.0)),
            (c, at(300.0, 104.0)),
        ];
        assert_eq!(first_of(controls.into_iter(), page), Some(c));
        assert_eq!(first_of(std::iter::empty(), page), None);
    }

    #[test]
    fn arrows_go_into_an_open_dialog() {
        let ctx = egui::Context::default();
        let window = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let frame = |events: Vec<egui::Event>| {
            let mut ids = None;
            let input = egui::RawInput {
                screen_rect: Some(window),
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                start_somewhere(ui.ctx());
                content_area(ui.ctx(), window);
                let behind = ui.button("Behind").id;
                egui::Modal::new(Id::unique("dialog")).show(ui.ctx(), |ui| {
                    let first = ui.button("First").id;
                    let second = ui.button("Second").id;
                    ids = Some((behind, first, second));
                });
            });
            output.textures_delta.clear();
            ids.unwrap_or((Id::NULL, Id::NULL, Id::NULL))
        };
        let down = |pressed| egui::Event::Key {
            key: Key::ArrowDown,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        for _ in 0..3 {
            frame(vec![]);
        }
        let (behind, first, second) = frame(vec![down(true), down(false)]);
        let chosen = || ctx.memory(egui::Memory::focused);
        assert_ne!(chosen(), Some(behind));
        assert_eq!(chosen(), Some(first));
        frame(vec![down(true), down(false)]);
        assert_eq!(chosen(), Some(second));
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
