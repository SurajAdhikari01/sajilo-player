//! A genre's page: its popular films and series, from TMDB.

use crate::ui::i18n::t;
use eframe::egui::{RichText, Ui};
use torrent::controller::Snapshot;
use torrent::discovery::TitleCard;
use torrent::library::TitleKind;

use super::Action;
use super::filters::{self, Filter, Hit};
use super::icons::{self, Icon};
use super::theme::{self, MARGIN};

pub fn show(ui: &mut Ui, snap: &Snapshot, name: &str, actions: &mut Vec<Action>) {
    let genre = &snap.genre;
    ui.add_space(24.0);
    ui.horizontal(|ui| {
        ui.add_space(MARGIN);
        ui.label(RichText::new(t(name)).size(28.0).strong());
        if genre.loading {
            ui.spinner();
        }
    });
    if genre.name != name {
        return;
    }
    if let Some(error) = &genre.error {
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            ui.add_space(MARGIN);
            ui.label(
                RichText::new(icons::with_label(Icon::TriangleAlert, error)).color(theme::error()),
            );
        });
        return;
    }
    let hits: Vec<Hit> = genre
        .films
        .iter()
        .chain(&genre.series)
        .map(|card| Hit {
            mine: snap.titles.iter().any(|t| t.id == card.id),
            card: card.clone(),
        })
        .collect();
    if !hits.is_empty() {
        let id = ui.scope_id().with(("genre-filter", name));
        let mut filter: Filter = ui.data(|d| d.get_temp(id)).unwrap_or_default();
        ui.add_space(16.0);
        ui.horizontal(|ui| {
            ui.add_space(MARGIN);
            ui.vertical(|ui| filters::bar(ui, id, &hits, 0, &mut filter));
        });
        let kept = filter.apply(&hits);
        let (movies, series): (Vec<&TitleCard>, Vec<&TitleCard>) = kept
            .iter()
            .map(|h| &h.card)
            .partition(|c| c.kind == TitleKind::Movie);
        row(ui, t("Movies"), &movies, actions);
        row(ui, t("Series"), &series, actions);
        if kept.is_empty() {
            filters::nothing_fits(ui, &mut filter);
        }
        ui.data_mut(|d| d.insert_temp(id, filter));
    }
    if !genre.loading && genre.films.is_empty() && genre.series.is_empty() {
        ui.add_space(20.0);
        ui.horizontal(|ui| {
            ui.add_space(MARGIN);
            ui.label(
                RichText::new(t(
                    "Nothing found in this genre. Your connection or TMDB may be down.",
                ))
                .color(theme::muted()),
            );
        });
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.add_space(MARGIN);
            if theme::secondary_button(ui, t("Try again")).clicked() {
                actions.push(Action::OpenGenre(name.to_owned()));
            }
        });
    }
    ui.add_space(30.0);
}

fn row(ui: &mut Ui, heading: &str, cards: &[&TitleCard], actions: &mut Vec<Action>) {
    if cards.is_empty() {
        return;
    }
    ui.add_space(22.0);
    super::widgets::section_header(ui, heading, None);
    super::carousel::show(ui, ("genre", heading), 18.0, 120.0, |ui| {
        for card in cards {
            let response = super::posters::sized(ui, heading, card, super::posters::WIDTH);
            if super::detail::peek_button(ui, &response) {
                actions.push(Action::Peek(Box::new((*card).clone())));
            } else if response.clicked() {
                actions.push(Action::OpenTitle(Box::new((*card).clone())));
            }
        }
    });
}
