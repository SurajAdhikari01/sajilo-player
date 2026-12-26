//! Fix match: search for the right title when the match was wrong.

use super::{
    Action, Command, FontId, Icon, Rect, RichText, Sense, Snapshot, Title, TitleKind, Ui, egui,
    icons, pos2, theme, vec2,
};
use crate::ui::i18n::{t, tf};

pub(super) fn fix_match_open_id(id: &str) -> egui::Id {
    egui::Id::NULL.with(("fix-match-open", id))
}

pub(super) fn fix_match_search_id(id: &str) -> egui::Id {
    egui::Id::NULL.with(("fix-match-search", id))
}

pub(super) fn fix_match_pending_id() -> egui::Id {
    egui::Id::NULL.with("fix-match-pending-open")
}

pub(super) fn open_fix_match_modal(ctx: &egui::Context, title: &Title, actions: &mut Vec<Action>) {
    let mut state = super::super::search::State::default();
    state.query.clone_from(&title.name);
    let initial = state.query.trim().to_owned();
    if !initial.is_empty() {
        actions.push(Action::Send(Command::SearchTitles(initial)));
    }
    ctx.data_mut(|d| {
        d.insert_temp(fix_match_open_id(&title.id), true);
        d.insert_temp(fix_match_search_id(&title.id), state);
    });
}

pub(super) fn fix_match_modal(ui: &Ui, snap: &Snapshot, title: &Title, actions: &mut Vec<Action>) {
    let ctx = ui.ctx().clone();
    if let Some(target) = ctx.data(|d| d.get_temp::<String>(fix_match_pending_id()))
        && snap.titles.iter().any(|t| t.id == target)
    {
        ctx.data_mut(|d| {
            d.remove::<String>(fix_match_pending_id());
            d.insert_temp(fix_match_open_id(&title.id), false);
        });
        actions.push(Action::OpenLibraryTitle(target));
        return;
    }

    let open = ctx.data(|d| {
        d.get_temp::<bool>(fix_match_open_id(&title.id))
            .unwrap_or(false)
    });
    if !open {
        return;
    }

    let mut state: super::super::search::State = ctx.data_mut(|d| {
        d.get_temp(fix_match_search_id(&title.id))
            .unwrap_or_default()
    });
    let mut close = false;
    let modal = egui::Modal::new(fix_match_open_id(&title.id).with("modal"))
        .frame(theme::dialog_frame(ui))
        .show(&ctx, |ui| {
            ui.set_min_width(440.0);
            ui.set_max_width(520.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(t("Fix match"))
                        .size(18.0)
                        .strong()
                        .color(theme::text()),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new(icons::icon(Icon::X))
                                    .size(14.0)
                                    .color(theme::muted()),
                            )
                            .frame(false),
                        )
                        .clicked()
                    {
                        close = true;
                    }
                });
            });
            ui.add_space(4.0);
            ui.label(
                RichText::new(tf(format!("Choose the TMDB entry for \"{}\".", title.name)))
                    .size(13.0)
                    .color(theme::muted()),
            );
            ui.add_space(10.0);

            let field = ui.add(
                egui::TextEdit::singleline(&mut state.query)
                    .hint_text(t("Search TMDB by title…"))
                    .desired_width(f32::INFINITY),
            );
            if field.changed() {
                state.typed();
            }
            let entered = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if let Some(query) = state.due(entered) {
                actions.push(Action::Send(Command::SearchTitles(query)));
            } else if state.waiting() {
                ctx.request_repaint_after(std::time::Duration::from_millis(80));
            }
            ui.add_space(10.0);

            let matches: Vec<&torrent::discovery::TitleCard> = snap
                .title_search
                .results
                .iter()
                .filter(|c| c.id.starts_with("tmdb:"))
                .collect();

            if snap.title_search.loading && matches.is_empty() {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(
                        RichText::new(t("Searching…"))
                            .size(13.0)
                            .color(theme::muted()),
                    );
                });
            } else if matches.is_empty() {
                ui.label(
                    RichText::new(t("No matches. Try another name, or add the year."))
                        .size(13.0)
                        .color(theme::muted()),
                );
            } else {
                egui::ScrollArea::vertical()
                    .max_height(340.0)
                    .show(ui, |ui| {
                        for card in matches {
                            if fix_match_row(ui, card).clicked() {
                                actions.push(Action::Send(Command::FixMatch {
                                    title: title.id.clone(),
                                    to: card.id.clone(),
                                    name: card.name.clone(),
                                    year: card.year,
                                }));
                                if snap.titles.iter().any(|t| t.id == card.id) {
                                    actions.push(Action::OpenLibraryTitle(card.id.clone()));
                                    close = true;
                                } else {
                                    ctx.data_mut(|d| {
                                        d.insert_temp(fix_match_pending_id(), card.id.clone());
                                    });
                                }
                            }
                        }
                    });
            }
        });

    if modal.should_close() || close {
        ctx.data_mut(|d| d.insert_temp(fix_match_open_id(&title.id), false));
    } else {
        ctx.data_mut(|d| d.insert_temp(fix_match_search_id(&title.id), state));
    }
}

pub(super) fn fix_match_row(ui: &mut Ui, card: &torrent::discovery::TitleCard) -> egui::Response {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(vec2(width, 64.0), Sense::click());
    let response = crate::ui::access::button(response, &card.name);
    if response.hovered() {
        ui.painter()
            .rect_filled(rect, theme::RADIUS_SM, theme::surface_highest());
    }
    let poster_rect = Rect::from_min_size(rect.min + vec2(6.0, 4.0), vec2(38.0, 56.0));
    if let Some(url) = card.poster.as_deref().and_then(crate::artwork::uri) {
        egui::Image::new(url)
            .corner_radius(theme::RADIUS_XS)
            .paint_at(ui, poster_rect);
    } else {
        ui.painter()
            .rect_filled(poster_rect, theme::RADIUS_XS, theme::surface_highest());
    }
    let text_left = poster_rect.right() + 12.0;
    ui.painter().text(
        pos2(text_left, rect.center().y - 9.0),
        egui::Align2::LEFT_CENTER,
        &card.name,
        FontId::proportional(14.0),
        theme::text(),
    );
    let kind = match card.kind {
        TitleKind::Movie => t("Movie"),
        TitleKind::Series => t("Series"),
    };
    let sub = card
        .year
        .map_or_else(|| kind.to_owned(), |y| format!("{kind} · {y}"));
    ui.painter().text(
        pos2(text_left, rect.center().y + 10.0),
        egui::Align2::LEFT_CENTER,
        sub,
        FontId::proportional(12.0),
        theme::muted(),
    );
    response
}
