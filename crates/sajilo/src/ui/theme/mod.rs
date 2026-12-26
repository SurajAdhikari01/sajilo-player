//! Colours, spacing and small painting helpers shared by every screen.

use crate::ui::i18n::{t, tf};
use eframe::egui::{
    self, Color32, CornerRadius, FontId, Image, Pos2, Rect, Stroke, Ui, Vec2, epaint::Mesh, pos2,
    vec2,
};
use std::sync::atomic::{AtomicBool, Ordering};

use torrent::controller::{EpisodeView, ShowView};

mod paint;
pub use paint::*;

// Two palettes: Obsidian dark (#10131A canvas, #1D2027 cards) and a light one
// (#F3F0F1 canvas, white cards); crimson #E5484D in both.
static LIGHT: AtomicBool = AtomicBool::new(false);

/// Switches every colour below between the dark and light palettes.
pub fn set_light(light: bool) {
    LIGHT.store(light, Ordering::Relaxed);
}

static REDUCE_MOTION: AtomicBool = AtomicBool::new(false);

/// Turns slides and fades off (Settings → Reduce motion), egui's own included.
pub fn set_reduce_motion(ctx: &egui::Context, on: bool) {
    REDUCE_MOTION.store(on, Ordering::Relaxed);
    ctx.all_styles_mut(|style| style.animation_time = if on { 0.0 } else { 1.0 / 12.0 });
}

/// Whether the viewer asked for less motion.
#[must_use]
pub fn reduce_motion() -> bool {
    REDUCE_MOTION.load(Ordering::Relaxed)
}

/// `secs`, or no time at all when the viewer asked for less motion.
#[must_use]
pub fn motion_secs(secs: f32) -> f32 {
    if reduce_motion() { 0.0 } else { secs }
}

/// Whether the light palette is in use.
#[must_use]
pub fn is_light() -> bool {
    LIGHT.load(Ordering::Relaxed) && !OVER_VIDEO_NOW.get()
}

thread_local! {
    /// The controls over a video are being drawn; see [`over_video`].
    static OVER_VIDEO_NOW: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Draws what lies over a video: its panels are dark in either look, so all
/// the colours are the dark palette's until `add` returns.
pub fn over_video<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let before = OVER_VIDEO_NOW.replace(true);
    let style = std::sync::Arc::clone(ui.style());
    darken(ui.style_mut());
    let out = add(ui);
    ui.set_style(style);
    OVER_VIDEO_NOW.set(before);
    out
}

/// The dark palette's colours until `add` returns, for text on a dark chip.
pub fn on_dark<R>(add: impl FnOnce() -> R) -> R {
    let before = OVER_VIDEO_NOW.replace(true);
    let out = add();
    OVER_VIDEO_NOW.set(before);
    out
}

/// The dark palette for a popup over the video, which doesn't get its style
/// from what it opened from.
pub fn darken(style: &mut egui::Style) {
    let before = OVER_VIDEO_NOW.replace(true);
    style.visuals = egui::Visuals::dark();
    color(&mut style.visuals);
    OVER_VIDEO_NOW.set(before);
}

fn pick(dark: Color32, light: Color32) -> Color32 {
    #[cfg(test)]
    if let Some(light_test) = tests::FORCE_LIGHT.get() {
        return if light_test { light } else { dark };
    }
    if is_light() { light } else { dark }
}

/// The window background.
#[must_use]
pub fn bg() -> Color32 {
    pick(
        Color32::from_rgb(16, 19, 26),
        Color32::from_rgb(243, 240, 241),
    )
}
/// Sidebar and status bar background.
#[must_use]
pub fn sidebar_bg() -> Color32 {
    pick(
        Color32::from_rgb(25, 28, 35),
        Color32::from_rgb(236, 231, 233),
    )
}
/// Cards, rows and controls.
#[must_use]
pub fn surface() -> Color32 {
    pick(Color32::from_rgb(29, 32, 39), Color32::WHITE)
}
/// Active navigation item / highest surface.
#[must_use]
pub fn surface_highest() -> Color32 {
    pick(
        Color32::from_rgb(50, 53, 60),
        Color32::from_rgb(255, 228, 231),
    )
}
/// A surface under the pointer.
#[must_use]
pub fn surface_hover() -> Color32 {
    pick(
        Color32::from_rgb(39, 42, 49),
        Color32::from_rgb(248, 244, 246),
    )
}
/// Text fields and wells, set into the page.
#[must_use]
pub fn sunken() -> Color32 {
    pick(
        Color32::from_rgb(11, 14, 21),
        Color32::from_rgb(234, 229, 232),
    )
}
/// Hairlines around cards and controls.
#[must_use]
pub fn border() -> Color32 {
    pick(
        Color32::from_rgb(45, 48, 56),
        Color32::from_rgb(226, 220, 223),
    )
}
/// Headings and main text.
#[must_use]
pub fn text() -> Color32 {
    pick(
        Color32::from_rgb(224, 226, 236),
        Color32::from_rgb(23, 23, 28),
    )
}
/// Body copy such as descriptions: a step below headings.
#[must_use]
pub fn text_soft() -> Color32 {
    pick(
        Color32::from_rgb(196, 198, 208),
        Color32::from_rgb(74, 69, 76),
    )
}
/// Secondary text and icons.
#[must_use]
pub fn muted() -> Color32 {
    pick(
        Color32::from_rgb(142, 144, 154),
        Color32::from_rgb(102, 95, 104),
    )
}
/// A faint tint over the page for hairlines and quiet fills: white on the
/// dark look, black on the light one, at roughly the same strength.
#[must_use]
pub fn wash(alpha: u8) -> Color32 {
    if is_light() {
        Color32::from_black_alpha(alpha.saturating_add(alpha / 2))
    } else {
        Color32::from_white_alpha(alpha)
    }
}
pub const ACCENT: Color32 = Color32::from_rgb(229, 72, 77);
/// The accent, darkened for fills behind white text.
#[expect(dead_code, reason = "palette token kept for dark accents")]
pub const ACCENT_DEEP: Color32 = Color32::from_rgb(177, 33, 45);
/// Done, downloaded, healthy.
#[must_use]
pub fn good() -> Color32 {
    pick(
        Color32::from_rgb(52, 211, 153),
        Color32::from_rgb(5, 112, 78),
    )
}
/// Emerald, darkened for fills behind white text.
pub const GOOD_DEEP: Color32 = Color32::from_rgb(16, 122, 87);
/// Needs attention.
#[must_use]
pub fn warn() -> Color32 {
    pick(WARN_ON_DARK, Color32::from_rgb(138, 88, 12))
}
/// A caution over the player, which is dark in either look.
pub const WARN_ON_DARK: Color32 = Color32::from_rgb(245, 181, 70);
/// Failed.
#[must_use]
pub fn error() -> Color32 {
    pick(
        Color32::from_rgb(248, 113, 113),
        Color32::from_rgb(190, 32, 40),
    )
}
/// Upload and other secondary data.
#[must_use]
pub fn info() -> Color32 {
    pick(
        Color32::from_rgb(122, 167, 255),
        Color32::from_rgb(35, 90, 196),
    )
}

/// Darkens artwork that text sits on, `alpha` of 255.
pub fn scrim(alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(0x0E, 0x10, 0x14, alpha)
}
/// The see-through pill behind controls over a video, `alpha` of 255.
pub fn glass(alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(28, 28, 32, alpha)
}
/// The fill of every player panel.
pub const PLAYER_PANEL: Color32 = Color32::from_rgba_premultiplied(19, 22, 28, 246);
/// Buttons laid over the video, which is dark in either look.
pub const OVER_VIDEO: Color32 = Color32::from_rgb(20, 20, 24);
/// Text on a white chip, in either look.
pub const INK: Color32 = Color32::from_rgb(23, 23, 28);
/// Avatar colours, picked per profile.
pub const PROFILE_COLORS: [Color32; 8] = [
    Color32::from_rgb(229, 72, 77),
    Color32::from_rgb(59, 130, 246),
    Color32::from_rgb(16, 185, 129),
    Color32::from_rgb(245, 158, 11),
    Color32::from_rgb(168, 85, 247),
    Color32::from_rgb(236, 72, 153),
    Color32::from_rgb(20, 184, 166),
    Color32::from_rgb(100, 116, 139),
];

/// Page side margin.
pub const MARGIN: f32 = 28.0;
/// Corner radius of Home's, Following's and Library's wide panels: nearly
/// square, as in the design.
pub const RADIUS_PANEL: u8 = 4;
/// Corner radius for the smallest things: tags, key caps, small pictures.
pub const RADIUS_XS: u8 = 6;
/// Corner radius for small controls: chips, inputs, compact buttons.
pub const RADIUS_SM: u8 = 8;
/// Behind the TV remote, which is dark in either theme like the video it
/// stands in for.
pub const REMOTE_BG: Color32 = Color32::from_rgb(16, 18, 22);
/// Quieter text on it.
pub const REMOTE_MUTED: Color32 = Color32::from_rgb(168, 172, 180);
/// Corner radius for large buttons and panels.
pub const RADIUS_MD: u8 = 10;
/// Corner radius for cards.
pub const RADIUS_LG: u8 = 14;
/// Corner radius for dialogs and other windows inside the window.
pub const RADIUS_XL: u8 = 18;
/// How long hover and press feedback takes to settle, in seconds.
pub const HOVER_SECS: f32 = 0.14;

/// Gives egui's own widgets the palette in use.
fn color(v: &mut egui::Visuals) {
    let light = is_light();
    v.panel_fill = bg();
    v.window_fill = surface();
    v.extreme_bg_color = sunken();
    v.faint_bg_color = surface();
    v.code.bg_color = sunken();
    v.override_text_color = Some(text());
    v.window_corner_radius = CornerRadius::same(RADIUS_LG);
    v.menu_corner_radius = CornerRadius::same(RADIUS_MD);
    v.window_stroke = Stroke::new(1.0, border());
    v.window_shadow = egui::epaint::Shadow {
        offset: [0, 12],
        blur: 32,
        spread: 0,
        color: Color32::from_black_alpha(if light { 40 } else { 110 }),
    };
    v.popup_shadow = egui::epaint::Shadow {
        offset: [0, 8],
        blur: 20,
        spread: 0,
        color: Color32::from_black_alpha(if light { 30 } else { 90 }),
    };
    v.selection.bg_fill = ACCENT.gamma_multiply(0.45);
    v.selection.stroke = Stroke::new(1.0, ACCENT);
    v.hyperlink_color = ACCENT;
    v.warn_fg_color = warn();
    v.error_fg_color = error();
    for w in [
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
        &mut v.widgets.open,
        &mut v.widgets.noninteractive,
    ] {
        w.corner_radius = CornerRadius::same(RADIUS_SM);
        w.expansion = 0.0;
    }
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, border());
    v.widgets.noninteractive.weak_bg_fill = surface();
    v.widgets.inactive.weak_bg_fill = surface();
    v.widgets.inactive.bg_fill = surface_hover();
    v.widgets.inactive.bg_stroke = Stroke::new(1.0, border());
    v.widgets.inactive.fg_stroke = Stroke::new(1.0, text_soft());
    v.widgets.hovered.weak_bg_fill = surface_hover();
    v.widgets.hovered.bg_fill = surface_hover();
    v.widgets.hovered.bg_stroke = Stroke::new(
        1.0,
        if light {
            Color32::from_rgb(205, 197, 201)
        } else {
            Color32::from_rgb(62, 70, 84)
        },
    );
    v.widgets.hovered.fg_stroke = Stroke::new(1.5, text());
    v.widgets.active.weak_bg_fill = surface_hover();
    v.widgets.active.bg_fill = ACCENT;
    v.widgets.active.bg_stroke = Stroke::new(1.0, ACCENT);
    v.widgets.open.weak_bg_fill = surface_hover();
    v.widgets.open.bg_stroke = Stroke::new(1.0, border());
    // Slim sliders with a round knob and an accent fill, instead of the default oval.
    v.handle_shape = egui::style::HandleShape::Circle;
    v.slider_trailing_fill = true;
}

/// Flat surfaces with hairline borders, crimson only for what matters: the
/// obsidian dark palette, or the light one. `compact` tightens spacing.
pub fn apply(ctx: &egui::Context, compact: bool, light: bool) {
    set_light(light);
    ctx.set_theme(if light {
        egui::Theme::Light
    } else {
        egui::Theme::Dark
    });
    ctx.all_styles_mut(|style| {
        color(&mut style.visuals);
        if compact {
            style.spacing.button_padding = vec2(10.0, 4.0);
            style.spacing.item_spacing = vec2(8.0, 5.0);
            style.spacing.interact_size.y = 26.0;
        } else {
            style.spacing.button_padding = vec2(14.0, 7.0);
            style.spacing.item_spacing = vec2(10.0, 8.0);
            style.spacing.interact_size.y = 30.0;
        }
        style.spacing.menu_margin = egui::Margin::same(8);
        style.spacing.slider_rail_height = 4.0;
        style.spacing.slider_width = 160.0;
        // Thin bars that float over content and widen on hover, so lists keep their full width.
        // Kept soft: at full strength the hovered bar was a wide bright white slab.
        style.spacing.scroll = egui::style::ScrollStyle {
            bar_width: 6.0,
            floating_width: 3.0,
            dormant_background_opacity: 0.0,
            active_background_opacity: 0.0,
            interact_background_opacity: 0.0,
            active_handle_opacity: 0.3,
            interact_handle_opacity: 0.5,
            ..egui::style::ScrollStyle::floating()
        };
    });
}

/// Draws wrapped text inside `width`, returning its height.
pub fn paint_wrapped(
    ui: &Ui,
    pos: Pos2,
    text: &str,
    font: FontId,
    color: Color32,
    width: f32,
) -> f32 {
    let galley = ui.painter().layout(text.to_owned(), font, color, width);
    let height = galley.size().y;
    ui.painter().galley(pos, galley, color);
    height
}

/// A thin progress line, e.g. along the bottom of a poster.
pub fn progress_line(ui: &Ui, rect: Rect, fraction: f32, color: Color32) {
    progress(ui, rect, fraction, [color, Color32::from_black_alpha(160)]);
}

/// [`progress_line`] on a card rather than over a picture.
pub fn progress_on_card(ui: &Ui, rect: Rect, fraction: f32, color: Color32) {
    progress(ui, rect, fraction, [color, border()]);
}

fn progress(ui: &Ui, rect: Rect, fraction: f32, [color, groove]: [Color32; 2]) {
    ui.painter().rect_filled(rect, 0.0, groove);
    if fraction > 0.0 {
        let filled = Rect::from_min_size(
            rect.min,
            Vec2::new(rect.width() * fraction.clamp(0.0, 1.0), rect.height()),
        );
        ui.painter().rect_filled(filled, 0.0, color);
    }
}

/// A thin line for progress: solid up to `fraction`, a crimson dot there,
/// then dotted to the end. `rect` is the line's whole box (about 14 px tall).
pub fn dot_line(ui: &Ui, rect: Rect, fraction: f32, ink: Color32) {
    let painter = ui.painter();
    let y = rect.center().y;
    let at = rect.width().mul_add(fraction.clamp(0.0, 1.0), rect.left());
    if at > rect.left() {
        painter.line_segment([pos2(rect.left(), y), pos2(at, y)], Stroke::new(2.0, ink));
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a small positive dot count"
    )]
    let dots = ((rect.right() - at - 8.0) / 5.0).ceil().max(0.0) as usize;
    for i in 0..dots {
        #[expect(clippy::cast_precision_loss, reason = "a small dot index")]
        let x = (i as f32).mul_add(5.0, at + 8.0);
        painter.circle_filled(pos2(x, y), 1.0, wash(70));
    }
    painter.circle_filled(pos2(at, y), 4.0, ACCENT);
}

/// A soft wash from the card colour to rose, behind a panel of rows.
pub fn rose_panel(ui: &Ui, rect: Rect, radius: u8) {
    let rose = if is_light() {
        Color32::from_rgb(255, 228, 232)
    } else {
        surface().lerp_to_gamma(ACCENT, 0.14)
    };
    rounded_sideways(ui, rect, radius, surface(), rose);
}

/// A heading in two tones: a bold word over a soft grey one.
pub fn two_tone(ui: &mut Ui, top: &str, bottom: &str, size: f32) {
    two_tone_in(ui, top, bottom, size, text(), muted());
}

/// [`two_tone`] in chosen colours, for headings on a coloured card.
pub fn two_tone_in(
    ui: &mut Ui,
    top: &str,
    bottom: &str,
    size: f32,
    strong: Color32,
    soft: Color32,
) {
    ui.spacing_mut().item_spacing.y = 0.0;
    let tight = if size >= 20.0 {
        -0.025 * size
    } else {
        -0.01 * size
    };
    let line = size * 1.15;
    ui.label(
        egui::RichText::new(top)
            .size(size)
            .family(bold())
            .extra_letter_spacing(tight)
            .line_height(Some(line))
            .color(strong),
    );
    ui.label(
        egui::RichText::new(bottom)
            .size(size)
            .family(semibold())
            .extra_letter_spacing(tight)
            .line_height(Some(line))
            .color(soft),
    );
}

/// Inter Medium (500).
pub fn medium() -> egui::FontFamily {
    egui::FontFamily::Name("medium".into())
}

/// Inter `SemiBold` (600): big numbers, the soft half of headings.
pub fn semibold() -> egui::FontFamily {
    egui::FontFamily::Name("semibold".into())
}

/// Inter Bold (700): headings, names, primary buttons.
pub fn bold() -> egui::FontFamily {
    egui::FontFamily::Name("bold".into())
}

/// Text in one of the Inter weights at `size`, tightened like display type
/// when it is big.
pub fn display(text: impl Into<String>, size: f32, family: egui::FontFamily) -> egui::RichText {
    let tight = if size >= 28.0 { -0.035 * size } else { 0.0 };
    egui::RichText::new(text)
        .size(size)
        .family(family)
        .extra_letter_spacing(tight)
}

/// A rounded filter or sort chip; filled with the accent when selected.
pub fn pill(ui: &mut Ui, text: &str, selected: bool) -> egui::Response {
    let kind = if selected { Kind::Primary } else { Kind::Chip };
    Btn::new(text, kind).size(Size::Chip).show(ui)
}

/// The accent button for the main action on a page.
pub fn primary_button(ui: &mut Ui, text: &str) -> egui::Response {
    Btn::new(text, Kind::Primary)
        .size(Size::Large)
        .min_width(140.0)
        .show(ui)
}

/// The dark button beside a [`primary_button`].
pub fn secondary_button(ui: &mut Ui, text: &str) -> egui::Response {
    Btn::new(text, Kind::Secondary).size(Size::Large).show(ui)
}

/// What a [`Btn`] is for, which sets its colours.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// The one main action: accent fill, white text.
    Primary,
    /// A normal action: raised surface with a hairline border.
    Secondary,
    /// A low-emphasis action: no fill until hovered.
    Quiet,
    /// A destructive action: red text and outline.
    Danger,
    /// An unselected filter chip.
    Chip,
}

/// The height class of a [`Btn`]; text size and radius follow from it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Size {
    /// 28 px, fully rounded: filters and sort chips.
    Chip,
    /// 32 px: toolbars and inline row actions.
    Small,
    /// 36 px: dialog and form actions.
    Medium,
    /// 44 px: the hero actions on a page.
    Large,
    /// 52 px: the one big action on Home.
    Hero,
}

impl Size {
    const fn height(self) -> f32 {
        match self {
            Self::Chip => 28.0,
            Self::Small => 32.0,
            Self::Medium => 36.0,
            Self::Large => 44.0,
            Self::Hero => 52.0,
        }
    }

    const fn text(self) -> f32 {
        match self {
            Self::Chip => 12.5,
            Self::Small => 13.0,
            Self::Medium => 13.5,
            Self::Large => 15.0,
            Self::Hero => 16.0,
        }
    }

    const fn radius(self) -> u8 {
        match self {
            Self::Chip => 14,
            Self::Small | Self::Medium => RADIUS_SM,
            Self::Large => RADIUS_MD,
            Self::Hero => 12,
        }
    }
}

/// The one button style every screen shares: pick a [`Kind`] and a [`Size`].
#[must_use]
pub struct Btn<'a> {
    text: &'a str,
    kind: Kind,
    size: Size,
    enabled: bool,
    min_width: f32,
}

impl<'a> Btn<'a> {
    pub const fn new(text: &'a str, kind: Kind) -> Self {
        Self {
            text,
            kind,
            size: Size::Medium,
            enabled: true,
            min_width: 0.0,
        }
    }

    pub const fn size(mut self, size: Size) -> Self {
        self.size = size;
        self
    }

    pub const fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub const fn min_width(mut self, width: f32) -> Self {
        self.min_width = width;
        self
    }

    /// The fill, border and text colours for this kind.
    fn colors(&self) -> (Color32, Stroke, Color32) {
        match self.kind {
            Kind::Primary => (ACCENT, Stroke::NONE, Color32::WHITE),
            Kind::Secondary => (surface_hover(), Stroke::new(1.0, border()), text()),
            Kind::Quiet => (Color32::TRANSPARENT, Stroke::NONE, text_soft()),
            Kind::Danger => (
                Color32::TRANSPARENT,
                Stroke::new(1.0, error().gamma_multiply(0.45)),
                error(),
            ),
            Kind::Chip => (surface(), Stroke::NONE, text()),
        }
    }

    pub fn show(self, ui: &mut Ui) -> egui::Response {
        let (fill, stroke, color) = self.colors();
        let radius = self.size.radius();
        let mut text = egui::RichText::new(crate::ui::i18n::t(self.text))
            .size(self.size.text())
            .color(color);
        text = text.family(if matches!(self.kind, Kind::Primary) {
            bold()
        } else if matches!(self.size, Size::Large | Size::Hero) {
            semibold()
        } else {
            medium()
        });
        // egui's popups and menus shrink button padding to 2 px for their plain
        // rows, which would press this button's text against its edges.
        let padding = ui.spacing().button_padding;
        let themed = ui.ctx().global_style().spacing.button_padding;
        ui.spacing_mut().button_padding = padding.max(themed);
        let response = ui.add_enabled(
            self.enabled,
            egui::Button::new(text)
                .fill(fill)
                .stroke(stroke)
                .corner_radius(radius)
                .min_size(vec2(self.min_width, self.size.height())),
        );
        ui.spacing_mut().button_padding = padding;
        // Brighten on hover, eased, so every button answers the pointer the same way.
        let hover = ui.ctx().animate_bool_with_time(
            response.id.with("hover"),
            self.enabled && response.hovered(),
            HOVER_SECS,
        );
        if hover > 0.0 {
            let alpha = if response.is_pointer_button_down_on() {
                26
            } else {
                16
            };
            ui.painter().rect_filled(
                response.rect,
                radius,
                Color32::from_white_alpha(alpha).gamma_multiply(hover),
            );
        }
        // Icon glyphs mean nothing read aloud.
        let response = super::access::button(response, self.text);
        if self.enabled {
            response.on_hover_cursor(egui::CursorIcon::PointingHand)
        } else {
            response
        }
    }
}

/// A small rounded label painted at `pos` (top-left), e.g. `READY` on a card.
pub fn badge(ui: &Ui, pos: Pos2, text: &str, fill: Color32) -> Rect {
    let galley = ui.painter().layout_no_wrap(
        text.to_uppercase(),
        FontId::proportional(11.5),
        Color32::WHITE,
    );
    let rect = Rect::from_min_size(pos, galley.size() + vec2(18.0, 10.0));
    ui.painter().rect_filled(rect, 8.0, fill);
    ui.painter()
        .galley(rect.min + vec2(9.0, 5.0), galley, Color32::WHITE);
    rect
}

/// Badge text and colour for where a title stands: playing, downloading or ready.
#[expect(dead_code, reason = "helper kept for show status badges")]
pub fn show_badge(show: &ShowView) -> Option<(String, Color32)> {
    if show.loading {
        return Some((t("Loading").to_owned(), surface_hover()));
    }
    let ep = next_episode(show)?;
    if ep.playing {
        return Some((t("Playing").to_owned(), ACCENT));
    }
    if ep.size > 0 && ep.downloaded >= ep.size {
        return Some((t("Ready").to_owned(), GOOD_DEEP));
    }
    ep.wanted.then(|| {
        (
            format!("↓ {:.0}%", ratio(ep.downloaded, ep.size) * 100.0),
            ACCENT_DEEP,
        )
    })
}

/// `2026 · 1080p · ★ 7.4 · 8 episodes`
pub fn meta_line(show: &ShowView) -> String {
    let mut parts = Vec::new();
    if let Some(year) = show.year {
        parts.push(year.to_string());
    }
    if let Some(quality) = &show.quality {
        parts.push(quality.clone());
    }
    if let Some(rating) = show.rating {
        parts.push(format!("★ {rating:.1}"));
    }
    if show.is_series {
        let seasons = seasons(show).len();
        if seasons > 1 {
            parts.push(tf(format!("{seasons} seasons")));
        }
        parts.push(tf(format!("{} episodes", show.episodes.len())));
    }
    parts.join("  ·  ")
}

/// Distinct season numbers in order; unnumbered episodes count as season 1.
pub fn seasons(show: &ShowView) -> Vec<u32> {
    let mut seasons: Vec<u32> = show
        .episodes
        .iter()
        .map(|e| e.season.unwrap_or(1))
        .collect();
    seasons.dedup();
    seasons.sort_unstable();
    seasons.dedup();
    seasons
}

/// How far through the show or movie the viewer is, for progress bars.
#[expect(dead_code, reason = "helper kept for show progress")]
pub fn watch_fraction(show: &ShowView) -> f32 {
    if show.is_series {
        let watched = show.episodes.iter().filter(|e| e.watched).count();
        ratio_usize(watched, show.episodes.len())
    } else {
        show.episodes.first().map_or(0.0, episode_fraction)
    }
}

pub fn episode_fraction(ep: &EpisodeView) -> f32 {
    if ep.watched {
        return 1.0;
    }
    if ep.duration_secs > 0.0 {
        to_f32(ep.position_secs / ep.duration_secs).clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// The episode the main Play button starts.
pub fn next_episode(show: &ShowView) -> Option<&EpisodeView> {
    show.next_up
        .and_then(|id| show.episodes.iter().find(|e| e.file_id == id))
}

/// "Play", "Resume", "Play S01E04" or "Resume S01E04".
pub fn play_label(show: &ShowView) -> String {
    let play = char::from(lucide_icons::Icon::Play);
    let Some(ep) = next_episode(show) else {
        return format!("{play}  {}", t("Play again"));
    };
    let verb = if ep.position_secs > 15.0 && !ep.watched {
        t("Resume")
    } else {
        t("Play")
    };
    if show.is_series {
        format!("{play}  {verb} {}", ep.label)
    } else {
        format!("{play}  {verb}")
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "values are 0..=1 fractions for drawing"
)]
const fn to_f32(value: f64) -> f32 {
    value as f32
}

#[expect(
    clippy::cast_precision_loss,
    reason = "a progress bar does not need exact byte counts"
)]
pub fn ratio(part: u64, whole: u64) -> f32 {
    if whole == 0 {
        0.0
    } else {
        to_f32((part as f64 / whole as f64).clamp(0.0, 1.0))
    }
}

#[expect(clippy::cast_precision_loss, reason = "episode counts are small")]
#[expect(dead_code, reason = "helper kept for ratio calculation")]
fn ratio_usize(part: usize, whole: usize) -> f32 {
    if whole == 0 {
        0.0
    } else {
        to_f32(part as f64 / whole as f64)
    }
}

#[expect(
    clippy::cast_precision_loss,
    reason = "sizes are shown rounded to one decimal"
)]
pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to a non-negative whole number of seconds"
)]
pub fn format_time(secs: f64) -> String {
    let total = secs.max(0.0).round() as u64;
    let (h, m, s) = (total / 3600, (total % 3600) / 60, total % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// A paragraph cut to `rows` lines with a "More" link that expands it in place
/// ("Less" folds it back). No hover tooltip repeating the text.
pub fn expandable_text(ui: &mut Ui, text: &str, size: f32, color: Color32, rows: usize) {
    let id = ui.scope_id().with(("expandable", text.len(), rows));
    let mut open = ui.ctx().data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    let mut job = egui::text::LayoutJob::simple(
        text.to_owned(),
        egui::FontId::proportional(size),
        color,
        ui.available_width(),
    );
    if !open {
        job.wrap.max_rows = rows;
    }
    let galley = ui.painter().layout_job(job);
    let cut = galley.elided;
    ui.add(egui::Label::new(galley).show_tooltip_when_elided(false));
    if cut || open {
        let link = egui::Label::new(
            egui::RichText::new(if open { t("Less") } else { t("More") })
                .size(13.5)
                .strong()
                .color(ACCENT),
        )
        .sense(egui::Sense::click());
        if ui
            .add(link)
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
        {
            open = !open;
            ui.ctx().data_mut(|d| d.insert_temp(id, open));
        }
    }
}

/// Height of every control in a page header: tabs, menus, buttons.
pub const CONTROL_H: f32 = 40.0;
/// Corner radius of those controls.
pub const CONTROL_RADIUS: u8 = RADIUS_MD;

/// Sizes menus and buttons in `ui` to the header controls' height and corners.
pub fn control_style(ui: &mut egui::Ui) {
    ui.spacing_mut().interact_size.y = CONTROL_H;
    ui.spacing_mut().button_padding = vec2(14.0, 6.0);
    let widgets = &mut ui.visuals_mut().widgets;
    for w in [
        &mut widgets.inactive,
        &mut widgets.hovered,
        &mut widgets.active,
        &mut widgets.open,
    ] {
        w.corner_radius = CornerRadius::same(CONTROL_RADIUS);
    }
}

/// Reserves the next grid row, `height` tall and as wide as `ui`, and says
/// whether it's near the screen. A row far off screen keeps its place, so
/// the scroll bar and position stay right, but nothing in it is laid out or
/// painted: long pages cost only what shows.
pub fn row_on_screen(ui: &mut Ui, height: f32) -> bool {
    let rect = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), height));
    // A row's worth of slack, so a row scrolling in is ready.
    if ui.is_rect_visible(rect.expand2(vec2(0.0, height))) {
        return true;
    }
    ui.allocate_space(rect.size());
    false
}

/// A paragraph set in from both sides by `inset`, every line alike. Space added
/// inside a wrapping row would move the first line only.
pub fn note(ui: &mut egui::Ui, inset: i8, text: egui::RichText) {
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(inset, 0))
        .show(ui, |ui| ui.add(egui::Label::new(text).wrap()));
}

/// A page header: the heading on the left and the controls in one row on the
/// right, centred on the heading. Narrower than `wide_from`, the controls wrap
/// under the heading.
pub fn header_row(
    ui: &mut egui::Ui,
    wide_from: f32,
    heading: impl FnOnce(&mut egui::Ui),
    controls: impl FnOnce(&mut egui::Ui),
) {
    if ui.available_width() < wide_from {
        heading(ui);
        ui.add_space(16.0);
        ui.horizontal_wrapped(|ui| {
            control_style(ui);
            ui.spacing_mut().item_spacing.x = 8.0;
            controls(ui);
        });
        return;
    }
    ui.horizontal_top(|ui| {
        let heading_h = ui.scope(heading).response.rect.height();
        // Pushed to the right edge by last frame's width, in a row exactly as tall
        // as the controls: a taller row stretched the tabs' box with it.
        let width_id = ui.scope_id().with("header-controls-width");
        let controls_w: f32 = ui.data(|d| d.get_temp(width_id)).unwrap_or(420.0);
        ui.add_space((ui.available_width() - controls_w).max(0.0));
        ui.vertical(|ui| {
            ui.add_space(((heading_h - CONTROL_H) / 2.0).max(0.0));
            let row = ui.allocate_ui_with_layout(
                vec2(ui.available_width(), CONTROL_H),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    control_style(ui);
                    ui.spacing_mut().item_spacing.x = 8.0;
                    controls(ui);
                    ui.min_rect().width()
                },
            );
            ui.data_mut(|d| d.insert_temp(width_id, row.inner));
        });
    });
}

/// A tab's name in the language chosen; a count after two spaces stays.
fn tab_name(label: &str) -> String {
    label.rsplit_once("  ").map_or_else(
        || t(label).to_owned(),
        |(name, count)| format!("{}  {count}", t(name)),
    )
}

/// Renders a segmented tab bar with a smooth sliding active pill, returning the
/// newly clicked index if the user switched tabs.
#[expect(
    clippy::too_many_arguments,
    reason = "shared segmented tab styling parameters"
)]
pub fn segmented_tabs(
    ui: &mut egui::Ui,
    id: egui::Id,
    labels: &[String],
    selected: usize,
    accent: bool,
    border: bool,
    min_tab_width: f32,
    height: f32,
) -> Option<usize> {
    let mut clicked = None;
    let mut frame = egui::Frame::new()
        .fill(surface())
        .corner_radius(if height >= 32.0 { CONTROL_RADIUS } else { 8 })
        .inner_margin(vec2(3.0, 3.0));
    if border {
        frame = frame.stroke(egui::Stroke::new(1.0, self::border()));
    }
    frame.show(ui, |ui| {
        let origin_x = ui.cursor().min.x;
        let pill_slot = ui.painter().add(egui::Shape::Noop);
        ui.spacing_mut().item_spacing.x = 2.0;
        let mut target_rect = None;
        for (idx, label) in labels.iter().enumerate() {
            let active = idx == selected;
            let t = ui
                .ctx()
                .animate_bool_with_time(id.with(("tab-text", idx)), active, 0.14);
            let active_color = if accent { Color32::WHITE } else { text() };
            let color = muted().lerp_to_gamma(active_color, t);
            let resp = ui
                .add(
                    egui::Button::new(
                        egui::RichText::new(tab_name(label))
                            .size(if height >= 32.0 { 14.0 } else { 12.5 })
                            .color(color),
                    )
                    .fill(Color32::TRANSPARENT)
                    .stroke(egui::Stroke::NONE)
                    .corner_radius(if height >= 32.0 { 8 } else { 6 })
                    .min_size(vec2(min_tab_width, height)),
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            if active {
                target_rect = Some(resp.rect);
            }
            if resp.clicked() && !active {
                clicked = Some(idx);
            }
        }
        if let Some(target) = target_rect {
            let rel_x = ui.ctx().animate_value_with_time(
                id.with("pill-rel-x"),
                target.min.x - origin_x,
                0.16,
            );
            let w = ui
                .ctx()
                .animate_value_with_time(id.with("pill-w"), target.width(), 0.16);
            let sliding = Rect::from_min_size(
                pos2(origin_x + rel_x, target.min.y),
                vec2(w, target.height()),
            );
            let fill = if accent { ACCENT } else { surface_highest() };
            ui.painter().set(
                pill_slot,
                egui::Shape::rect_filled(sliding, if height >= 32.0 { 8.0 } else { 6.0 }, fill),
            );
        }
    });
    clicked
}

/// An animated on/off switch; returns whether it was flipped this frame.
pub fn switch(ui: &mut Ui, on: &mut bool) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(38.0, 22.0), egui::Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let flipped = response.clicked();
    if flipped {
        *on = !*on;
    }
    let title = super::access::row_title(ui);
    let response = super::access::switch(response, &title, *on);
    paint_switch(ui, rect, response.id, *on);
    flipped
}

/// Paints a switch in `rect` (38 × 22) that slides to its new state.
pub fn paint_switch(ui: &Ui, rect: Rect, id: egui::Id, on: bool) {
    let t = ui
        .ctx()
        .animate_bool_with_time(id.with("switch"), on, HOVER_SECS);
    let track = surface_highest().lerp_to_gamma(ACCENT, t);
    ui.painter().rect_filled(rect, 11, track);
    let x = egui::lerp(rect.left() + 11.0..=rect.right() - 11.0, t);
    ui.painter()
        .circle_filled(pos2(x, rect.center().y), 8.0, Color32::WHITE);
}

/// Paints a skeleton placeholder that gently pulses while content loads.
pub fn shimmer_rect(ui: &egui::Ui, rect: Rect, radius: impl Into<egui::CornerRadius>) {
    shimmer_rect_staggered(ui, rect, radius, 0.0);
}

/// [`shimmer_rect`] with its pulse delayed by `stagger` (0..1 of a cycle), so a
/// row of placeholders ripples from left to right instead of blinking together.
pub fn shimmer_rect_staggered(
    ui: &egui::Ui,
    rect: Rect,
    radius: impl Into<egui::CornerRadius>,
    stagger: f32,
) {
    ui.ctx().request_repaint();
    let phase = anim_time(ui)
        .mul_add(SHIMMER_SPEED, -stagger * std::f32::consts::TAU)
        .sin()
        .mul_add(0.5, 0.5);
    let fill = surface().lerp_to_gamma(surface_highest(), phase * 0.7);
    ui.painter().rect_filled(rect, radius.into(), fill);
}

/// Radians per second of the skeleton pulse: one calm cycle every ~2.5 s.
const SHIMMER_SPEED: f32 = 2.5;

/// A row of poster-shaped skeletons (2:3), `count` wide with `gap` between, for
/// shelves and grids still loading. `row` staggers successive rows.
pub fn skeleton_poster_row(ui: &mut Ui, count: usize, gap: f32, row: usize) {
    let card_w = super::posters::WIDTH;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for col in 0..count {
            let (rect, _) =
                ui.allocate_exact_size(egui::vec2(card_w, card_w * 1.5), egui::Sense::hover());
            #[expect(clippy::cast_precision_loss, reason = "small indices")]
            let stagger = (col as f32).mul_add(0.06, row as f32 * 0.15);
            shimmer_rect_staggered(ui, rect, 8, stagger);
        }
    });
}

/// Seconds since the app started, for looping animations (shimmers, pulses).
///
/// Wraps every hour so an `f32` keeps millisecond precision however long the app runs.
#[must_use]
#[expect(
    clippy::cast_possible_truncation,
    reason = "wrapped to an hour, well inside f32 precision"
)]
pub fn anim_time(ui: &egui::Ui) -> f32 {
    (ui.input(|i| i.time) % 3600.0) as f32
}

/// The colour `0xRRGGBB`.
pub const fn from_hex(color: u32) -> Color32 {
    let [_, r, g, b] = color.to_be_bytes();
    Color32::from_rgb(r, g, b)
}

/// A row of colour dots; returns the one clicked. `colors` are `0xRRGGBB`.
pub fn color_swatches(ui: &mut Ui, current: u32, colors: &[(u32, &str)]) -> Option<u32> {
    let mut picked = None;
    for (color, name) in colors {
        let (rect, response) = ui.allocate_exact_size(egui::vec2(22.0, 22.0), egui::Sense::click());
        let response = crate::ui::access::button(response, name);
        let fill = from_hex(*color);
        let selected = *color == current;
        ui.painter()
            .circle_filled(rect.center(), if selected { 9.0 } else { 8.0 }, fill);
        let ring = if selected {
            egui::Stroke::new(2.0, ACCENT)
        } else if response.hovered() {
            egui::Stroke::new(1.5, text_soft())
        } else {
            egui::Stroke::new(1.0, border())
        };
        ui.painter().circle_stroke(rect.center(), 10.5, ring);
        let response = response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(*name);
        if response.clicked() {
            picked = Some(*color);
        }
    }
    picked
}

/// Where a page leaves the numbers it shows in the top bar.
fn bar_stats_id() -> egui::Id {
    egui::Id::NULL.with("top-bar-stats")
}

/// The page's numbers for the top bar, as (number, what it counts): drawn
/// there next frame by [`bar_stats`]. A page that publishes nothing shows none.
pub fn publish_bar_stats(ctx: &egui::Context, items: Vec<(String, String)>) {
    let frame = ctx.cumulative_frame_nr();
    ctx.data_mut(|d| d.insert_temp(bar_stats_id(), (frame, items)));
}

/// The numbers the page on screen published, small and in a row, a hairline
/// between each; the last ones give way when the bar is narrow.
pub fn bar_stats(ui: &mut Ui, reserve: f32) {
    let frame = ui.ctx().cumulative_frame_nr();
    let Some((at, items)) = ui.data(|d| d.get_temp::<(u64, Vec<(String, String)>)>(bar_stats_id()))
    else {
        return;
    };
    // Only last frame's numbers: a page left behind stops publishing.
    if frame.saturating_sub(at) > 1 || items.is_empty() {
        return;
    }
    let mut room = ui.available_width() - reserve;
    ui.add_space(8.0);
    for (i, (number, label)) in items.iter().enumerate() {
        let number =
            ui.painter()
                .layout_no_wrap(number.clone(), FontId::new(14.0, semibold()), text());
        let label =
            ui.painter()
                .layout_no_wrap(t(label).to_owned(), FontId::proportional(13.0), muted());
        let lead = if i == 0 { 8.0 } else { 33.0 };
        let width = lead + number.size().x + 6.0 + label.size().x;
        if width > room {
            break;
        }
        room -= width;
        let (rect, _) = ui.allocate_exact_size(vec2(width, 28.0), egui::Sense::hover());
        let painter = ui.painter();
        let mid = rect.center().y;
        if i > 0 {
            painter.vline(
                rect.left() + 16.0,
                (mid - 8.0)..=(mid + 8.0),
                Stroke::new(1.0, border()),
            );
        }
        let x = rect.left() + lead;
        let number_w = number.size().x;
        painter.galley(pos2(x, mid - number.size().y / 2.0), number, text());
        painter.galley(
            pos2(x + number_w + 6.0, mid - label.size().y / 2.0),
            label,
            muted(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    thread_local! {
        /// Picks a palette for this test thread only, so tests don't race on
        /// the app-wide switch.
        pub static FORCE_LIGHT: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
    }

    #[test]
    fn posters_fade_in_from_nothing_to_full() {
        use super::paint::fade_fraction;
        assert!(fade_fraction(0.0, 0.22).abs() < f32::EPSILON);
        assert!((fade_fraction(0.11, 0.22) - 0.5).abs() < 1e-4);
        assert!((fade_fraction(0.5, 0.22) - 1.0).abs() < f32::EPSILON);
        assert!(fade_fraction(-1.0, 0.22).abs() < f32::EPSILON);
    }

    /// WCAG relative luminance of an opaque colour.
    fn luminance(c: Color32) -> f64 {
        let lin = |v: u8| {
            let v = f64::from(v) / 255.0;
            if v <= 0.040_45 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.0722_f64.mul_add(
            lin(c.b()),
            0.2126_f64.mul_add(lin(c.r()), 0.7152 * lin(c.g())),
        )
    }

    /// WCAG contrast ratio between two opaque colours, 1 to 21.
    fn contrast(a: Color32, b: Color32) -> f64 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    /// Raw colours and corner radii in UI files other than this one, counted
    /// at 0.6.0. New code takes them from `theme`; lower these numbers as old
    /// ones are moved over, never raise them.
    const RAW_COLOURS_ALLOWED: usize = 14;
    const RAW_RADII_ALLOWED: usize = 47;

    /// Every `.rs` file under `src/ui`, in subfolders too.
    fn ui_files() -> std::io::Result<Vec<std::path::PathBuf>> {
        let mut dirs = vec![std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/ui")];
        let mut files = Vec::new();
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(dir)? {
                let path = entry?.path();
                if path.is_dir() {
                    dirs.push(path);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    files.push(path);
                }
            }
        }
        Ok(files)
    }

    /// The longest a UI file may be (plan 0.7 item 3). Lower it as files
    /// shrink, never raise it: split a file that grows past it.
    const LONGEST_UI_FILE: usize = 1500;

    #[test]
    fn ui_files_stay_short() -> std::io::Result<()> {
        for path in ui_files()? {
            let lines = std::fs::read_to_string(&path)?.lines().count();
            assert!(
                lines <= LONGEST_UI_FILE,
                "{} has {lines} lines (most allowed {LONGEST_UI_FILE}): split it",
                path.display()
            );
        }
        Ok(())
    }

    #[test]
    fn ui_files_take_colours_and_radii_from_theme() -> std::io::Result<()> {
        let (mut colours, mut radii) = (0, 0);
        for path in ui_files()? {
            if path.components().any(|c| c.as_os_str() == "theme") {
                continue;
            }
            let text = std::fs::read_to_string(&path)?;
            colours += text.matches("Color32::from_rgb(").count();
            radii += text
                .match_indices("corner_radius(")
                .filter(|(at, m)| {
                    text[at + m.len()..]
                        .chars()
                        .next()
                        .is_some_and(|c| c.is_ascii_digit())
                })
                .count();
        }
        assert!(
            colours <= RAW_COLOURS_ALLOWED,
            "{colours} raw Color32::from_rgb in ui/ (allowed {RAW_COLOURS_ALLOWED}): use a theme colour"
        );
        assert!(
            radii <= RAW_RADII_ALLOWED,
            "{radii} raw corner radii in ui/ (allowed {RAW_RADII_ALLOWED}): use theme::RADIUS_*"
        );
        Ok(())
    }

    #[test]
    fn contrast_matches_known_values() {
        assert!((contrast(Color32::BLACK, Color32::WHITE) - 21.0).abs() < 0.01);
        assert!((contrast(Color32::WHITE, Color32::WHITE) - 1.0).abs() < 0.01);
    }

    /// Body text, secondary text and status colours meet WCAG AA (4.5:1)
    /// on every background text sits on, in both palettes.
    #[test]
    fn text_meets_wcag_aa_in_both_palettes() {
        type Token = (&'static str, fn() -> Color32);
        let texts: [Token; 7] = [
            ("text", text),
            ("text_soft", text_soft),
            ("muted", muted),
            ("good", good),
            ("warn", warn),
            ("error", error),
            ("info", info),
        ];
        let grounds: [Token; 5] = [
            ("bg", bg),
            ("sidebar_bg", sidebar_bg),
            ("surface", surface),
            ("surface_hover", surface_hover),
            ("sunken", sunken),
        ];
        let mut failures = Vec::new();
        for light in [false, true] {
            FORCE_LIGHT.set(Some(light));
            for (t_name, t) in texts {
                for (g_name, g) in grounds {
                    let ratio = contrast(t(), g());
                    if ratio < 4.5 {
                        failures.push(format!(
                            "{} {t_name} on {g_name}: {ratio:.2}",
                            if light { "light" } else { "dark" }
                        ));
                    }
                }
            }
            // Headings also read on the selected row.
            let ratio = contrast(text(), surface_highest());
            if ratio < 4.5 {
                failures.push(format!("text on surface_highest: {ratio:.2}"));
            }
        }
        FORCE_LIGHT.set(None);
        assert!(failures.is_empty(), "{failures:#?}");
        // White on the deep fills that carry white labels.
        assert!(contrast(Color32::WHITE, GOOD_DEEP) >= 4.5);
    }

    /// The phone popup's Manage button once sat flush against its own edges.
    #[test]
    fn buttons_keep_their_padding_in_popups() {
        let ctx = egui::Context::default();
        apply(&ctx, false, false);
        let mut widths = (0.0, 0.0);
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            widths.0 = secondary_button(ui, "Manage").rect.width();
            egui::containers::menu::menu_style(ui.style_mut());
            widths.1 = secondary_button(ui, "Manage").rect.width();
            // The popup's own rows keep egui's tighter padding.
            assert!(ui.spacing().button_padding.x < 3.0);
        });
        output.textures_delta.clear();
        // Popups drop the button's outline, which is worth a pixel a side;
        // losing the padding took off more than twenty.
        assert!(widths.0 > 0.0);
        assert!((widths.0 - widths.1).abs() <= 2.5, "{widths:?}");
    }

    #[test]
    fn formats_sizes_and_times() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(1536), "1.5 KB");
        assert_eq!(format_time(65.4), "1:05");
        assert_eq!(format_time(3725.0), "1:02:05");
        assert_eq!(format_time(-3.0), "0:00");
    }

    #[test]
    fn placeholder_colours_are_stable() {
        assert_eq!(title_colors("Sintel"), title_colors("Sintel"));
        assert_ne!(title_colors("Sintel"), title_colors("Cosmos Laundromat"));
    }
}
