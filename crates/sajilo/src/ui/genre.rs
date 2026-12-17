//! A genre's page: its popular films and series, from TMDB.

use eframe::egui::{RichText, Ui};
use torrent::controller::Snapshot;
use torrent::discovery::TitleCard;

use super::Action;
use super::icons::{self, Icon};
use super::theme::{self, MARGIN};

pub fn show(ui: &mut Ui, snap: &Snapshot, name: &str, actions: &mut Vec<Action>) {
    let genre = &snap.genre;
    ui.add_space(24.0);
    ui.horizontal(|ui| {
        ui.add_space(MARGIN);
        ui.label(RichText::new(name).size(28.0).strong());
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
    row(ui, "Films", &genre.films, actions);
    row(ui, "Series", &genre.series, actions);
    if !genre.loading && genre.films.is_empty() && genre.series.is_empty() {
        ui.add_space(20.0);
        ui.horizontal(|ui| {
            ui.add_space(MARGIN);
            ui.label(
                RichText::new("Nothing found in this genre. Your connection or TMDB may be down.")
                    .color(theme::muted()),
            );
        });
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.add_space(MARGIN);
            if theme::secondary_button(ui, "Try again").clicked() {
                actions.push(Action::OpenGenre(name.to_owned()));
            }
        });
    }
    ui.add_space(30.0);
}

fn row(ui: &mut Ui, heading: &str, cards: &[TitleCard], actions: &mut Vec<Action>) {
    if cards.is_empty() {
        return;
    }
    ui.add_space(22.0);
    super::widgets::section_header(ui, heading, None);
    super::carousel::show(ui, ("genre", heading), 18.0, 120.0, |ui| {
        for card in cards {
            if super::posters::sized(ui, heading, card, super::posters::WIDTH).clicked() {
                actions.push(Action::OpenTitle(Box::new(card.clone())));
            }
        }
    });
}
