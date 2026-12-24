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
use torrent::library::TitleKind;

use super::Action;
use super::discover::Owned;
use super::icons::{self, Icon};
use super::library;
use super::theme::{self, MARGIN};

/// Widest the results column grows.
const MAX_WIDTH: f32 = 1200.0;

/// How long typing pauses before TMDB and add-ons are asked.
const PAUSE: Duration = Duration::from_millis(450);

/// Which results show: films, series or both, and in what order.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Filter {
    kind: Option<TitleKind>,
    order: Order,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Order {
    /// Library matches first, then as TMDB and add-ons ranked them.
    #[default]
    Best,
    Newest,
    TopRated,
}

impl Filter {
    fn keeps(self, card: &TitleCard) -> bool {
        self.kind.is_none_or(|kind| card.kind == kind)
    }

    /// `cards` of the chosen kind, in the chosen order.
    fn apply(self, cards: &[TitleCard]) -> Vec<TitleCard> {
        let mut kept: Vec<TitleCard> = cards.iter().filter(|c| self.keeps(c)).cloned().collect();
        match self.order {
            Order::Best => {}
            Order::Newest => kept.sort_by_key(|c| std::cmp::Reverse(c.year)),
            Order::TopRated => kept.sort_by_key(|c| std::cmp::Reverse(c.rating)),
        }
        kept
    }
}

/// What the viewer typed in the search field, and when.
#[derive(Clone, Default)]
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
                theme::two_tone(ui, "Search", "films, series and people", 40.0);
                ui.add_space(14.0);
                ui.label(
                    RichText::new("Type in the search field above, or press / to jump to it. Your library, TMDB and your add-ons are searched together, and typos are forgiven.")
                        .size(15.0)
                        .color(theme::text_soft()),
                );
            } else {
                theme::two_tone(ui, "Results", &format!("for \u{201C}{query}\u{201D}"), 40.0);
                ui.add_space(20.0);
                settings_found(ui, query, actions);
                titles(ui, snap, state, width, actions);
            }
            ui.add_space(40.0);
        });
    });
}

/// Settings matching `query`, a line each above the titles, for "subtitle
/// size" typed into the main search. Opens Settings searching for it.
fn settings_found(ui: &mut Ui, query: &str, actions: &mut Vec<Action>) {
    const SHOWN: usize = 3;
    let found = super::settings_index::search(query);
    if found.is_empty() {
        return;
    }
    ui.horizontal_wrapped(|ui| {
        ui.label(
            RichText::new(icons::with_label(Icon::Settings, "Settings"))
                .size(13.0)
                .color(theme::muted()),
        );
        for entry in found.iter().take(SHOWN) {
            if theme::pill(ui, entry.title, false)
                .on_hover_text(entry.description)
                .clicked()
            {
                actions.push(Action::OpenSettings(query.to_owned()));
            }
        }
        if found.len() > SHOWN
            && theme::pill(ui, &format!("{} more", found.len() - SHOWN), false).clicked()
        {
            actions.push(Action::OpenSettings(query.to_owned()));
        }
    });
    ui.add_space(14.0);
}

/// Edits (insertions, deletions, substitutions) between two words.
pub(super) fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = if ca == *cb {
                diagonal
            } else {
                1 + diagonal.min(above).min(row[j])
            };
            diagonal = above;
        }
    }
    row[b.len()]
}

/// How well `query` matches a title's `name`, forgiving typos; `None` when
/// some typed word matches nothing. Higher is better.
fn fuzzy_score(query: &str, name: &str) -> Option<u32> {
    let wanted = words(query);
    if wanted.is_empty() {
        return None;
    }
    let have = words(name);
    let mut score = 0;
    for word in &wanted {
        let best = have
            .iter()
            .filter_map(|h| {
                let len = word.chars().count();
                if h == word {
                    Some(4)
                } else if h.starts_with(word.as_str()) {
                    Some(3)
                } else if len >= 4 && h.contains(word.as_str()) {
                    Some(2)
                } else {
                    let allowed = match len {
                        0..=3 => 0,
                        4..=7 => 1,
                        _ => 2,
                    };
                    // A typo in a word, or in the part typed so far.
                    let prefix: String = h.chars().take(len).collect();
                    (allowed > 0
                        && (edit_distance(word, h) <= allowed
                            || edit_distance(word, &prefix) <= allowed))
                        .then_some(1)
                }
            })
            .max()?;
        score += best;
    }
    Some(score)
}

/// Library titles matching `query` (typos forgiven), best first, then what
/// TMDB and add-ons found, without repeats.
fn found(snap: &Snapshot, query: &str) -> Vec<TitleCard> {
    let search = &snap.title_search;
    let mut scored: Vec<(u32, TitleCard)> = snap
        .titles
        .iter()
        .map(library::card_of)
        .filter_map(|c| Some((fuzzy_score(query, &c.name)?, c)))
        .collect();
    scored.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    let mut cards: Vec<TitleCard> = scored.into_iter().map(|(_, c)| c).collect();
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
    ui.horizontal_wrapped(|ui| {
        let n = cards.len();
        if n > 0 || !busy {
            ui.label(
                RichText::new(format!("{n} title{}", plural(n)))
                    .size(13.0)
                    .color(theme::muted()),
            );
        }
        for (name, why) in &search.failures {
            ui.label(
                RichText::new(icons::with_label(
                    Icon::TriangleAlert,
                    &format!("{name} failed"),
                ))
                .size(13.0)
                .color(theme::error()),
            )
            .on_hover_text(why);
        }
    });
    let phase_id = eframe::egui::Id::NULL.with("search-bar-phase");
    let (mut phase, was_busy, prev_query): (f32, bool, String) = ui
        .ctx()
        .data_mut(|d| d.get_temp(phase_id).unwrap_or((0.0, false, String::new())));
    let cur_query = state.query.trim();
    if busy {
        let same_search = !prev_query.is_empty()
            && (cur_query.starts_with(&prev_query) || prev_query.starts_with(cur_query));
        if !was_busy && !same_search {
            phase = 0.0;
        } else {
            let dt = ui.input(|i| i.stable_dt).clamp(0.001, 0.05);
            phase = dt.mul_add(0.85, phase).fract();
        }
        ui.add_space(6.0);
        let (bar, _) =
            ui.allocate_exact_size(eframe::egui::vec2(width, 2.5), eframe::egui::Sense::hover());
        ui.painter().rect_filled(bar, 1.5, theme::border());
        let seg_w = (width * 0.25).clamp(80.0, 220.0);
        let x = (width - seg_w).mul_add((phase * std::f32::consts::PI).sin(), bar.left());
        ui.painter().rect_filled(
            eframe::egui::Rect::from_min_size(
                eframe::egui::pos2(x, bar.top()),
                eframe::egui::vec2(seg_w, 2.5),
            ),
            1.5,
            theme::ACCENT,
        );
        ui.ctx().request_repaint();
    }
    ui.ctx()
        .data_mut(|d| d.insert_temp(phase_id, (phase, busy, cur_query.to_owned())));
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
                .color(theme::muted()),
        );
    }
    if let Some(genre) = &search.genre {
        ui.add_space(10.0);
        if theme::pill(
            ui,
            &icons::with_label(Icon::Tags, &format!("Browse {genre}")),
            false,
        )
        .on_hover_text("Popular films and series in this genre")
        .clicked()
        {
            actions.push(Action::OpenGenre(genre.clone()));
        }
    }
    let filter_id = eframe::egui::Id::NULL.with("search-filter");
    let mut filter: Filter = ui.ctx().data(|d| d.get_temp(filter_id).unwrap_or_default());
    if !cards.is_empty() || !search.people.is_empty() {
        ui.add_space(12.0);
        filter_bar(ui, &cards, &mut filter);
        ui.ctx().data_mut(|d| d.insert_temp(filter_id, filter));
    }
    let cards = filter.apply(&cards);
    for person in &search.people {
        let person_titles = filter.apply(&person.titles);
        if person_titles.is_empty() {
            continue;
        }
        ui.add_space(18.0);
        theme::two_tone(
            ui,
            if person.known_for == "Acting" || person.known_for.is_empty() {
                "With"
            } else {
                "By"
            },
            &person.name,
            22.0,
        );
        ui.add_space(12.0);
        super::carousel::show_from(
            ui,
            ("search-person", &person.name),
            18.0,
            120.0,
            0.0,
            |ui| {
                for card in &person_titles {
                    if super::posters::sized(ui, "person", card, super::posters::WIDTH).clicked() {
                        actions.push(Action::OpenTitle(Box::new(card.clone())));
                    }
                }
            },
        );
    }
    ui.add_space(14.0);
    let gap = 18.0;
    let per_row = super::posters::per_row(width, gap);

    for row in cards.chunks(per_row) {
        let row_h = super::posters::WIDTH.mul_add(1.5, super::posters::CAPTION);
        if !theme::row_on_screen(ui, row_h) {
            continue;
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for card in row {
                let response = super::posters::sized(ui, "titles", card, super::posters::WIDTH);
                let poster_rect = eframe::egui::Rect::from_min_size(
                    response.rect.min,
                    eframe::egui::vec2(super::posters::WIDTH, super::posters::WIDTH * 1.5),
                );
                let pointer_over_card = ui.rect_contains_pointer(response.rect);
                let hover_alpha = ui.ctx().animate_bool_with_time(
                    ui.scope_id().with(("poster-dock", &card.id)),
                    pointer_over_card,
                    theme::HOVER_SECS,
                );

                let play_rect = eframe::egui::Rect::from_min_size(
                    eframe::egui::pos2(
                        poster_rect.right() - 10.0 - 32.0,
                        poster_rect.bottom() - 10.0 - 32.0,
                    ),
                    eframe::egui::vec2(32.0, 32.0),
                );
                let info_rect = eframe::egui::Rect::from_min_size(
                    eframe::egui::pos2(play_rect.left() - 6.0 - 32.0, play_rect.top()),
                    eframe::egui::vec2(32.0, 32.0),
                );

                let mut action_clicked = false;
                if hover_alpha > 0.01 {
                    let scrim = eframe::egui::Rect::from_min_max(
                        eframe::egui::pos2(
                            poster_rect.left(),
                            poster_rect.height().mul_add(-0.35, poster_rect.bottom()),
                        ),
                        poster_rect.max,
                    );
                    theme::vertical_gradient(
                        ui,
                        scrim,
                        eframe::egui::Color32::TRANSPARENT,
                        eframe::egui::Color32::from_black_alpha(205).gamma_multiply(hover_alpha),
                    );

                    let info_resp = ui
                        .interact(
                            info_rect,
                            ui.scope_id().with(("poster-info", &card.id)),
                            eframe::egui::Sense::click(),
                        )
                        .on_hover_cursor(eframe::egui::CursorIcon::PointingHand)
                        .on_hover_text("View details");
                    let play_resp = ui
                        .interact(
                            play_rect,
                            ui.scope_id().with(("poster-play", &card.id)),
                            eframe::egui::Sense::click(),
                        )
                        .on_hover_cursor(eframe::egui::CursorIcon::PointingHand)
                        .on_hover_text("Play best stream");

                    let info_hover = ui.ctx().animate_bool_with_time(
                        ui.scope_id().with(("poster-info-h", &card.id)),
                        info_resp.hovered(),
                        theme::HOVER_SECS,
                    );
                    let play_hover = ui.ctx().animate_bool_with_time(
                        ui.scope_id().with(("poster-play-h", &card.id)),
                        play_resp.hovered(),
                        theme::HOVER_SECS,
                    );

                    let base_fill =
                        eframe::egui::Color32::from_rgba_unmultiplied(0x14, 0x18, 0x21, 217);
                    let base_border = eframe::egui::Color32::from_white_alpha(55);

                    let info_fill = base_fill
                        .lerp_to_gamma(theme::surface_highest(), info_hover)
                        .gamma_multiply(hover_alpha);
                    let info_border = base_border
                        .lerp_to_gamma(eframe::egui::Color32::from_white_alpha(204), info_hover)
                        .gamma_multiply(hover_alpha);
                    ui.painter()
                        .circle_filled(info_rect.center(), 16.0, info_fill);
                    ui.painter().circle_stroke(
                        info_rect.center(),
                        16.0,
                        eframe::egui::Stroke::new(1.0, info_border),
                    );
                    ui.painter().text(
                        info_rect.center(),
                        eframe::egui::Align2::CENTER_CENTER,
                        icons::icon(Icon::Info),
                        eframe::egui::FontId::proportional(15.0),
                        eframe::egui::Color32::WHITE.gamma_multiply(hover_alpha),
                    );

                    let play_radius = 2.0f32.mul_add(play_hover, 16.0);
                    let play_fill = base_fill
                        .lerp_to_gamma(theme::ACCENT, play_hover)
                        .gamma_multiply(hover_alpha);
                    let play_border = base_border
                        .lerp_to_gamma(eframe::egui::Color32::WHITE, play_hover)
                        .gamma_multiply(hover_alpha);
                    ui.painter()
                        .circle_filled(play_rect.center(), play_radius, play_fill);
                    ui.painter().circle_stroke(
                        play_rect.center(),
                        play_radius,
                        eframe::egui::Stroke::new(1.0, play_border),
                    );
                    ui.painter().text(
                        play_rect.center(),
                        eframe::egui::Align2::CENTER_CENTER,
                        icons::icon(Icon::Play),
                        eframe::egui::FontId::proportional(15.0),
                        eframe::egui::Color32::WHITE.gamma_multiply(hover_alpha),
                    );

                    if play_resp.clicked() {
                        actions.push(Action::QuickPlay(Box::new(card.clone())));
                        action_clicked = true;
                    } else if info_resp.clicked() {
                        actions.push(Action::OpenTitle(Box::new(card.clone())));
                        action_clicked = true;
                    }
                }

                if response.clicked()
                    && !action_clicked
                    && !ui.input(|i| {
                        i.pointer
                            .interact_pos()
                            .is_some_and(|p| play_rect.contains(p))
                    })
                {
                    actions.push(Action::OpenTitle(Box::new(card.clone())));
                }
            }
        });
        ui.add_space(gap);
    }

    if busy && cards.is_empty() {
        theme::skeleton_poster_row(ui, per_row.min(5), gap, 0);
    } else if !busy && cards.is_empty() {
        ui.add_space(30.0);
        ui.vertical_centered(|ui| {
            ui.label(icons::sized(Icon::SearchX, 40.0).color(theme::muted()));
            ui.label(RichText::new("No titles found").size(18.0));
            ui.label(RichText::new("Try another spelling.").color(theme::muted()));
        });
    }
}

/// Chips for All / Films / Series, with how many of each were found, and
/// the order results show in.
fn filter_bar(ui: &mut Ui, cards: &[TitleCard], filter: &mut Filter) {
    let films = cards.iter().filter(|c| c.kind == TitleKind::Movie).count();
    let series = cards.len() - films;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = eframe::egui::vec2(12.0, 8.0);
        let kinds = [None, Some(TitleKind::Movie), Some(TitleKind::Series)];
        let labels = [
            format!("All  {}", cards.len()),
            format!("Films  {films}"),
            format!("Series  {series}"),
        ];
        let selected = kinds.iter().position(|k| *k == filter.kind).unwrap_or(0);
        if let Some(i) = theme::segmented_tabs(
            ui,
            ui.scope_id().with("search-kind-tabs"),
            &labels,
            selected,
            false,
            true,
            0.0,
            44.0,
        ) {
            filter.kind = kinds[i];
        }
        let orders = [Order::Best, Order::Newest, Order::TopRated];
        let order_labels = [
            "Best match".to_owned(),
            "Newest".to_owned(),
            "Top rated".to_owned(),
        ];
        let current = orders.iter().position(|o| *o == filter.order).unwrap_or(0);
        if let Some(i) = theme::segmented_tabs(
            ui,
            ui.scope_id().with("search-order-tabs"),
            &order_labels,
            current,
            false,
            true,
            0.0,
            44.0,
        ) {
            filter.order = orders[i];
        }
    });
}

const fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(id: &str, kind: TitleKind, year: u16, rating: u8) -> TitleCard {
        TitleCard {
            id: id.to_owned(),
            kind,
            name: id.to_owned(),
            year: Some(year),
            poster: None,
            overview: String::new(),
            source: String::new(),
            rating: Some(rating),
        }
    }

    #[test]
    fn filters_and_orders_results() {
        let cards = [
            card("a", TitleKind::Series, 2001, 70),
            card("b", TitleKind::Movie, 2015, 60),
            card("c", TitleKind::Series, 2010, 85),
        ];
        let ids = |f: Filter| {
            f.apply(&cards)
                .into_iter()
                .map(|c| c.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(Filter::default()), ["a", "b", "c"]);
        let series = Filter {
            kind: Some(TitleKind::Series),
            order: Order::Best,
        };
        assert_eq!(ids(series), ["a", "c"]);
        assert_eq!(
            ids(Filter {
                order: Order::Newest,
                ..series
            }),
            ["c", "a"]
        );
        assert_eq!(
            ids(Filter {
                kind: None,
                order: Order::TopRated
            }),
            ["c", "a", "b"]
        );
    }

    #[test]
    fn library_search_forgives_typos() {
        assert!(fuzzy_score("breaking", "Breaking Bad").is_some());
        assert!(fuzzy_score("braking bad", "Breaking Bad").is_some());
        assert!(fuzzy_score("severence", "Severance").is_some());
        assert!(fuzzy_score("sev", "Severance").is_some());
        assert!(fuzzy_score("xyz", "Severance").is_none());
        assert!(fuzzy_score("bad", "The Office").is_none());
        assert!(
            fuzzy_score("office", "The Office") > fuzzy_score("ofice", "The Office"),
            "exact beats a typo"
        );
    }
}
