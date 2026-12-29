//! The search box in the middle of the top bar. A click widens it into the
//! search page; Escape empties it, then folds it back to the page before.

use eframe::egui::{self, Align2, Key, Rect, RichText, TextEdit, Ui, pos2, vec2};
use torrent::controller::Command;

use super::access::Named as _;
use super::icons::{self, Icon};
use super::{SajiloApp, Screen, theme};
use crate::ui::i18n::t;

/// The narrowest box; with less room it is a button.
pub(super) const NARROWEST: f32 = 180.0;
/// The narrowest it gets on its own page, where it can't be done without.
const NARROWEST_OPEN: f32 = 110.0;
/// How narrow it gets to stay in the middle.
const SNUG: f32 = 240.0;
/// Room for the names that is worth more than the box, buttons before them included.
const LEAST_PATH: f32 = 380.0;
/// Room for a show's name and its episode's, most of the time.
const LONG_PATH: f32 = 700.0;
const HEIGHT: f32 = 32.0;
/// Kept free on both sides of the box.
const GAP: f32 = 16.0;

fn field_id() -> egui::Id {
    egui::Id::NULL.with("title-search")
}

fn closed_width(bar: Rect) -> f32 {
    (bar.width() * 0.34).clamp(NARROWEST, 420.0)
}

/// How wide the names on the left may get, in a bar `width` wide with `buttons`
/// on its right: an ordinary name whole, a very long one not far past what keeps
/// the box in the middle. In a short bar the box gives way to its button first.
pub(super) fn path_room(width: f32, buttons: f32) -> f32 {
    let beside_box = width - buttons - NARROWEST - 40.0;
    if beside_box < LEAST_PATH {
        return (width - buttons - HEIGHT - 24.0).max(160.0);
    }
    beside_box.min((width / 2.0 - SNUG / 2.0 - GAP).max(LONG_PATH))
}

/// How far what is left of the box may reach while the box is in the middle.
pub(super) fn centred_left(bar: Rect) -> f32 {
    bar.center().x - closed_width(bar) / 2.0 - GAP
}

/// Where the box goes: `bar` is the whole top bar, `free` what its left and
/// right ends leave. In the middle of the bar when it can be, else as near as
/// it fits. `None` when there is only room for a button.
fn place(bar: Rect, free: egui::Rangef, open: bool) -> Option<Rect> {
    let room = 2.0f32.mul_add(-GAP, free.span());
    if room < if open { NARROWEST_OPEN } else { NARROWEST } {
        return None;
    }
    let want = if open {
        (bar.width() * 0.6).clamp(320.0, 760.0)
    } else {
        closed_width(bar)
    };
    // Beside a long name it gets narrower before it leaves the middle.
    let middle = bar.center().x;
    let centred = 2.0 * (middle - free.min - GAP).min(free.max - GAP - middle);
    let width = if !open && centred >= SNUG {
        want.min(centred)
    } else {
        want.min(room)
    };
    let left = (bar.center().x - width / 2.0).clamp(free.min + GAP, free.max - GAP - width);
    Some(Rect::from_min_size(
        pos2(left.round(), bar.center().y - HEIGHT / 2.0),
        vec2(width.round(), HEIGHT),
    ))
}

impl SajiloApp {
    /// Escape in the box empties it, then goes back to the page before. Heard
    /// before the rest of the window, where Escape goes Home.
    pub(super) fn search_keys(&mut self, ctx: &egui::Context) {
        if !self.search_typing
            || self.fullscreen
            || !ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape))
        {
            return;
        }
        if self.title_search.query.is_empty() {
            self.search_typing = false;
            ctx.memory_mut(|m| m.surrender_focus(field_id()));
            if self.screen == Screen::Search {
                self.back_or_home();
            }
        } else {
            self.title_search.query.clear();
            ctx.memory_mut(|m| m.request_focus(field_id()));
        }
    }

    /// Opens the search page with the cursor in the box.
    fn open_search(&mut self, ctx: &egui::Context) {
        self.visit(Screen::Search);
        ctx.memory_mut(|m| m.request_focus(field_id()));
    }

    /// The box, between what the bar has on its left and on its right.
    pub(super) fn search_bar(&mut self, ui: &mut Ui, free: egui::Rangef, player_page: bool) {
        let ctx = ui.ctx().clone();
        let open = self.screen == Screen::Search;
        // However the page was opened, typing can start at once.
        if open && !self.search_open {
            ctx.memory_mut(|m| m.request_focus(field_id()));
        }
        self.search_open = open;
        let typing = ctx.memory(|m| m.focused().is_some());
        if !typing && !player_page && ctx.input(|i| i.key_pressed(Key::Slash) && !i.modifiers.any())
        {
            // The key opens the box; it isn't the first letter in it.
            ctx.input_mut(|i| {
                i.events
                    .retain(|e| !matches!(e, egui::Event::Text(text) if text == "/"));
            });
            self.open_search(&ctx);
        }
        let bar = ui.max_rect();
        let Some(target) = place(bar, free, open) else {
            self.search_typing = false;
            self.search_button(ui, bar, free);
            return;
        };
        let rect = glide(ui, bar, target);
        self.search_field(ui, rect);
        // The query typed is sent once typing pauses, or on Enter.
        let entered = self.search_typing && ctx.input(|i| i.key_pressed(Key::Enter));
        if entered && !self.title_search.query.trim().is_empty() {
            self.visit(Screen::Search);
        }
        if let Some(query) = self.title_search.due(entered) {
            self.send(Command::SearchTitles(query));
        } else if self.title_search.waiting() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        self.search_typing = ctx.memory(|m| m.has_focus(field_id()));
    }

    /// A magnifier, where the box has no room.
    fn search_button(&mut self, ui: &mut Ui, bar: Rect, free: egui::Rangef) {
        if free.span() < HEIGHT + 8.0 {
            return;
        }
        let at = Rect::from_center_size(
            pos2(free.max - 8.0 - HEIGHT / 2.0, bar.center().y),
            vec2(HEIGHT, HEIGHT),
        );
        let mut place = ui.new_child(egui::UiBuilder::new().max_rect(at));
        if super::chrome::nav_button(&mut place, Icon::Search, true, t("Search")) {
            self.open_search(ui.ctx());
        }
    }

    fn search_field(&mut self, ui: &mut Ui, rect: Rect) {
        let ctx = ui.ctx().clone();
        // Under the field, so a click on the icon or the edge opens it too.
        let around = ui
            .interact(rect, field_id().with("box"), egui::Sense::click())
            .on_hover_cursor(egui::CursorIcon::Text)
            .pipe_name(t("Search"));
        let focused = ctx.memory(|m| m.has_focus(field_id()));
        let lit = ctx.animate_bool_with_time(field_id().with("lit"), focused, theme::HOVER_SECS);
        let warm = ctx.animate_bool_with_time(
            field_id().with("warm"),
            ui.rect_contains_pointer(rect),
            theme::HOVER_SECS,
        );
        let painter = ui.painter();
        if lit > 0.0 {
            painter.rect_filled(
                rect.expand(3.0 * lit),
                theme::RADIUS_MD + 3,
                theme::ACCENT.gamma_multiply(0.18 * lit),
            );
        }
        painter.rect(
            rect,
            theme::RADIUS_MD,
            theme::surface().lerp_to_gamma(theme::surface_hover(), warm.max(lit)),
            egui::Stroke::new(1.0, theme::border().lerp_to_gamma(theme::ACCENT, lit)),
            egui::StrokeKind::Inside,
        );
        painter.text(
            pos2(rect.left() + 20.0, rect.center().y),
            Align2::CENTER_CENTER,
            icons::icon(Icon::Search),
            egui::FontId::proportional(1.5f32.mul_add(lit, 14.0)),
            theme::muted().lerp_to_gamma(theme::text(), warm.max(lit)),
        );
        let end =
            Rect::from_center_size(pos2(rect.right() - 18.0, rect.center().y), vec2(20.0, 20.0));
        let hint = if rect.width() >= 300.0 {
            t("Search movies, series, people")
        } else {
            t("Search")
        };
        let inside = Rect::from_min_max(
            pos2(rect.left() + 36.0, rect.top() + 2.0),
            pos2(end.left() - 6.0, rect.bottom() - 2.0),
        );
        let field = ui.put(
            inside,
            TextEdit::singleline(&mut self.title_search.query)
                .id(field_id())
                .frame(egui::Frame::NONE)
                .align(Align2::LEFT_CENTER)
                .hint_text(RichText::new(hint).size(13.5).color(theme::muted()))
                .font(egui::FontId::proportional(13.5))
                .desired_width(inside.width()),
        );
        if self.title_search.query.is_empty() {
            slash(ui, end, 1.0 - lit);
        } else {
            let tip = t("Clear search (Esc)");
            let clear = ui
                .interact(end, field_id().with("clear"), egui::Sense::click())
                .on_hover_text(tip)
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .pipe_name(tip);
            ui.painter().text(
                end.center(),
                Align2::CENTER_CENTER,
                icons::icon(Icon::X),
                egui::FontId::proportional(13.0),
                if clear.hovered() {
                    theme::text()
                } else {
                    theme::muted()
                },
            );
            if clear.clicked() {
                self.title_search.query.clear();
                ctx.memory_mut(|m| m.request_focus(field_id()));
            }
        }
        if field.changed() {
            self.title_search.typed();
        }
        let wants = field.changed() && !self.title_search.query.trim().is_empty();
        if wants || field.clicked() || around.clicked() {
            self.open_search(&ctx);
        }
    }
}

/// The box on its way to `target`. A window being resized takes it along.
fn glide(ui: &Ui, bar: Rect, target: Rect) -> Rect {
    let id = field_id().with(("glide", bar.width().to_bits()));
    let secs = theme::motion_secs(0.2);
    let ctx = ui.ctx();
    let left = ctx.animate_value_with_time(id.with("left"), target.left(), secs);
    let right = ctx.animate_value_with_time(id.with("right"), target.right(), secs);
    Rect::from_x_y_ranges(left..=right, target.y_range())
}

/// The key that opens the box, faint while the box is in use.
fn slash(ui: &Ui, rect: Rect, shown: f32) {
    if shown <= 0.0 {
        return;
    }
    ui.painter().rect_filled(
        rect,
        theme::RADIUS_XS,
        theme::surface_highest().gamma_multiply(shown),
    );
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        "/",
        egui::FontId::monospace(11.0),
        theme::muted().gamma_multiply(shown),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use torrent::controller::Snapshot;

    #[test]
    fn the_box_is_in_the_middle_and_never_over_its_neighbours() {
        for width in [500.0f32, 652.0, 900.0, 1032.0, 1672.0, 2300.0] {
            let bar = Rect::from_min_size(pos2(248.0, 12.0), vec2(width, 32.0));
            for (left, right) in [(90.0, 290.0), (430.0, 290.0), (240.0, 120.0)] {
                let free = egui::Rangef::new(bar.left() + left, bar.right() - right);
                for open in [false, true] {
                    let Some(rect) = place(bar, free, open) else {
                        let least = if open { NARROWEST_OPEN } else { NARROWEST };
                        assert!(free.span() < 2.0f32.mul_add(GAP, least));
                        continue;
                    };
                    assert!(rect.left() >= free.min && rect.right() <= free.max);
                    if width >= 1600.0 {
                        assert!((rect.center().x - bar.center().x).abs() <= 1.0);
                    }
                }
            }
        }
    }

    struct Desk {
        app: SajiloApp,
        ctx: egui::Context,
        time: f64,
    }

    impl Desk {
        fn new() -> Self {
            let (tx, commands) = tokio::sync::mpsc::channel(64);
            std::mem::forget(commands);
            let (_snaps, seen) = tokio::sync::watch::channel(Arc::new(Snapshot::default()));
            let mut desk = Self {
                app: SajiloApp::new(tx, seen, None, None, None, None, None),
                ctx: egui::Context::default(),
                time: 0.0,
            };
            desk.frames(Vec::new());
            desk
        }

        /// One frame with `events`, then enough for everything to come to rest.
        fn frames(&mut self, events: Vec<egui::Event>) {
            let mut events = Some(events);
            for _ in 0..8 {
                self.time += 0.05;
                let input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1280.0, 800.0))),
                    time: Some(self.time),
                    events: events.take().unwrap_or_default(),
                    ..Default::default()
                };
                let snap = Snapshot::default();
                let app = &mut self.app;
                let mut output = self.ctx.run_ui(input, |ui| {
                    app.search_keys(&ui.ctx().clone());
                    egui::Panel::top("toolbar")
                        .exact_size(56.0)
                        .show(ui, |ui| app.toolbar(ui, &snap, false));
                });
                output.textures_delta.clear();
            }
        }

        fn key(&mut self, key: Key) {
            let event = |pressed| egui::Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            };
            let mut events = vec![event(true), event(false)];
            if key == Key::Slash {
                events.insert(1, egui::Event::Text("/".into()));
            }
            self.frames(events);
        }

        fn click(&mut self, pos: egui::Pos2) {
            let press = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            self.frames(vec![egui::Event::PointerMoved(pos)]);
            self.frames(vec![press(true)]);
            self.frames(vec![press(false)]);
        }
    }

    #[test]
    fn long_names_leave_the_box_its_place() {
        // The names end before the buttons, with room for the box or its button.
        for width in [652.0f32, 900.0, 1280.0, 1440.0, 1920.0, 2560.0] {
            let names = path_room(width, 218.0);
            assert!(names <= width - 218.0 - HEIGHT, "{width}: {names}");
            assert!(names >= 370.0, "{width}: {names}");
        }
        // In a wide window even the longest name leaves the box in the middle.
        let bar = Rect::from_min_size(pos2(0.0, 0.0), vec2(1920.0, HEIGHT));
        let free = egui::Rangef::new(path_room(1920.0, 218.0), 1702.0);
        let middle = place(bar, free, false).map(|rect| rect.center().x);
        assert_eq!(middle, Some(960.0));
    }

    #[test]
    fn a_click_opens_the_page_and_escape_folds_it_back() {
        let mut desk = Desk::new();
        desk.app.screen = Screen::Movies;
        desk.frames(Vec::new());
        desk.click(pos2(640.0, 28.0));
        assert_eq!(desk.app.screen, Screen::Search);
        assert!(desk.app.search_typing, "typing can start at once");
        desk.frames(vec![egui::Event::Text("dune".into())]);
        assert_eq!(desk.app.title_search.query, "dune");
        desk.key(Key::Escape);
        assert_eq!(desk.app.title_search.query, "", "first it empties the box");
        assert_eq!(desk.app.screen, Screen::Search);
        assert!(desk.app.search_typing);
        desk.key(Key::Escape);
        assert_eq!(desk.app.screen, Screen::Movies, "then goes back");
        assert!(!desk.app.search_typing);
    }

    #[test]
    fn slash_opens_it_without_typing_a_slash() {
        let mut desk = Desk::new();
        desk.key(Key::Slash);
        assert_eq!(desk.app.screen, Screen::Search);
        assert!(desk.app.search_typing);
        assert_eq!(desk.app.title_search.query, "");
    }
}
