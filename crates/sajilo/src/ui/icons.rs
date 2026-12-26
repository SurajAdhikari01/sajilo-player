//! Lucide icons, drawn from the bundled icon font.
//!
//! The font is added as a fallback to every text family, and its glyphs sit in the
//! Unicode private-use area, so an icon can be mixed into any label.

use std::sync::Arc;

use eframe::egui::{self, FontData, FontDefinitions, FontFamily, RichText};
pub use lucide_icons::Icon;

/// Inter, the app's typeface, in the weights the design uses (SIL OFL 1.1,
/// see `assets/fonts/Inter-LICENSE.txt`).
const INTER: [(&str, &[u8]); 4] = [
    (
        "Inter-Regular",
        include_bytes!("../../assets/fonts/Inter-Regular.ttf"),
    ),
    (
        "Inter-Medium",
        include_bytes!("../../assets/fonts/Inter-Medium.ttf"),
    ),
    (
        "Inter-SemiBold",
        include_bytes!("../../assets/fonts/Inter-SemiBold.ttf"),
    ),
    (
        "Inter-Bold",
        include_bytes!("../../assets/fonts/Inter-Bold.ttf"),
    ),
];

/// Registers Inter (regular as the body face, plus `medium`, `semibold` and
/// `bold` families) and the icon font with egui.
pub fn install(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    for (name, bytes) in INTER {
        fonts
            .font_data
            .insert(name.to_owned(), Arc::new(FontData::from_static(bytes)));
    }
    fonts.font_data.insert(
        "lucide".to_owned(),
        // Inter's tall x-height made the icons look small beside words: scale them
        // up a touch and nudge them down so they sit on the text's centre line.
        // egui puts them on Inter's baseline, which the icons' own box rests on:
        // most of the nudge brings that box back to the middle of the line.
        Arc::new(
            FontData::from_static(lucide_icons::LUCIDE_FONT_BYTES).tweak(egui::FontTweak {
                scale: 1.18,
                y_offset_factor: 0.225,
                ..Default::default()
            }),
        ),
    );
    // Whatever egui ships (emoji, symbols) stays as a fallback after Inter.
    let fallbacks = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    if let Some(body) = fonts.families.get_mut(&FontFamily::Proportional) {
        body.insert(0, "Inter-Regular".to_owned());
    }
    for (family, face) in [
        ("medium", "Inter-Medium"),
        ("semibold", "Inter-SemiBold"),
        ("bold", "Inter-Bold"),
    ] {
        let mut chain = vec![face.to_owned()];
        chain.extend(fallbacks.iter().cloned());
        fonts
            .families
            .insert(FontFamily::Name(family.into()), chain);
    }
    for family in [
        FontFamily::Proportional,
        FontFamily::Monospace,
        FontFamily::Name("medium".into()),
        FontFamily::Name("semibold".into()),
        FontFamily::Name("bold".into()),
    ] {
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
    let label = crate::ui::i18n::t(label);
    format!("{}  {label}", char::from(icon))
}

/// An icon at a given size.
#[must_use]
pub fn sized(icon: Icon, size: f32) -> RichText {
    RichText::new(char::from(icon).to_string()).size(size)
}
