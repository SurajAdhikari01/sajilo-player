//! Search page: looks through the indexers the viewer added in Settings, merged
//! and ranked, then plays or adds a result with one click.

use eframe::egui::{
    self, Align, Color32, FontId, Layout, Rect, RichText, Sense, TextEdit, Ui, pos2, vec2,
};
use torrent::controller::Snapshot;
use torrent::indexer::aggregate::{self, Sort};
use torrent::indexer::{Category, SearchResult};

use super::Action;
use super::icons::{self, Icon};
use super::theme::{self, ACCENT, GOOD, MARGIN, MUTED, SURFACE};

/// Widest the results column grows.
const MAX_WIDTH: f32 = 1200.0;
const ROW_HEIGHT: f32 = 64.0;

/// Which half of the page is open.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Tab {
    /// Films and series from TMDB and add-on catalogs.
    #[default]
    Titles,
    /// Raw releases from the viewer's indexers.
    Torrents,
}

/// What the viewer typed and picked on the page.
#[derive(Default)]
pub struct State {
    pub tab: Tab,
    pub title_query: String,
    pub query: String,
    pub category: Category,
    pub sort: Sort,
}

pub fn show(ui: &mut Ui, snap: &Snapshot, state: &mut State, actions: &mut Vec<Action>) {
    let search = &snap.search;
    let indexers = snap.settings.indexers.iter().filter(|i| i.usable()).count();
    let width = 2.0f32.mul_add(-MARGIN, ui.available_width()).min(MAX_WIDTH);
    let indent = ((ui.available_width() - width) / 2.0).max(MARGIN);
    ui.add_space(28.0);
    ui.horizontal(|ui| {
        ui.add_space(indent);
        ui.vertical(|ui| {
            ui.set_width(width);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Search").size(30.0).strong());
                ui.add_space(24.0);
                for (tab, label, icon) in [
                    (Tab::Titles, "Titles", Icon::Clapperboard),
                    (Tab::Torrents, "Torrents", Icon::Magnet),
                ] {
                    if chip(ui, &icons::with_label(icon, label), state.tab == tab).clicked() {
                        state.tab = tab;
                    }
                }
            });
            if state.tab == Tab::Titles {
                titles(ui, snap, state, width, actions);
                return;
            }
            ui.label(
                RichText::new(
                    "Raw releases from the indexers you added in Settings. Only download what you have the right to.",
                )
                .size(14.0)
                .color(MUTED),
            );
            ui.add_space(18.0);

            if indexers == 0 {
                no_indexers(ui, actions);
                return;
            }

            let mut submit = search_bar(ui, state, width);
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                for (category, label, icon) in [
                    (Category::All, "All", Icon::LayoutGrid),
                    (Category::Tv, "TV", Icon::Tv),
                    (Category::Movies, "Movies", Icon::Film),
                ] {
                    if chip(ui, &icons::with_label(icon, label), state.category == category)
                        .clicked()
                        && state.category != category
                    {
                        state.category = category;
                        submit = true;
                    }
                }
                ui.add_space(18.0);
                ui.label(RichText::new("Sort").size(12.5).color(MUTED));
                for (sort, label) in [
                    (Sort::Relevance, "Best match"),
                    (Sort::Seeders, "Seeders"),
                    (Sort::Largest, "Largest"),
                    (Sort::Smallest, "Smallest"),
                ] {
                    if chip(ui, label, state.sort == sort).clicked() {
                        state.sort = sort;
                    }
                }
            });
            if submit && !state.query.trim().is_empty() {
                actions.push(Action::SearchIndexers {
                    query: state.query.clone(),
                    category: state.category,
                    offset: 0,
                });
            }

            ui.add_space(12.0);
            status_line(ui, snap, indexers);
            ui.add_space(14.0);

            let mut results = search.results.clone();
            aggregate::sort(&mut results, state.sort, &search.query);
            for result in &results {
                let busy = search.resolving.contains(&result.link);
                result_row(ui, result, busy, width, actions);
                ui.add_space(8.0);
            }
            if !search.query.is_empty() && !search.loading && search.results.is_empty() {
                ui.add_space(30.0);
                ui.vertical_centered(|ui| {
                    ui.label(icons::sized(Icon::SearchX, 40.0).color(MUTED));
                    ui.label(RichText::new("Nothing found").size(18.0));
                    ui.label(
                        RichText::new("Try fewer words, another category, or check your indexers in Settings.")
                            .color(MUTED),
                    );
                });
            }
            pager(ui, snap, actions);
            ui.add_space(40.0);
        });
    });
}

/// Previous and Next, when the search has more than one page.
fn pager(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    let search = &snap.search;
    if search.query.is_empty() || search.loading || (search.offset == 0 && !search.more) {
        return;
    }
    let page_size = torrent::indexer::PAGE_SIZE;
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        let go = |offset: u32| Action::SearchIndexers {
            query: search.query.clone(),
            category: search.category,
            offset,
        };
        if ui
            .add_enabled(
                search.offset > 0,
                egui::Button::new(icons::with_label(Icon::ChevronLeft, "Previous"))
                    .min_size(vec2(110.0, 34.0)),
            )
            .clicked()
        {
            actions.push(go(search.offset.saturating_sub(page_size)));
        }
        ui.label(
            RichText::new(format!("Page {}", search.offset / page_size + 1))
                .size(13.0)
                .color(MUTED),
        );
        if ui
            .add_enabled(
                search.more,
                egui::Button::new(format!("Next  {}", icons::icon(Icon::ChevronRight)))
                    .min_size(vec2(110.0, 34.0)),
            )
            .clicked()
        {
            actions.push(go(search.offset + page_size));
        }
    });
}

/// Films and series from TMDB and add-on catalogs, as posters.
fn titles(ui: &mut Ui, snap: &Snapshot, state: &mut State, width: f32, actions: &mut Vec<Action>) {
    let search = &snap.title_search;
    ui.label(
        RichText::new("Films and series from TMDB and your add-ons. Open one to see its episodes and every way to watch it.")
            .size(14.0)
            .color(MUTED),
    );
    ui.add_space(18.0);
    let submit = query_bar(
        ui,
        &mut state.title_query,
        "Search for a film or series…",
        width,
    );
    if submit && !state.title_query.trim().is_empty() {
        actions.push(Action::Send(torrent::controller::Command::SearchTitles(
            state.title_query.clone(),
        )));
    }
    ui.add_space(12.0);
    ui.horizontal_wrapped(|ui| {
        if search.loading {
            ui.spinner();
            ui.label(RichText::new("Searching…").color(MUTED));
        } else if !search.query.is_empty() {
            let n = search.results.len();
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
    for row in search.results.chunks(per_row) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for card in row {
                if super::posters::card(ui, "titles", card).clicked() {
                    actions.push(Action::OpenTitle(Box::new(card.clone())));
                }
            }
        });
        ui.add_space(gap);
    }
    if !search.query.is_empty() && !search.loading && search.results.is_empty() {
        ui.add_space(30.0);
        ui.vertical_centered(|ui| {
            ui.label(icons::sized(Icon::SearchX, 40.0).color(MUTED));
            ui.label(RichText::new("No titles found").size(18.0));
            ui.label(RichText::new("Try another spelling, or the Torrents tab.").color(MUTED));
        });
    }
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
                                .desired_width(f32::INFINITY),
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

/// The torrent search field; true when the viewer asked to search.
fn search_bar(ui: &mut Ui, state: &mut State, width: f32) -> bool {
    query_bar(
        ui,
        &mut state.query,
        "Search for a show, film, Linux ISO…",
        width,
    )
}

/// A small toggle pill.
fn chip(ui: &mut Ui, text: &str, selected: bool) -> egui::Response {
    let (fill, color) = if selected {
        (ACCENT.gamma_multiply(0.9), Color32::WHITE)
    } else {
        (SURFACE, theme::TEXT)
    };
    ui.add(
        egui::Button::new(RichText::new(text).size(13.0).color(color))
            .fill(fill)
            .stroke(egui::Stroke::NONE)
            .corner_radius(16)
            .min_size(vec2(0.0, 30.0)),
    )
    .on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn no_indexers(ui: &mut Ui, actions: &mut Vec<Action>) {
    egui::Frame::new()
        .fill(SURFACE)
        .corner_radius(16)
        .inner_margin(28)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.vertical_centered(|ui| {
                ui.label(icons::sized(Icon::ServerCog, 40.0).color(ACCENT));
                ui.add_space(6.0);
                ui.label(RichText::new("Add an indexer to search").size(19.0).strong());
                ui.label(
                    RichText::new("Sajilo doesn't come with any. Add a Torznab API or a torrent RSS feed you use, or import your indexers from Prowlarr.")
                        .color(MUTED),
                );
                ui.add_space(12.0);
                if theme::primary_button(ui, &icons::with_label(Icon::Settings, "Set up indexers")).clicked() {
                    actions.push(Action::OpenSettings);
                }
            });
        });
}

/// "Searching 3 sources…", or how many results came from how many sources, plus
/// the ones that failed.
fn status_line(ui: &mut Ui, snap: &Snapshot, indexers: usize) {
    let search = &snap.search;
    let sources = indexers;
    ui.horizontal_wrapped(|ui| {
        if search.loading {
            ui.spinner();
            ui.label(
                RichText::new(format!("Searching {sources} source{}…", plural(sources)))
                    .color(MUTED),
            );
        } else if !search.query.is_empty() {
            let found = search.results.len();
            let answered = search.answered.saturating_sub(search.failures.len());
            ui.label(
                RichText::new(format!(
                    "{found} result{} from {answered} source{}",
                    plural(found),
                    plural(answered),
                ))
                .color(MUTED),
            );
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
}

const fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

/// One result: name and source on the left, size and peers, then Play and Add.
fn result_row(
    ui: &mut Ui,
    result: &SearchResult,
    busy: bool,
    width: f32,
    actions: &mut Vec<Action>,
) {
    let (rect, response) = ui.allocate_exact_size(vec2(width, ROW_HEIGHT), Sense::hover());
    let hover = ui.ctx().animate_bool_with_time(
        ui.scope_id().with(("result", &result.link)),
        response.hovered(),
        0.12,
    );
    let fill = SURFACE.lerp_to_gamma(theme::SURFACE_HOVER, hover);
    ui.painter().rect_filled(rect, 12, fill);

    let add_button = Rect::from_min_size(
        pos2(rect.right() - 60.0, rect.center().y - 18.0),
        vec2(44.0, 36.0),
    );
    let play_button = Rect::from_min_size(
        pos2(add_button.left() - 104.0, rect.center().y - 18.0),
        vec2(96.0, 36.0),
    );
    let stats_right = play_button.left() - 20.0;
    let stats_width = 260.0;
    let text_right = stats_right - stats_width;

    // Title (one line, full name on hover) and where it came from.
    let title_rect = Rect::from_min_max(
        pos2(rect.left() + 18.0, rect.top() + 11.0),
        pos2(text_right, rect.top() + 33.0),
    );
    let mut text = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(title_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    text.add(egui::Label::new(RichText::new(&result.title).size(14.5)).truncate());
    let mut meta = vec![result.indexer.clone()];
    if let Some(age) = short_date(&result.published) {
        meta.push(age);
    }
    ui.painter().text(
        pos2(rect.left() + 18.0, rect.bottom() - 13.0),
        egui::Align2::LEFT_BOTTOM,
        meta.join("  ·  "),
        FontId::proportional(12.0),
        MUTED,
    );
    // Found by several indexers: say so, and list them with their own links.
    if result.origins.len() > 1 {
        let note = format!("+{} more", result.origins.len() - 1);
        let width = ui
            .painter()
            .layout_no_wrap(meta.join("  ·  "), FontId::proportional(12.0), MUTED)
            .size()
            .x;
        let at = pos2(rect.left() + 18.0 + width + 10.0, rect.bottom() - 13.0);
        let drawn = ui.painter().text(
            at,
            egui::Align2::LEFT_BOTTOM,
            note,
            FontId::proportional(12.0),
            ACCENT,
        );
        let listing: Vec<String> = result
            .origins
            .iter()
            .map(|o| {
                let seeders = o
                    .seeders
                    .map_or_else(String::new, |s| format!(" · {s} seeders"));
                format!(
                    "{}{seeders}\n{}",
                    o.indexer,
                    o.details.as_deref().unwrap_or(&o.link)
                )
            })
            .collect();
        ui.interact(
            drawn.expand(4.0),
            ui.scope_id().with(("origins", &result.link)),
            Sense::hover(),
        )
        .on_hover_text(format!(
            "Found by {} indexers:\n\n{}",
            result.origins.len(),
            listing.join("\n\n")
        ));
    }

    // Size and swarm.
    let size = result
        .size
        .map_or_else(|| "—".to_owned(), theme::format_bytes);
    ui.painter().text(
        pos2(stats_right - 150.0, rect.center().y),
        egui::Align2::RIGHT_CENTER,
        size,
        FontId::proportional(13.5),
        theme::TEXT,
    );
    swarm(ui, result, rect, stats_right);

    // Play and Add.
    let id = ui.scope_id().with(&result.link);
    let play = ui
        .interact(play_button, id.with("play"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let add = ui
        .interact(add_button, id.with("add"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text("Add to My Library without playing");
    let painter = ui.painter();
    let play_fill = if busy {
        Color32::from_white_alpha(20)
    } else if play.hovered() {
        ACCENT
    } else {
        ACCENT.gamma_multiply(0.85)
    };
    painter.rect_filled(play_button, 18, play_fill);
    painter.text(
        play_button.center(),
        egui::Align2::CENTER_CENTER,
        if busy {
            "Loading…".to_owned()
        } else {
            icons::with_label(Icon::Play, "Play")
        },
        FontId::proportional(14.0),
        Color32::WHITE,
    );
    painter.rect_filled(
        add_button,
        18,
        Color32::from_white_alpha(if add.hovered() { 28 } else { 14 }),
    );
    painter.text(
        add_button.center(),
        egui::Align2::CENTER_CENTER,
        icons::icon(Icon::Plus),
        FontId::proportional(16.0),
        Color32::WHITE,
    );
    for (response, play) in [(&play, true), (&add, false)] {
        if response.clicked() && !busy {
            actions.push(Action::AddFromIndexer {
                link: result.link.clone(),
                play,
            });
        }
    }
}

/// Seeders and leechers, right-aligned at `right`.
fn swarm(ui: &Ui, result: &SearchResult, rect: Rect, right: f32) {
    let seeders = result
        .seeders
        .map_or_else(|| "?".to_owned(), |s| s.to_string());
    let seed_color = match result.seeders {
        Some(0) => theme::ERROR,
        Some(s) if s >= 10 => GOOD,
        _ => theme::TEXT,
    };
    ui.painter().text(
        pos2(right - 60.0, rect.center().y),
        egui::Align2::RIGHT_CENTER,
        format!("{} {seeders}", icons::icon(Icon::ArrowUp)),
        FontId::proportional(13.5),
        seed_color,
    );
    let leechers = result
        .leechers
        .map_or_else(|| "?".to_owned(), |l| l.to_string());
    ui.painter().text(
        pos2(right, rect.center().y),
        egui::Align2::RIGHT_CENTER,
        format!("{} {leechers}", icons::icon(Icon::ArrowDown)),
        FontId::proportional(13.5),
        MUTED,
    );
    ui.interact(
        Rect::from_center_size(pos2(right - 30.0, rect.center().y), vec2(120.0, 24.0)),
        ui.scope_id().with(("swarm", &result.link)),
        Sense::hover(),
    )
    .on_hover_text("Seeders (have all of it) · leechers (still downloading)");
}

/// The date part of an RSS date: `Mon, 01 Dec 2026 10:00:00 +0000` → `01 Dec 2026`.
fn short_date(published: &str) -> Option<String> {
    let parts: Vec<&str> = published.split_whitespace().collect();
    parts.get(1..4).map(|p| p.join(" "))
}
