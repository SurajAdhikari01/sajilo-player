//! The app's sidebar on the player's page, where there is no room for it: the
//! three-line button slides it in over the page, which darkens behind it.

use super::{SajiloApp, Snapshot, egui, theme, vec2};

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
    /// click beside it goes back to the video.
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
                self.sidebar(ui, snap, false, &mut None);
            });
        if modal.backdrop_response.clicked() || self.screen != screen || self.profiles.is_open() {
            self.app_menu = false;
        }
    }
}
