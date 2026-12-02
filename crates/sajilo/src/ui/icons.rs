//! Lucide icons, drawn from the bundled icon font.
//!
//! The font is added as a fallback to every text family, and its glyphs sit in the
//! Unicode private-use area, so an icon can be mixed into any label.

use std::sync::Arc;

use eframe::egui::{self, FontData, FontDefinitions, FontFamily, RichText};
pub use lucide_icons::Icon;

/// Registers the icon font with egui.
pub fn install(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert(
        "lucide".to_owned(),
        Arc::new(FontData::from_static(lucide_icons::LUCIDE_FONT_BYTES)),
    );
    for family in [FontFamily::Proportional, FontFamily::Monospace] {
        fonts
            .families
            .entry(family)
            .or_default()
            .push("lucide".to_owned());
    }
    ctx.set_fonts(fonts);
}

/// The icon as a one-character string.
#[must_use]
pub fn icon(icon: Icon) -> String {
    char::from(icon).to_string()
}

/// Icon followed by a label, e.g. for buttons.
#[must_use]
pub fn with_label(icon: Icon, label: &str) -> String {
    format!("{}  {label}", char::from(icon))
}

/// An icon at a given size.
#[must_use]
pub fn sized(icon: Icon, size: f32) -> RichText {
    RichText::new(char::from(icon).to_string()).size(size)
}
