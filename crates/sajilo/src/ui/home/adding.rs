//! Titles on their way in: a small card each, with its poster and how many of
//! its episodes are there.

use eframe::egui::{Align, FontId, Layout, Rect, RichText, Sense, Ui, UiBuilder, pos2, vec2};
use torrent::controller::{AddingView, Command, Snapshot};

use super::{Action, Icon, auto_fill, column_left, fit, icons, theme};
use crate::ui::i18n::{t, tf};

const HEIGHT: f32 = 88.0;
const PAD: f32 = 12.0;
const GAP: f32 = 16.0;
/// A 2:3 poster as tall as the card inside its padding.
const POSTER_W: f32 = (HEIGHT - 2.0 * PAD) * 2.0 / 3.0;

/// A card for each title being added, the first few of many.
pub(in crate::ui) fn adding(ui: &mut Ui, snap: &Snapshot, width: f32, actions: &mut Vec<Action>) {
    const MOST: usize = 6;
    let shown = snap.adding.len().min(MOST);
    if shown == 0 {
        return;
    }
    // Room for three, so one card alone isn't stretched across the page.
    let (columns, card_w) = auto_fill(width, 320.0, GAP, 3);
    let rows = shown.div_ceil(columns);
    #[expect(clippy::cast_precision_loss, reason = "a few rows")]
    let height = (rows as f32).mul_add(HEIGHT + GAP, -GAP);
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    for (i, view) in snap.adding.iter().take(MOST).enumerate() {
        #[expect(clippy::cast_precision_loss, reason = "a few rows")]
        let y = ((i / columns) as f32).mul_add(HEIGHT + GAP, rect.top());
        let x = column_left(rect.left(), i % columns, card_w, GAP);
        let at = Rect::from_min_size(pos2(x, y), vec2(card_w, HEIGHT));
        card(ui, view, at, actions);
    }
    let more = snap.adding.len() - shown;
    if more > 0 {
        let text = tf(format!("+{more} more"));
        ui.label(RichText::new(text).size(13.0).color(theme::muted()));
    }
}

/// How far a title is, in words and from 0 to 1.
fn progress(view: &AddingView) -> (String, f32) {
    if view.total <= 1 {
        return (t("Looking for people who share it…").to_owned(), 0.0);
    }
    #[expect(clippy::cast_precision_loss, reason = "episode counts")]
    let fraction = view.ready as f32 / view.total as f32;
    let text = format!("{} of {} episodes added", view.ready, view.total);
    (tf(text), fraction)
}

fn card(ui: &mut Ui, view: &AddingView, rect: Rect, actions: &mut Vec<Action>) {
    let id = ui.scope_id().with(("adding", &view.name));
    let mut fill = theme::surface();
    if let Some(title) = &view.title {
        let response = ui.interact(rect, id, Sense::click());
        let response = crate::ui::access::button(response, &view.name)
            .on_hover_cursor(eframe::egui::CursorIcon::PointingHand);
        if response.hovered() {
            fill = theme::surface_hover();
        }
        if response.clicked() {
            actions.push(Action::OpenLibraryTitle(title.clone()));
        }
    }
    ui.painter().rect_filled(rect, theme::RADIUS_LG, fill);
    let inner = rect.shrink(PAD);
    let poster = Rect::from_min_size(inner.min, vec2(POSTER_W, inner.height()));
    theme::cover_or_colors(
        ui,
        view.poster_url.as_deref(),
        poster,
        2.0 / 3.0,
        theme::RADIUS_XS,
        theme::title_colors(&view.name),
    );
    let mut right = inner.right();
    if let Some(title) = &view.title {
        let at = Rect::from_min_max(pos2(right - 32.0, inner.top()), inner.right_bottom());
        let mut side = ui.new_child(
            UiBuilder::new()
                .id_salt(id.with("stop"))
                .max_rect(at)
                .layout(Layout::right_to_left(Align::Center)),
        );
        side.spacing_mut().button_padding = vec2(4.0, 4.0);
        let stop = theme::Btn::new(&icons::icon(Icon::X), theme::Kind::Quiet)
            .size(theme::Size::Chip)
            .show(&mut side)
            .on_hover_text(t("Stop adding"));
        if stop.clicked() {
            actions.push(Action::Send(Command::StopAdding(title.clone())));
        }
        right = stop.rect.left() - 10.0;
    }
    let left = poster.right() + 14.0;
    let text_w = (right - left).max(40.0);
    let name_font = FontId::new(15.0, theme::semibold());
    if let Some(name) = fit(ui, &view.name, name_font, theme::text(), text_w) {
        let at = pos2(left, inner.top() + 2.0);
        ui.painter().galley(at, name, theme::text());
    }
    let (words, fraction) = progress(view);
    let fraction = ui
        .ctx()
        .animate_value_with_time(id.with("line"), fraction, 0.3);
    let line = Rect::from_min_size(pos2(left, inner.top() + 25.0), vec2(text_w, 14.0));
    theme::dot_line(ui, line, fraction, theme::text());
    if let Some(words) = fit(
        ui,
        &words,
        FontId::proportional(13.0),
        theme::muted(),
        text_w,
    ) {
        let at = pos2(left, inner.top() + 45.0);
        ui.painter().galley(at, words, theme::muted());
    }
}
