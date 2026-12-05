//! Search page: films and series from TMDB, your add-ons' catalogs and your
//! library. Opening one shows its episodes, and for each one every way to watch
//! it: copies on disk, add-on streams and torrents from your indexers.

use eframe::egui::{self, Align, Color32, FontId, Layout, RichText, TextEdit, Ui, vec2};
use torrent::controller::{Command, Snapshot};
use torrent::discovery::TitleCard;
use torrent::indexer::aggregate::words;

use super::Action;
use super::discover::{Owned, poster};
use super::icons::{self, Icon};
use super::library;
use super::theme::{self, ACCENT, MARGIN, MUTED, SURFACE};

/// Widest the results column grows.
const MAX_WIDTH: f32 = 1200.0;

/// What the viewer typed.
#[derive(Default)]
pub struct State {
    pub query: String,
}

pub fn show(ui: &mut Ui, snap: &Snapshot, state: &mut State, actions: &mut Vec<Action>) {
    let width = 2.0f32.mul_add(-MARGIN, ui.available_width()).min(MAX_WIDTH);
    let indent = ((ui.available_width() - width) / 2.0).max(MARGIN);
    ui.add_space(28.0);
    ui.horizontal(|ui| {
        ui.add_space(indent);
        ui.vertical(|ui| {
            ui.set_width(width);
            ui.label(RichText::new("Search").size(30.0).strong());
            titles(ui, snap, state, width, actions);
            ui.add_space(40.0);
        });
    });
}

/// Library titles whose name has every word of `query`, then what TMDB and
/// add-ons found, without repeats.
fn found(snap: &Snapshot) -> Vec<TitleCard> {
    let search = &snap.title_search;
    if search.query.is_empty() {
        return Vec::new();
    }
    let wanted = words(&search.query);
    let mut cards: Vec<TitleCard> = snap
        .titles
        .iter()
        .map(library::card_of)
        .filter(|c| {
            let name = words(&c.name);
            !wanted.is_empty() && wanted.iter().all(|w| name.contains(w))
        })
        .collect();
    let mut seen = Owned::default();
    for card in &cards {
        seen.insert(card);
    }
    for card in &search.results {
        if !seen.has(card) {
            seen.insert(card);
            cards.push(card.clone());
        }
    }
    cards
}

/// The search field and the titles found, as posters.
fn titles(ui: &mut Ui, snap: &Snapshot, state: &mut State, width: f32, actions: &mut Vec<Action>) {
    let search = &snap.title_search;
    let cards = found(snap);
    ui.label(
        RichText::new("Films and series from TMDB, your add-ons and your library. Open one to see its episodes, with the torrents and streams for each.")
            .size(14.0)
            .color(MUTED),
    );
    ui.add_space(18.0);
    let submit = query_bar(ui, &mut state.query, "Search for a film or series…", width);
    if submit && !state.query.trim().is_empty() {
        actions.push(Action::Send(Command::SearchTitles(state.query.clone())));
    }
    ui.add_space(12.0);
    ui.horizontal_wrapped(|ui| {
        if search.loading {
            ui.spinner();
            ui.label(RichText::new("Searching…").color(MUTED));
        } else if !search.query.is_empty() {
            let n = cards.len();
            ui.label(RichText::new(format!("{n} title{}", plural(n))).color(MUTED));
        }
        for (name, why) in &search.failures {
            ui.label(
                RichText::new(icons::with_label(
                    Icon::TriangleAlert,
                    &format!("{name} failed"),
                ))
                .size(13.0)
                .color(theme::ERROR),
            )
            .on_hover_text(why);
        }
    });
    if snap.settings.tmdb_api_key.trim().is_empty()
        && !snap
            .addons
            .installed
            .iter()
            .any(|a| a.enabled && a.resources.iter().any(|r| r == "catalog"))
        && search.results.is_empty()
    {
        ui.add_space(8.0);
        ui.label(
            RichText::new("Release builds search TMDB out of the box. Otherwise add a TMDB key or a catalog add-on in Settings.")
                .size(12.5)
                .color(MUTED),
        );
    }
    ui.add_space(14.0);
    let gap = 18.0;
    let per_row = super::posters::per_row(width, gap);
    let owned = Owned::new(&snap.titles);
    for row in cards.chunks(per_row) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for card in row {
                poster(ui, "titles", card, super::posters::WIDTH, &owned, actions);
            }
        });
        ui.add_space(gap);
    }
    if !search.query.is_empty() && !search.loading && cards.is_empty() {
        ui.add_space(30.0);
        ui.vertical_centered(|ui| {
            ui.label(icons::sized(Icon::SearchX, 40.0).color(MUTED));
            ui.label(RichText::new("No titles found").size(18.0));
            ui.label(RichText::new("Try another spelling.").color(MUTED));
        });
    }
}

const fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

/// A search field with a Search button; true when the viewer asked to search.
fn query_bar(ui: &mut Ui, query: &mut String, hint: &str, width: f32) -> bool {
    ui.horizontal(|ui| {
        let field = egui::Frame::new()
            .fill(SURFACE)
            .corner_radius(14)
            .stroke((1.0, Color32::from_white_alpha(14)))
            .inner_margin(egui::Margin::symmetric(16, 0))
            .show(ui, |ui| {
                ui.allocate_ui_with_layout(
                    vec2((width - 150.0).max(200.0), 48.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.label(icons::sized(Icon::Search, 16.0).color(MUTED));
                        ui.add(
                            TextEdit::singleline(query)
                                .hint_text(hint)
                                .frame(egui::Frame::NONE)
                                .font(FontId::proportional(15.0))
                                .desired_width(f32::INFINITY)
                                .min_size(vec2(0.0, 48.0))
                                .align(egui::Align2::LEFT_CENTER),
                        )
                    },
                )
                .inner
            })
            .inner;
        let entered = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let button = egui::Button::new(
            RichText::new("Search")
                .size(15.0)
                .strong()
                .color(Color32::WHITE),
        )
        .fill(ACCENT)
        .corner_radius(14)
        .min_size(vec2(118.0, 48.0));
        ui.add(button).clicked() || entered
    })
    .inner
}
