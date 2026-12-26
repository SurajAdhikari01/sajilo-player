//! The browsing half of Home: recommendations, TMDB's trending and popular
//! titles and each add-on catalog, as rows the viewer can reorder or hide.
//! Titles already in the library are marked wherever they appear. Searching is
//! on the Search page.

use crate::ui::i18n::{t, tf};
use std::collections::HashSet;

use eframe::egui::{self, Align2, Color32, FontId, Rect, RichText, Ui, vec2};
use torrent::controller::{Command, Snapshot, TitleView};
use torrent::discovery::TitleCard;
use torrent::indexer::aggregate::words;
use torrent::library::TitleKind;

use super::Action;
use super::icons::{self, Icon};
use super::theme::{self, MARGIN};
use super::{carousel, library, posters};

/// Space between posters in a row.
const GAP: f32 = 16.0;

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

/// The rows to browse, in the order the viewer arranged them.
pub fn rows(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    let owned = &Owned::new(&snap.titles);
    // A title already shown in an earlier add-on or TMDB row is left out of later ones.
    let mut ids = HashSet::new();
    let mut seen = HashSet::new();
    let prefs = &snap.settings.discover_rows;
    let shelves = prefs.arrange(snap.addon_shelves.iter().chain(&snap.discover.shelves));
    let shown: Vec<&str> = shelves.iter().map(|(h, _)| h.as_str()).collect();
    for (index, (heading, cards)) in shelves.iter().enumerate() {
        let cards: Vec<TitleCard> = cards
            .iter()
            .filter(|c| !snap.not_interested(c))
            .filter(|c| ids.insert(c.id.clone()) && seen.insert(Same::of(c)))
            .cloned()
            .collect();
        if cards.is_empty() {
            continue;
        }
        let place = (index > 0, index + 1 < shown.len());
        if let Some(change) = row_controls(ui, heading, place) {
            let mut settings = (*snap.settings).clone();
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
                    t("1 row hidden.").to_owned()
                } else {
                    tf(format!("{count} rows hidden."))
                })
                .color(theme::muted()),
            );
            if ui
                .button(icons::with_label(Icon::Eye, t("Show them")))
                .clicked()
            {
                let mut settings = (*snap.settings).clone();
                settings.discover_rows.hidden.clear();
                actions.push(Action::UpdateSettings(settings));
            }
        });
        ui.add_space(10.0);
    }

    let hidden = snap
        .settings
        .not_interested
        .iter()
        .filter(|n| n.profile == snap.active_profile.id)
        .count();
    if hidden > 0 {
        ui.horizontal(|ui| {
            ui.add_space(MARGIN);
            ui.label(
                RichText::new(if hidden == 1 {
                    t("1 title you're not interested in is left out.").to_owned()
                } else {
                    tf(format!(
                        "{hidden} titles you're not interested in are left out."
                    ))
                })
                .color(theme::muted()),
            );
            if ui
                .button(icons::with_label(Icon::Eye, t("Show them")))
                .clicked()
            {
                actions.push(Action::Send(Command::ForgetNotInterested));
            }
        });
        ui.add_space(10.0);
    }

    if let Some(error) = &snap.discover.error {
        note(ui, error);
        if noted_button(ui, t("Try again"), theme::secondary_button) {
            actions.push(Action::Send(Command::LoadDiscover));
        }
    }
    if snap.discover.loading {
        ui.horizontal(|ui| {
            ui.add_space(MARGIN);
            ui.spinner();
            ui.label(RichText::new(t("Loading more to browse…")).color(theme::muted()));
        });
    }
    let no_tmdb = snap.settings.tmdb_api_key.trim().is_empty()
        && snap.discover.shelves.is_empty()
        && !snap.discover.loading
        && snap.discover.error.is_none();
    if no_tmdb && snap.addon_shelves.is_empty() {
        note(
            ui,
            t(
                "Nothing to browse yet. Add a TMDB key or a Stremio add-on with a catalog in Settings.",
            ),
        );
        if noted_button(ui, t("Add a TMDB key"), theme::primary_button) {
            actions.push(Action::OpenSettings("TMDB".to_owned()));
        }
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
            (Icon::ChevronUp, up, t("Move this row up"), RowChange::Up),
            (
                Icon::ChevronDown,
                down,
                t("Move this row down"),
                RowChange::Down,
            ),
            (Icon::EyeOff, true, t("Hide this row"), RowChange::Hide),
        ] {
            let color = theme::muted().gamma_multiply(shown);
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
    super::detail::card_clicks(ui, &response, card, actions);
}

/// The one thing to do about a note, under it; returns whether it was pressed.
fn noted_button(ui: &mut Ui, label: &str, button: fn(&mut Ui, &str) -> egui::Response) -> bool {
    ui.add_space(10.0);
    let pressed = ui
        .horizontal(|ui| {
            ui.add_space(MARGIN);
            button(ui, label).clicked()
        })
        .inner;
    ui.add_space(10.0);
    pressed
}

fn note(ui: &mut Ui, text: &str) {
    ui.horizontal(|ui| {
        ui.add_space(MARGIN);
        ui.label(RichText::new(text).color(theme::muted()));
    });
}
