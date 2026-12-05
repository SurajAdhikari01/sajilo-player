//! Discover page: your library, your add-ons' catalogs and TMDB, in one place.
//!
//! Rows to browse: what you have, then each add-on catalog, then TMDB's trending
//! and popular titles. Titles you already have are marked wherever they appear.
//! Searching is on the Search page.

use std::collections::HashSet;

use eframe::egui::{self, Align2, Color32, FontId, Rect, RichText, Ui, vec2};
use torrent::controller::{Snapshot, TitleView};
use torrent::discovery::TitleCard;
use torrent::indexer::aggregate::words;
use torrent::library::TitleKind;

use super::Action;
use super::icons::{self, Icon};
use super::theme::{self, MARGIN, MUTED};
use super::{carousel, library, posters, widgets};

/// Space between posters in a row.
const GAP: f32 = 16.0;

/// Library titles shown in the "Your library" row, at most.
const LIBRARY_ROW: usize = 30;

/// What makes two cards the same title, across sources whose ids differ.
#[derive(PartialEq, Eq, Hash)]
struct Same {
    series: bool,
    name: Vec<String>,
    year: Option<u16>,
}

impl Same {
    fn of(card: &TitleCard) -> Self {
        Self {
            series: card.kind == TitleKind::Series,
            name: words(&card.name),
            year: card.year,
        }
    }
}

/// Titles seen so far, matched by id or by kind, name and year; built from the
/// library, it marks cards the viewer already has.
#[derive(Default)]
pub struct Owned {
    ids: HashSet<String>,
    titles: HashSet<Same>,
}

impl Owned {
    pub fn new(titles: &[TitleView]) -> Self {
        let mut owned = Self::default();
        for title in titles {
            owned.insert(&library::card_of(title));
        }
        owned
    }

    pub fn insert(&mut self, card: &TitleCard) {
        self.ids.insert(card.id.clone());
        self.titles.insert(Same::of(card));
    }

    pub fn has(&self, card: &TitleCard) -> bool {
        self.ids.contains(&card.id) || self.titles.contains(&Same::of(card))
    }
}

pub fn show(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    let owned = Owned::new(&snap.titles);
    ui.add_space(28.0);
    ui.horizontal(|ui| {
        ui.add_space(MARGIN);
        ui.vertical(|ui| {
            ui.label(RichText::new("Discover").size(40.0).strong());
            ui.label(
                RichText::new("Films and series from TMDB, your add-ons and your library. Open one to see every way to watch it.")
                    .size(15.0)
                    .color(MUTED),
            );
        });
    });
    ui.add_space(12.0);
    rows(ui, snap, &owned, actions);
    ui.add_space(40.0);
}

/// The rows: library, add-on catalogs, then TMDB.
fn rows(ui: &mut Ui, snap: &Snapshot, owned: &Owned, actions: &mut Vec<Action>) {
    let mut library: Vec<&TitleView> = snap.titles.iter().collect();
    library.sort_by_key(|t| std::cmp::Reverse(t.last_watched_at.max(t.added_at)));
    let library: Vec<TitleCard> = library
        .into_iter()
        .take(LIBRARY_ROW)
        .map(library::card_of)
        .collect();
    // Everything in this row is owned, so it isn't marked.
    row(ui, "Your library", &library, &Owned::default(), actions);

    // A title already shown in an earlier add-on or TMDB row is left out of later ones.
    let mut ids = HashSet::new();
    let mut seen = HashSet::new();
    let prefs = &snap.settings.discover_rows;
    let shelves = prefs.arrange(snap.addon_shelves.iter().chain(&snap.discover.shelves));
    let shown: Vec<&str> = shelves.iter().map(|(h, _)| h.as_str()).collect();
    for (index, (heading, cards)) in shelves.iter().enumerate() {
        let cards: Vec<TitleCard> = cards
            .iter()
            .filter(|c| ids.insert(c.id.clone()) && seen.insert(Same::of(c)))
            .cloned()
            .collect();
        if cards.is_empty() {
            continue;
        }
        let place = (index > 0, index + 1 < shown.len());
        if let Some(change) = row_controls(ui, heading, place) {
            let mut settings = snap.settings.clone();
            match change {
                RowChange::Up => settings.discover_rows.move_row(&shown, heading, true),
                RowChange::Down => settings.discover_rows.move_row(&shown, heading, false),
                RowChange::Hide => settings.discover_rows.hide(heading),
            }
            actions.push(Action::UpdateSettings(settings));
        }
        cards_row(ui, heading, &cards, owned, actions);
    }
    if !prefs.hidden.is_empty() {
        ui.horizontal(|ui| {
            ui.add_space(MARGIN);
            let count = prefs.hidden.len();
            ui.label(
                RichText::new(if count == 1 {
                    "1 row hidden.".to_owned()
                } else {
                    format!("{count} rows hidden.")
                })
                .color(MUTED),
            );
            if ui
                .button(icons::with_label(Icon::Eye, "Show them"))
                .clicked()
            {
                let mut settings = snap.settings.clone();
                settings.discover_rows.hidden.clear();
                actions.push(Action::UpdateSettings(settings));
            }
        });
        ui.add_space(10.0);
    }

    if let Some(error) = &snap.discover.error {
        note(ui, error);
    }
    if snap.discover.loading {
        ui.horizontal(|ui| {
            ui.add_space(MARGIN);
            ui.spinner();
            ui.label(RichText::new("Loading TMDB…").color(MUTED));
        });
    }
    let no_tmdb = snap.settings.tmdb_api_key.trim().is_empty()
        && snap.discover.shelves.is_empty()
        && !snap.discover.loading
        && snap.discover.error.is_none();
    if no_tmdb && snap.addon_shelves.is_empty() {
        note(
            ui,
            "Nothing to browse yet. Add a TMDB key or a Stremio add-on with a catalog in Settings.",
        );
    }
}

/// A change the viewer asked of a row.
enum RowChange {
    Up,
    Down,
    Hide,
}

/// A row's heading with buttons to move it up or down, or hide it, which show
/// while the pointer is over the heading; `place` says whether it can go up
/// and down.
fn row_controls(ui: &mut Ui, heading: &str, place: (bool, bool)) -> Option<RowChange> {
    let mut change = None;
    let id = ui.make_persistent_id(("row controls", heading));
    let near = ui.ctx().data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    let shown = ui.ctx().animate_bool_with_time(id, near, 0.15);
    let row = ui.horizontal(|ui| {
        ui.add_space(MARGIN);
        ui.label(RichText::new(heading).size(24.0));
        ui.add_space(8.0);
        let (up, down) = place;
        for (icon, enabled, tip, what) in [
            (Icon::ChevronUp, up, "Move this row up", RowChange::Up),
            (
                Icon::ChevronDown,
                down,
                "Move this row down",
                RowChange::Down,
            ),
            (Icon::EyeOff, true, "Hide this row", RowChange::Hide),
        ] {
            let color = MUTED.gamma_multiply(shown);
            let button =
                egui::Button::new(RichText::new(icons::icon(icon)).color(color)).frame(false);
            if ui
                .add_enabled(enabled && shown > 0.5, button)
                .on_hover_text(tip)
                .clicked()
            {
                change = Some(what);
            }
        }
    });
    let near_now = ui.rect_contains_pointer(row.response.rect.expand2(vec2(0.0, 6.0)));
    ui.ctx().data_mut(|d| d.insert_temp(id, near_now));
    ui.add_space(10.0);
    change
}

fn row(ui: &mut Ui, heading: &str, cards: &[TitleCard], owned: &Owned, actions: &mut Vec<Action>) {
    if cards.is_empty() {
        return;
    }
    widgets::section_header(ui, heading, None);
    cards_row(ui, heading, cards, owned, actions);
}

fn cards_row(
    ui: &mut Ui,
    heading: &str,
    cards: &[TitleCard],
    owned: &Owned,
    actions: &mut Vec<Action>,
) {
    let width = posters::row_width(ui.available_width(), GAP);
    carousel::show(ui, ("discover", heading), GAP, width * 0.75, |ui| {
        for card in cards {
            poster(ui, heading, card, width, owned, actions);
        }
    });
    ui.add_space(22.0);
}

/// A poster that opens the title, with a check on titles already in the library.
pub fn poster(
    ui: &mut Ui,
    row: &str,
    card: &TitleCard,
    width: f32,
    owned: &Owned,
    actions: &mut Vec<Action>,
) {
    let response = posters::sized(ui, row, card, width);
    if owned.has(card) {
        let image = response.rect;
        let badge = Rect::from_min_size(image.right_top() + vec2(-34.0, 8.0), vec2(26.0, 26.0));
        let painter = ui.painter();
        painter.circle_filled(badge.center(), 13.0, theme::GOOD_DEEP);
        painter.text(
            badge.center(),
            Align2::CENTER_CENTER,
            icons::icon(Icon::Check),
            FontId::proportional(15.0),
            Color32::WHITE,
        );
    }
    if response.clicked() {
        actions.push(Action::OpenTitle(Box::new(card.clone())));
    }
}

fn note(ui: &mut Ui, text: &str) {
    ui.horizontal(|ui| {
        ui.add_space(MARGIN);
        ui.label(RichText::new(text).color(MUTED));
    });
}
