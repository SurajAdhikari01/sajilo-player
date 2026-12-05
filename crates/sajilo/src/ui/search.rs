//! Search page: films and series from your library, TMDB and your add-ons'
//! catalogs, for what's typed in the search field at the top of the window.
//! Library matches show as you type; TMDB and add-ons are asked once typing
//! pauses, or on Enter. Opening a title shows its episodes, and for each one
//! every way to watch it: copies on disk, add-on streams and torrents.

use std::time::{Duration, Instant};

use eframe::egui::{RichText, Ui};
use torrent::controller::Snapshot;
use torrent::discovery::TitleCard;
use torrent::indexer::aggregate::words;

use super::Action;
use super::discover::Owned;
use super::icons::{self, Icon};
use super::library;
use super::theme::{self, MARGIN, MUTED};

/// Widest the results column grows.
const MAX_WIDTH: f32 = 1200.0;

/// How long typing pauses before TMDB and add-ons are asked.
const PAUSE: Duration = Duration::from_millis(450);

/// What the viewer typed in the search field, and when.
#[derive(Default)]
pub struct State {
    pub query: String,
    /// When the query last changed and hasn't been sent since.
    pending: Option<Instant>,
}

impl State {
    /// The query changed; it is sent once typing pauses.
    pub fn typed(&mut self) {
        self.pending = Some(Instant::now());
    }

    /// The query to send now, if any: at once when `now` is set (Enter),
    /// else once typing has paused.
    pub fn due(&mut self, now: bool) -> Option<String> {
        let typed = self.pending?;
        if !now && typed.elapsed() < PAUSE {
            return None;
        }
        self.pending = None;
        let query = self.query.trim();
        (!query.is_empty()).then(|| query.to_owned())
    }

    /// Whether a query is waiting for typing to pause.
    pub const fn waiting(&self) -> bool {
        self.pending.is_some()
    }
}

pub fn show(ui: &mut Ui, snap: &Snapshot, state: &State, actions: &mut Vec<Action>) {
    let width = 2.0f32.mul_add(-MARGIN, ui.available_width()).min(MAX_WIDTH);
    let indent = ((ui.available_width() - width) / 2.0).max(MARGIN);
    ui.add_space(28.0);
    ui.horizontal(|ui| {
        ui.add_space(indent);
        ui.vertical(|ui| {
            ui.set_width(width);
            let query = state.query.trim();
            if query.is_empty() {
                ui.label(RichText::new("Search").size(30.0).strong());
                ui.label(
                    RichText::new("Type a film or series in the search field above, or press / to jump to it. Your library, TMDB and your add-ons are searched together.")
                        .size(14.0)
                        .color(MUTED),
                );
            } else {
                ui.label(RichText::new(format!("Results for “{query}”")).size(30.0).strong());
                titles(ui, snap, state, width, actions);
            }
            ui.add_space(40.0);
        });
    });
}

/// Library titles whose name has every word of `query`, as typed, then what
/// TMDB and add-ons found, without repeats.
fn found(snap: &Snapshot, query: &str) -> Vec<TitleCard> {
    let search = &snap.title_search;
    let wanted = words(query);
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

/// The titles found, as posters.
fn titles(ui: &mut Ui, snap: &Snapshot, state: &State, width: f32, actions: &mut Vec<Action>) {
    let search = &snap.title_search;
    let cards = found(snap, &state.query);
    let busy = search.loading || state.waiting();
    ui.add_space(12.0);
    ui.horizontal_wrapped(|ui| {
        if busy {
            ui.spinner();
            ui.label(RichText::new("Searching…").color(MUTED));
        } else {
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

    for row in cards.chunks(per_row) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for card in row {
                let response = super::posters::sized(ui, "titles", card, super::posters::WIDTH);
                let button_rect = eframe::egui::Rect::from_center_size(
                    response.rect.center_top()
                        + eframe::egui::vec2(0.0, super::posters::WIDTH * 0.75),
                    eframe::egui::vec2(40.0, 40.0),
                );
                let hovered = ui.rect_contains_pointer(response.rect);
                let mut played = false;
                if hovered {
                    let play = ui.interact(
                        button_rect,
                        ui.scope_id().with(("quick-play", &card.id)),
                        eframe::egui::Sense::click(),
                    );
                    ui.painter()
                        .circle_filled(button_rect.center(), 20.0, theme::ACCENT);
                    ui.painter().text(
                        button_rect.center(),
                        eframe::egui::Align2::CENTER_CENTER,
                        icons::icon(Icon::Play),
                        eframe::egui::FontId::proportional(20.0),
                        eframe::egui::Color32::WHITE,
                    );
                    if play.on_hover_text("Play best stream").clicked() {
                        actions.push(Action::QuickPlay(Box::new(card.clone())));
                        played = true;
                    }
                }
                if response.clicked()
                    && !played
                    && !ui.input(|i| {
                        i.pointer
                            .interact_pos()
                            .is_some_and(|p| button_rect.contains(p))
                    })
                {
                    actions.push(Action::OpenTitle(Box::new(card.clone())));
                }
            }
        });
        ui.add_space(gap);
    }
    if !busy && cards.is_empty() {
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
