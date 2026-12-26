//! Search page: films and series from your library, TMDB and your add-ons'
//! catalogs, for what's typed in the search field at the top of the window.
//! Library matches show as you type; TMDB and add-ons are asked once typing
//! pauses, or on Enter. Opening a title shows its episodes, and for each one
//! every way to watch it: copies on disk, add-on streams and torrents.

use crate::ui::access::Named as _;
use crate::ui::i18n::{t, tf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{Label, RichText, Ui};
use torrent::controller::Snapshot;
use torrent::discovery::TitleCard;
use torrent::search::Ask;

use super::Action;
use super::discover::Owned;
use super::filters::{self, Filter, Hit, What};
use super::icons::{self, Icon};
use super::library;
use super::theme::{self, MARGIN};

/// Widest the results column grows.
const MAX_WIDTH: f32 = 1200.0;

/// How long typing pauses before TMDB and add-ons are asked.
const PAUSE: Duration = Duration::from_millis(450);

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
    ui.add_space(20.0);
    ui.horizontal(|ui| {
        ui.add_space(indent);
        ui.vertical(|ui| {
            ui.set_width(width);
            let query = state.query.trim();
            if query.is_empty() {
                // The next search starts without the last one's filters.
                ui.data_mut(|d| d.remove::<Filter>(filter_id()));
                theme::two_tone(ui, t("Search"), "movies, series, people and channels", 40.0);
                ui.add_space(14.0);
                ui.label(
                    RichText::new("Type in the search field above, or press / to jump to it. Your library, TMDB and your add-ons are searched together, and typos are forgiven. Try \u{201C}dune 2021\u{201D}, \u{201C}90s comedy\u{201D} or \u{201C}horror movies\u{201D}.")
                        .size(15.0)
                        .color(theme::text_soft()),
                );
                ui.add_space(24.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = eframe::egui::vec2(8.0, 8.0);
                    for genre in torrent::genres::ALL {
                        if theme::pill(ui, genre.name, false)
                            .on_hover_text(t("Popular movies and series in this genre"))
                            .clicked()
                        {
                            actions.push(Action::OpenGenre(genre.name.to_owned()));
                        }
                    }
                });
            } else {
                heading(ui, t("Results"), &tf(format!("for \u{201C}{query}\u{201D}")));
                ui.add_space(14.0);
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
            RichText::new(icons::with_label(Icon::Settings, t("Settings")))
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
            && theme::pill(ui, &tf(format!("{} more", found.len() - SHOWN)), false).clicked()
        {
            actions.push(Action::OpenSettings(query.to_owned()));
        }
    });
    ui.add_space(14.0);
}

/// Everything found for a search, best first, worked out once per search and
/// not on every frame.
#[derive(Default)]
struct Found {
    titles: Vec<Hit>,
    /// Live TV channels whose name matches: id and name.
    channels: Vec<(String, String)>,
}

/// What `Found` was worked out from.
type FoundKey = (String, String, bool, usize, usize, usize);

/// Live TV channels shown at most.
const CHANNELS_SHOWN: usize = 24;

/// The results for `query`: library titles, TMDB's and add-ons' in one list
/// without repeats, and matching channels.
fn found(ui: &Ui, snap: &Snapshot, query: &str) -> Arc<Found> {
    let search = &snap.title_search;
    let key: FoundKey = (
        query.trim().to_owned(),
        search.query.clone(),
        search.loading,
        search.results.len(),
        snap.titles.len(),
        snap.tv.channels.len(),
    );
    let id = eframe::egui::Id::NULL.with("search-found");
    let kept: Option<(FoundKey, Arc<Found>)> = ui.data(|d| d.get_temp(id));
    if let Some((_, found)) = kept.filter(|(k, _)| *k == key) {
        return found;
    }
    let ask = Ask::read(query, torrent::calendar::this_year());
    let library: Vec<TitleCard> = snap.titles.iter().map(library::card_of).collect();
    let found = Arc::new(Found {
        titles: ranked(&ask, library, &search.results),
        channels: channels(&ask.typed, snap),
    });
    ui.data_mut(|d| d.insert_temp(id, (key, Arc::clone(&found))));
    found
}

/// Library titles that answer `ask` and what sources found, best first.
fn ranked(ask: &Ask, library: Vec<TitleCard>, results: &[TitleCard]) -> Vec<Hit> {
    let mut seen = Owned::default();
    let mut scored: Vec<(u32, Hit)> = Vec::new();
    for mut card in library {
        // The library doesn't know how popular a title is; TMDB's hit does.
        if let Some(same) = results.iter().find(|r| {
            r.id == card.id || (r.kind == card.kind && r.year == card.year && r.name == card.name)
        }) {
            card.popularity = same.popularity;
        }
        if let Some(score) = ask.score(&card, true) {
            seen.insert(&card);
            scored.push((score, Hit { card, mine: true }));
        }
    }
    for card in results {
        if !seen.has(card) {
            seen.insert(card);
            // A source may know it by another name; it stays, last.
            let score = ask.score(card, false).unwrap_or(0);
            scored.push((
                score,
                Hit {
                    card: card.clone(),
                    mine: false,
                },
            ));
        }
    }
    scored.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    scored.into_iter().map(|(_, hit)| hit).collect()
}

/// The channels whose name matches `query`, best first.
fn channels(query: &str, snap: &Snapshot) -> Vec<(String, String)> {
    if query.chars().count() < 2 {
        return Vec::new();
    }
    let mut scored: Vec<(u32, &torrent::controller::TvChannelView)> = snap
        .tv
        .channels
        .iter()
        .filter(|c| !c.offline)
        .map(|c| (torrent::search::name_score(query, &c.name), c))
        .filter(|(score, _)| *score > 0)
        .collect();
    scored.sort_by_key(|(score, c)| std::cmp::Reverse((*score, c.favorite)));
    scored
        .into_iter()
        .take(CHANNELS_SHOWN)
        .map(|(_, c)| (c.id.clone(), c.name.clone()))
        .collect()
}

/// Matching Live TV channels; a click plays one.
fn channel_row(ui: &mut Ui, channels: &[(String, String)], all: bool, actions: &mut Vec<Action>) {
    const SHOWN: usize = 6;
    ui.add_space(16.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = eframe::egui::vec2(8.0, 8.0);
        ui.label(
            RichText::new(icons::with_label(Icon::Radio, t("Live TV")))
                .size(13.0)
                .color(theme::muted()),
        );
        let shown = if all { channels.len() } else { SHOWN };
        for (id, name) in channels.iter().take(shown) {
            if theme::pill(ui, name, false)
                .on_hover_text(t("Watch this channel"))
                .clicked()
            {
                actions.push(Action::Send(torrent::controller::Command::PlayChannel(
                    id.clone(),
                )));
            }
        }
    });
}

/// Where the filters over the results are kept.
fn filter_id() -> eframe::egui::Id {
    eframe::egui::Id::NULL.with("search-filter")
}

/// The titles found, as posters.
fn titles(ui: &mut Ui, snap: &Snapshot, state: &State, width: f32, actions: &mut Vec<Action>) {
    let search = &snap.title_search;
    let found = found(ui, snap, &state.query);
    let cards = &found.titles;
    let busy = search.loading || state.waiting();
    if !search.failures.is_empty() {
        ui.horizontal_wrapped(|ui| {
            for (name, why) in &search.failures {
                ui.label(
                    RichText::new(icons::with_label(
                        Icon::TriangleAlert,
                        &tf(format!("{name} failed")),
                    ))
                    .size(13.0)
                    .color(theme::error()),
                )
                .on_hover_text(why);
            }
        });
        ui.add_space(12.0);
    }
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
        ui.add_space(10.0);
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
            RichText::new(t("Release builds search TMDB out of the box. Otherwise add a TMDB key or a catalog add-on in Settings."))
                .size(12.5)
                .color(theme::muted()),
        );
    }
    if let Some(genre) = &search.genre {
        if theme::pill(
            ui,
            &icons::with_label(Icon::Tags, &tf(format!("Browse {genre}"))),
            false,
        )
        .on_hover_text(t("Popular movies and series in this genre"))
        .clicked()
        {
            actions.push(Action::OpenGenre(genre.clone()));
        }
        ui.add_space(10.0);
    }
    let filter_id = filter_id();
    let mut filter: Filter = ui.ctx().data(|d| d.get_temp(filter_id).unwrap_or_default());
    let any = !cards.is_empty() || !search.people.is_empty() || !found.channels.is_empty();
    if any {
        filters::bar(ui, filter_id, cards, found.channels.len(), &mut filter);
    }
    if !found.channels.is_empty() && matches!(filter.what, What::All | What::Live) {
        channel_row(ui, &found.channels, filter.what == What::Live, actions);
    }
    let cards = filter.apply(cards);
    // Someone's films come first only when no title is called what was typed.
    let people_first = !cards.iter().any(|h| is_called(&h.card.name, cur_query));
    let mut people_shown = people_first && people(ui, snap, &filter, actions);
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
            for card in row.iter().map(|hit| &hit.card) {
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
                        .on_hover_text(t("View details"))
                        .pipe_name("View details");
                    let play_resp = ui
                        .interact(
                            play_rect,
                            ui.scope_id().with(("poster-play", &card.id)),
                            eframe::egui::Sense::click(),
                        )
                        .on_hover_cursor(eframe::egui::CursorIcon::PointingHand)
                        .on_hover_text(t("Play best stream"))
                        .pipe_name("Play best stream");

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

                    let base_fill = theme::scrim(217);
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
    if !people_first {
        people_shown = people(ui, snap, &filter, actions);
    }

    if busy && cards.is_empty() {
        theme::skeleton_poster_row(ui, per_row.min(5), gap, 0);
    } else if !busy && cards.is_empty() && any && filter.what != What::Live {
        if !people_shown {
            filters::nothing_fits(ui, &mut filter);
        }
    } else if !busy && !any {
        ui.add_space(30.0);
        ui.vertical_centered(|ui| {
            ui.label(icons::sized(Icon::SearchX, 40.0).color(theme::muted()));
            ui.label(RichText::new(t("No titles found")).size(18.0));
            ui.label(
                RichText::new(t("Try fewer words, or another spelling.")).color(theme::muted()),
            );
        });
    }
    ui.data_mut(|d| d.insert_temp(filter_id, filter));
}

/// Whether a title's name has what was typed in it, whatever the capitals.
fn is_called(name: &str, query: &str) -> bool {
    !query.is_empty() && name.to_lowercase().contains(&query.to_lowercase())
}

/// The films and series of the people found, a row each. Whether any show.
fn people(ui: &mut Ui, snap: &Snapshot, filter: &Filter, actions: &mut Vec<Action>) -> bool {
    let mut shown = false;
    for person in &snap.title_search.people {
        let hits: Vec<Hit> = person
            .titles
            .iter()
            .map(|card| Hit {
                mine: snap.titles.iter().any(|t| t.id == card.id),
                card: card.clone(),
            })
            .collect();
        let titles: Vec<&TitleCard> = filter.apply(&hits).into_iter().map(|h| &h.card).collect();
        if titles.is_empty() {
            continue;
        }
        shown = true;
        ui.add_space(18.0);
        let role = if person.known_for == "Acting" || person.known_for.is_empty() {
            t("With")
        } else {
            t("By")
        };
        heading(ui, role, &person.name);
        ui.add_space(12.0);
        super::carousel::show_from(
            ui,
            ("search-person", &person.name),
            18.0,
            120.0,
            0.0,
            |ui| {
                for card in &titles {
                    let response = super::posters::sized(ui, "person", card, super::posters::WIDTH);
                    super::detail::card_clicks(ui, &response, card, actions);
                }
            },
        );
    }
    shown
}

/// A heading on one line, so that the posters start near the top.
fn heading(ui: &mut Ui, strong: &str, soft: &str) {
    const SIZE: f32 = 22.0;
    ui.spacing_mut().item_spacing.y = 0.0;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 7.0;
        let part = |text: &str, family, color| {
            RichText::new(text)
                .size(SIZE)
                .family(family)
                .extra_letter_spacing(-0.02 * SIZE)
                .color(color)
        };
        ui.label(part(strong, theme::bold(), theme::text()));
        ui.add(Label::new(part(soft, theme::semibold(), theme::muted())).truncate());
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use torrent::library::TitleKind;

    fn card(id: &str, name: &str, year: u16, popularity: u32) -> TitleCard {
        TitleCard {
            id: id.to_owned(),
            kind: TitleKind::Movie,
            name: name.to_owned(),
            year: Some(year),
            popularity,
            ..TitleCard::default()
        }
    }

    #[test]
    fn a_title_called_what_was_typed_comes_before_people() {
        assert!(is_called("Dexter: Resurrection", "dexter"));
        assert!(!is_called("Forrest Gump", "tom hanks"));
        assert!(!is_called("Dexter", ""));
    }

    #[test]
    fn one_list_with_the_best_answer_first() {
        let library = vec![
            card("tmdb:movie:1", "June", 2015, 0),
            card("tmdb:movie:2", "Dune", 2021, 0),
        ];
        let results = [
            card("tmdb:movie:3", "Dune: Part Two", 2024, 500),
            card("tmdb:movie:2", "Dune", 2021, 300),
            card("tmdb:movie:4", "Dune", 1984, 40),
        ];
        let ids: Vec<(String, bool)> = ranked(&Ask::read("dune", 2026), library, &results)
            .into_iter()
            .map(|h| (h.card.id, h.mine))
            .collect();
        let want = [
            ("tmdb:movie:2", true),
            ("tmdb:movie:4", false),
            ("tmdb:movie:3", false),
            // A near miss in the library no longer comes before the title typed.
            ("tmdb:movie:1", true),
        ];
        assert_eq!(ids, want.map(|(id, mine)| (id.to_owned(), mine)));
    }
}
