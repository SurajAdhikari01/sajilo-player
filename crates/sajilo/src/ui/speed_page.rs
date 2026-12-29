//! The player menu's speed page: the speed in large figures, a slider with
//! fine steps at its ends, and the usual speeds one press away.

use super::player_view::{menu_card, mini_button};
use super::{Align2, Color32, Icon, access, egui, theme, vec2};
use crate::ui::i18n::t;
use egui::{FontId, Sense, Ui};
use torrent::remote::Remote;

const SLOWEST: f64 = 0.25;
const FASTEST: f64 = 3.0;
/// One press of − or +.
const STEP: f64 = 0.05;
/// The speeds with a button of their own.
const USUAL: [f64; 5] = [1.0, 1.25, 1.5, 2.0, 3.0];

/// `speed` moved by `by`, on a whole step and within reach.
fn stepped(speed: f64, by: f64) -> f64 {
    (((speed + by) / STEP).round() * STEP).clamp(SLOWEST, FASTEST)
}

pub(super) fn show(ui: &mut Ui, mpv: &Remote, speed: f64) {
    let mut wanted = None;
    menu_card(ui, |ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 58.0), Sense::hover());
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            format!("{speed:.2}×"),
            FontId::new(28.0, theme::medium()),
            theme::ink(255),
        );
        ui.horizontal(|ui| {
            ui.set_min_height(34.0);
            ui.spacing_mut().item_spacing.x = 10.0;
            ui.add_space(6.0);
            if mini_button(ui, Icon::Minus, t("Slower")).clicked() {
                wanted = Some(stepped(speed, -STEP));
            }
            ui.spacing_mut().slider_width = ui.available_width() - 46.0;
            let mut at = speed;
            let slider = ui.add(
                egui::Slider::new(&mut at, SLOWEST..=FASTEST)
                    .show_value(false)
                    .trailing_fill(true),
            );
            if access::slider(slider, t("Playback speed")).changed() {
                wanted = Some(stepped(at, 0.0));
            }
            if mini_button(ui, Icon::Plus, t("Faster")).clicked() {
                wanted = Some(stepped(speed, STEP));
            }
        });
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.add_space(4.0);
            let width = (ui.available_width() - 28.0) / 5.0;
            for usual in USUAL {
                if chip(ui, width, usual, (speed - usual).abs() < 0.01) {
                    wanted = Some(usual);
                }
            }
        });
        ui.add_space(6.0);
    });
    if let Some(speed) = wanted {
        mpv.set_property("speed", speed);
    }
}

/// A usual speed; normal speed says so.
fn chip(ui: &mut Ui, width: f32, speed: f64, on: bool) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(width, 44.0), Sense::click());
    let normal = (speed - 1.0).abs() < 0.01;
    let figure = if speed.fract() == 0.0 {
        format!("{speed:.1}")
    } else {
        speed.to_string()
    };
    let spoken = if normal { t("Normal") } else { figure.as_str() };
    let response = access::button(response, spoken).on_hover_cursor(egui::CursorIcon::PointingHand);
    let (fill, ink) = if on {
        (super::ACCENT, Color32::WHITE)
    } else if response.hovered() {
        (theme::ink(30), theme::ink(255))
    } else {
        (theme::ink(16), theme::ink(235))
    };
    let painter = ui.painter();
    painter.rect_filled(rect, theme::RADIUS_MD, fill);
    let lift = if normal {
        vec2(0.0, 7.0)
    } else {
        vec2(0.0, 0.0)
    };
    painter.text(
        rect.center() - lift,
        Align2::CENTER_CENTER,
        &figure,
        FontId::new(14.0, theme::medium()),
        ink,
    );
    if normal {
        painter.text(
            rect.center() + vec2(0.0, 10.0),
            Align2::CENTER_CENTER,
            t("Normal"),
            FontId::proportional(10.5),
            ink.gamma_multiply(0.8),
        );
    }
    response.clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_stay_round_and_within_reach() {
        assert!((stepped(1.0, STEP) - 1.05).abs() < 1e-9);
        assert!((stepped(1.33, -STEP) - 1.3).abs() < 1e-9);
        assert!((stepped(FASTEST, STEP) - FASTEST).abs() < 1e-9);
        assert!((stepped(SLOWEST, -STEP) - SLOWEST).abs() < 1e-9);
    }
}
