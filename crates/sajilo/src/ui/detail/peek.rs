//! A title's details over the page being browsed: what it is, its trailer, Play
//! and the lists, without leaving the row it was found in.

use crate::ui::i18n::t;
use eframe::egui::{self, Align2, Color32, Rect, Sense, Ui, vec2};
use torrent::controller::{Command, Snapshot};
use torrent::discovery::TitleCard;
use torrent::library::Title;

use super::{Action, Hero, facts, title_actions};
use crate::ui::icons::{self, Icon};
use crate::ui::theme;

const WIDTH: f32 = 600.0;
const PAD: f32 = 22.0;
/// Left free above and below the panel.
const EDGES: f32 = 64.0;
/// What the words and buttons under the picture usually take.
const WORDS: f32 = 300.0;

/// The title to show: what the card says at once, all of it when it has loaded.
fn title_of(snap: &Snapshot, card: &TitleCard) -> Title {
    snap.detail
        .title
        .as_ref()
        .filter(|_| snap.detail.id == card.id)
        .cloned()
        .unwrap_or_else(|| card.to_title())
}

/// Draws the panel. False once it should close.
pub fn peek(
    ctx: &egui::Context,
    snap: &Snapshot,
    card: &TitleCard,
    actions: &mut Vec<Action>,
) -> bool {
    let title = title_of(snap, card);
    let modal = egui::Modal::new(egui::Id::NULL.with("title-peek"))
        .frame(
            egui::Frame::new()
                .fill(theme::surface())
                .stroke(egui::Stroke::new(1.0, theme::border()))
                .corner_radius(theme::RADIUS_LG),
        )
        .show(ctx, |ui| {
            let screen = ctx.content_rect();
            ui.set_width(WIDTH.min(screen.width() - 48.0));
            ui.spacing_mut().item_spacing.y = 0.0;
            // Without the minimum a new window's 400 points would hide the buttons.
            let tall = screen.height() - EDGES;
            egui::ScrollArea::vertical()
                .max_height(tall)
                .min_scrolled_height(tall)
                .show(ui, |ui| contents(ui, snap, card, &title, actions))
                .inner
        });
    !(modal.should_close() || modal.inner)
}

/// True when the panel was closed or something in it leads elsewhere.
fn contents(
    ui: &mut Ui,
    snap: &Snapshot,
    card: &TitleCard,
    title: &Title,
    actions: &mut Vec<Action>,
) -> bool {
    let meta = title.metadata.clone().unwrap_or_default();
    let width = ui.available_width();
    // In a short window the picture gives way, so Play shows without scrolling.
    let room = ui.ctx().content_rect().height() - EDGES - WORDS;
    let (band, _) = ui.allocate_exact_size(
        vec2(width, room.max(110.0).min(width * 0.42)),
        Sense::hover(),
    );
    let art = meta.backdrop_url.as_deref().or(meta.poster_url.as_deref());
    let colors = theme::title_colors(&title.name);
    theme::cover_or_colors(ui, art, band, 16.0 / 9.0, theme::RADIUS_LG, colors);
    let fade = Rect::from_min_max(band.left_center(), band.max);
    theme::vertical_gradient(ui, fade, Color32::TRANSPARENT, theme::surface());

    let mut done = close_button(ui, band);
    let before = actions.len();
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(22, 0))
        .show(ui, |ui| {
            ui.set_width(2.0f32.mul_add(-PAD, width));
            ui.add(
                egui::Label::new(
                    theme::display(&title.name, 26.0, theme::bold()).color(theme::text()),
                )
                .wrap(),
            );
            ui.add_space(8.0);
            facts(ui, title, &meta, (&snap.detail, &[]), actions);
            // A genre leads to its own page.
            done |= actions.len() > before;
            if !meta.overview.is_empty() {
                ui.add_space(14.0);
                theme::expandable_text(ui, &meta.overview, 14.5, theme::text_soft(), 4);
            }
            ui.add_space(20.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(10.0, 10.0);
                let playable = !snap.active_profile.kids_safe
                    || torrent::metadata::kids_allowed(meta.certification.as_deref(), &meta.genres);
                if playable
                    && theme::primary_button(ui, &icons::with_label(Icon::Play, t("Play")))
                        .clicked()
                {
                    actions.push(Action::QuickPlay(Box::new(card.clone())));
                    done = true;
                }
                if theme::secondary_button(ui, t("More details")).clicked() {
                    actions.push(Action::OpenTitle(Box::new(card.clone())));
                    done = true;
                }
                // The lists act on the loaded title.
                if snap.detail.id == card.id && snap.detail.title.is_some() {
                    let hero = Hero {
                        snap,
                        title,
                        shuffling: snap.shuffling.as_deref() == Some(title.id.as_str()),
                        can_fix_match: false,
                        playable,
                    };
                    title_actions(ui, &hero, &meta, actions);
                }
            });
            ui.add_space(PAD);
        });
    done
}

fn close_button(ui: &Ui, band: Rect) -> bool {
    let rect = Rect::from_center_size(band.right_top() + vec2(-26.0, 26.0), vec2(32.0, 32.0));
    let response = ui
        .interact(rect, ui.scope_id().with("close-peek"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let response = crate::ui::access::button(response, t("Close"));
    let dark = if response.hovered() { 200 } else { 140 };
    let painter = ui.painter();
    painter.circle_filled(rect.center(), 16.0, Color32::from_black_alpha(dark));
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        icons::icon(Icon::X),
        egui::FontId::proportional(16.0),
        Color32::WHITE,
    );
    response.clicked()
}

/// What a poster to browse does: a click opens it, the round button shows its
/// details at the side, and a right click offers the rest.
pub fn card_clicks(ui: &Ui, poster: &egui::Response, card: &TitleCard, actions: &mut Vec<Action>) {
    if peek_button(ui, poster) {
        actions.push(Action::Peek(Box::new(card.clone())));
    } else if poster.clicked() {
        actions.push(Action::OpenTitle(Box::new(card.clone())));
    }
    poster.context_menu(|ui| {
        if ui
            .button(icons::with_label(Icon::Info, t("Details")))
            .clicked()
        {
            actions.push(Action::Peek(Box::new(card.clone())));
            ui.close();
        }
        if ui
            .button(icons::with_label(Icon::Play, t("Play")))
            .clicked()
        {
            actions.push(Action::QuickPlay(Box::new(card.clone())));
            ui.close();
        }
        if ui
            .button(icons::with_label(Icon::Star, t("Add to Watchlist")))
            .clicked()
        {
            actions.push(Action::Send(Command::SaveForLater(Box::new(card.clone()))));
            ui.close();
        }
        ui.separator();
        if ui
            .button(icons::with_label(Icon::EyeOff, t("Not interested")))
            .on_hover_text(t("Leaves it out of what Sajilo suggests"))
            .clicked()
        {
            actions.push(Action::Send(Command::NotInterested(Box::new(card.clone()))));
            ui.close();
        }
    });
}

/// The round button on a poster under the pointer that opens the panel.
fn peek_button(ui: &Ui, poster: &egui::Response) -> bool {
    let rect = Rect::from_center_size(poster.rect.left_top() + vec2(24.0, 24.0), vec2(30.0, 30.0));
    if !(poster.hovered() || poster.has_focus() || ui.rect_contains_pointer(rect)) {
        return false;
    }
    let response = ui
        .interact(rect, poster.id.with("peek"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(t("Details"));
    let response = crate::ui::access::button(response, t("Details"));
    let painter = ui.painter();
    let dark = if response.hovered() { 220 } else { 160 };
    painter.circle_filled(rect.center(), 15.0, Color32::from_black_alpha(dark));
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        icons::icon(Icon::Info),
        egui::FontId::proportional(16.0),
        Color32::WHITE,
    );
    response.clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shows_the_card_until_its_own_details_load() {
        let card = TitleCard {
            id: "tt1".to_owned(),
            name: "Sintel".to_owned(),
            ..TitleCard::default()
        };
        let mut snap = Snapshot::default();
        // Another title's details are still there.
        snap.detail.id = "tt2".to_owned();
        snap.detail.title = Some(Title {
            name: "Other".to_owned(),
            ..Title::default()
        });
        assert_eq!(title_of(&snap, &card).name, "Sintel");
        snap.detail.id = "tt1".to_owned();
        assert_eq!(title_of(&snap, &card).name, "Other");
    }
}
