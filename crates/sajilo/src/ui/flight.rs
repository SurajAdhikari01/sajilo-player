//! A poster that was clicked flies to its place on the title's page, so the eye
//! follows it there instead of looking for it again.

use eframe::egui::{self, Color32, LayerId, Order, Rect, Ui};

use super::theme;

/// How long the way takes.
const SECS: f64 = 0.24;
/// A page that takes longer to open than this shows its poster in place.
const LATE: f64 = 0.35;

#[derive(Clone)]
struct Flight {
    url: String,
    from: Rect,
    /// When the poster was clicked, then when its page first showed.
    at: f64,
    under_way: bool,
}

fn id() -> egui::Id {
    egui::Id::NULL.with("poster-flight")
}

/// The poster at `url` was clicked where it is, at `from`.
pub fn leaving(ctx: &egui::Context, url: &str, from: Rect) {
    if theme::reduce_motion() {
        return;
    }
    let flight = Flight {
        url: url.to_owned(),
        from,
        at: ctx.input(|i| i.time),
        under_way: false,
    };
    ctx.data_mut(|d| d.insert_temp(id(), flight));
}

/// Draws the poster on its way to `to`. False when none is, so the page draws
/// it in place.
pub fn arriving(ui: &mut Ui, to: Rect, aspect: f32, radius: u8) -> bool {
    let ctx = &ui.ctx().clone();
    let Some(mut flight) = ctx.data(|d| d.get_temp::<Flight>(id())) else {
        return false;
    };
    let now = ctx.input(|i| i.time);
    if !flight.under_way && now - flight.at <= LATE {
        flight.under_way = true;
        flight.at = now;
        ctx.data_mut(|d| d.insert_temp(id(), flight.clone()));
    }
    let gone = now - flight.at;
    if !flight.under_way || gone >= SECS {
        ctx.data_mut(|d| d.remove::<Flight>(id()));
        return false;
    }
    let t = theme::fade_fraction(gone, SECS);
    let rect = Rect::from_min_max(
        flight.from.min.lerp(to.min, t),
        flight.from.max.lerp(to.max, t),
    );
    // Above the page, which fades in underneath.
    let mut above = ui.new_child(
        egui::UiBuilder::new()
            .layer_id(LayerId::new(Order::Foreground, id()))
            .max_rect(ctx.content_rect()),
    );
    above.set_clip_rect(ctx.content_rect());
    above.set_opacity(1.0);
    let ink = (Color32::TRANSPARENT, Color32::TRANSPARENT);
    theme::cover_or_colors(&above, Some(&flight.url), rect, aspect, radius, ink);
    ctx.request_repaint();
    true
}
