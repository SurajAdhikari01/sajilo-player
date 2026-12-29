//! The app's sidebar on the player's page, where there is no room for it: the
//! three-line button slides it in over the page, which darkens behind it. The same
//! button, in the same place, closes it.

use super::icons::Icon;
use super::{SajiloApp, Snapshot, chrome, egui, theme, vec2};

/// As wide as the sidebar on every other page.
pub(super) const WIDTH: f32 = 248.0;

impl SajiloApp {
    /// Escape closes the menu before the player hears it.
    pub(super) fn app_menu_keys(&mut self, ctx: &egui::Context) {
        if self.app_menu
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            self.app_menu = false;
        }
    }

    /// The menu over the player's page, while it is open or sliding away. A
    /// click beside it, or on the button that opened it, goes back to the video.
    pub(super) fn show_app_menu(&mut self, ctx: &egui::Context, snap: &Snapshot, here: bool) {
        if !here {
            self.app_menu = false;
        }
        let id = egui::Id::NULL.with("app-menu");
        let shown = ctx.animate_bool_with_time(id, self.app_menu, theme::motion_secs(0.18));
        if !here || shown <= 0.0 {
            return;
        }
        let shown = super::ease(shown);
        let area = egui::Modal::default_area(id)
            .anchor(egui::Align2::LEFT_TOP, vec2((shown - 1.0) * WIDTH, 0.0));
        let height = ctx.content_rect().height();
        let screen = self.screen.clone();
        let button = self.app_menu_at;
        let modal = egui::Modal::new(id)
            .area(area)
            .backdrop_color(egui::Color32::from_black_alpha(170).gamma_multiply(shown))
            .frame(
                egui::Frame::new()
                    .fill(theme::sidebar_bg())
                    .stroke(egui::Stroke::new(1.0, theme::border()))
                    .inner_margin(vec2(14.0, 14.0)),
            )
            .show(ctx, |ui| {
                // The frame's margins and its line are around this.
                let size = vec2(WIDTH - 30.0, height - 30.0);
                ui.set_min_size(size);
                ui.set_max_size(size);
                self.sidebar(ui, snap, false, &mut None, button.width() + 4.0);
                // It stays where the toolbar has it while the menu slides under it.
                let mut place = ui.new_child(egui::UiBuilder::new().max_rect(button));
                chrome::nav_response(&mut place, Icon::Menu, true, super::i18n::t("Close"))
                    .clicked()
            });
        if modal.inner {
            self.app_menu = !self.app_menu;
        } else if modal.backdrop_response.clicked()
            || self.screen != screen
            || self.profiles.is_open()
        {
            self.app_menu = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn frame(app: &mut SajiloApp, ctx: &egui::Context, time: f64, events: Vec<egui::Event>) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                vec2(900.0, 560.0),
            )),
            time: Some(time),
            events,
            ..Default::default()
        };
        let snap = Snapshot::default();
        let mut output = ctx.run_ui(input, |ui| {
            let ctx = ui.ctx().clone();
            egui::Panel::top("toolbar")
                .exact_size(56.0)
                .show(ui, |ui| app.toolbar(ui, &snap, true));
            app.show_app_menu(&ctx, &snap, true);
        });
        output.textures_delta.clear();
    }

    fn click(app: &mut SajiloApp, ctx: &egui::Context, time: f64, pos: egui::Pos2) {
        let press = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(app, ctx, time, vec![egui::Event::PointerMoved(pos)]);
        frame(app, ctx, time + 0.05, vec![press(true)]);
        frame(app, ctx, time + 0.1, vec![press(false)]);
        // Until it has slid all the way.
        for step in 1..12 {
            frame(
                app,
                ctx,
                f64::from(step).mul_add(0.05, time + 0.1),
                Vec::new(),
            );
        }
    }

    #[test]
    fn the_same_spot_opens_and_closes_the_menu() {
        let (tx, _commands) = tokio::sync::mpsc::channel(64);
        let (_snaps, seen) = tokio::sync::watch::channel(Arc::new(Snapshot::default()));
        let mut app = SajiloApp::new(tx, seen, None, None, None, None, None);
        app.screen = super::super::Screen::Title("c".into());
        let ctx = egui::Context::default();
        frame(&mut app, &ctx, 0.0, Vec::new());
        let spot = app.app_menu_at.center();
        click(&mut app, &ctx, 1.0, spot);
        assert!(app.app_menu, "the button opens it");
        assert_eq!(app.app_menu_at.center(), spot, "the button does not move");
        click(&mut app, &ctx, 2.0, spot);
        assert!(!app.app_menu, "the same spot closes it");
        click(&mut app, &ctx, 3.0, spot);
        click(&mut app, &ctx, 4.0, egui::pos2(700.0, 300.0));
        assert!(!app.app_menu, "so does the dark part");
    }
}
