//! Discover page: openly licensed films from the Internet Archive.

use eframe::egui::{self, Color32, Rect, RichText, ScrollArea, TextEdit, Ui, vec2};
use torrent::catalog::CatalogItem;
use torrent::controller::Snapshot;

use super::Action;
use super::icons::{self, Icon};
use super::theme::{self, ACCENT, MARGIN, MUTED};
use super::widgets::{self, Card, CardImage};

pub fn show(ui: &mut Ui, snap: &Snapshot, query: &mut String, actions: &mut Vec<Action>) {
    let discover = &snap.discover;
    ui.add_space(28.0);
    ui.horizontal(|ui| {
        ui.add_space(MARGIN);
        ui.vertical(|ui| {
            ui.label(RichText::new("DISCOVER OPEN FILMS").size(48.0).strong().extra_letter_spacing(0.5));
            ui.label(
                RichText::new("Public-domain and openly licensed films from the Internet Archive. Press play and they stream over BitTorrent.")
                    .size(15.0)
                    .color(MUTED),
            );
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                let field = ui.add(
                    TextEdit::singleline(query)
                        .hint_text(icons::with_label(Icon::Search, "Search classic films, cartoons, TV…"))
                        .desired_width(420.0)
                        .margin(vec2(12.0, 9.0)),
                );
                let entered = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if ui.button(RichText::new("Search").size(15.0)).clicked() || entered {
                    actions.push(Action::SearchCatalog(query.clone()));
                }
                if !discover.query.is_empty() && ui.button("Clear").clicked() {
                    query.clear();
                    actions.push(Action::SearchCatalog(String::new()));
                }
                if discover.loading {
                    ui.spinner();
                }
            });
        });
    });
    ui.add_space(12.0);

    if let Some(error) = &discover.error {
        ui.horizontal(|ui| {
            ui.add_space(MARGIN);
            ui.colored_label(theme::ERROR, error);
        });
    }

    if !discover.query.is_empty() {
        heading(ui, &format!("Results for “{}”", discover.query));
        if discover.results.is_empty() && !discover.loading {
            ui.horizontal(|ui| {
                ui.add_space(MARGIN);
                ui.label(
                    RichText::new(
                        "No open films match. Try a broader word, like “western” or “Chaplin”.",
                    )
                    .color(MUTED),
                );
            });
        }
        ui.horizontal(|ui| {
            ui.add_space(MARGIN);
            ui.set_max_width(ui.available_width() - MARGIN);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(24.0, 24.0);
                for item in &discover.results {
                    card(ui, item, "results", actions);
                }
            });
        });
        return;
    }

    // Rows from installed add-ons; a title already shown in an earlier row is
    // left out of later ones.
    let mut shown = std::collections::HashSet::new();
    for (heading_text, cards) in &snap.addon_shelves {
        let cards: Vec<_> = cards
            .iter()
            .filter(|c| shown.insert(c.id.clone()))
            .collect();
        if cards.is_empty() {
            continue;
        }
        heading(ui, heading_text);
        ScrollArea::horizontal()
            .id_salt(("addon", heading_text))
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 18.0;
                    ui.add_space(MARGIN - 18.0);
                    for card in cards {
                        if super::posters::card(ui, heading_text, card).clicked() {
                            actions.push(Action::OpenTitle(Box::new(card.clone())));
                        }
                    }
                    ui.add_space(MARGIN);
                });
            });
        ui.add_space(10.0);
    }

    if discover.shelves.is_empty() && discover.loading {
        ui.horizontal(|ui| {
            ui.add_space(MARGIN);
            ui.spinner();
            ui.label(RichText::new("Loading the Internet Archive…").color(MUTED));
        });
    }
    for shelf in &discover.shelves {
        heading(ui, &shelf.title);
        ScrollArea::horizontal()
            .id_salt(&shelf.title)
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 24.0;
                    ui.add_space(MARGIN - 24.0);
                    for item in &shelf.items {
                        card(ui, item, &shelf.title, actions);
                    }
                    ui.add_space(MARGIN);
                });
            });
        ui.add_space(10.0);
    }
    ui.add_space(40.0);
}

fn heading(ui: &mut Ui, text: &str) {
    widgets::section_header(ui, text, None);
}

/// Wide card for an Archive item. Clicking plays; the plus button only adds it to the library.
fn card(ui: &mut Ui, item: &CatalogItem, row: &str, actions: &mut Vec<Action>) {
    let subtitle = item.year.map_or_else(
        || "Internet Archive".to_owned(),
        |y| format!("{y} · Internet Archive"),
    );
    let card = Card {
        id: &item.id,
        title: &item.title,
        subtitle: &subtitle,
        image: CardImage {
            url: Some(&item.poster_url),
            aspect: 4.0 / 3.0,
        },
        badge: Some(("Open".to_owned(), Color32::from_rgb(40, 120, 90))),
        progress: None,
    };
    let (response, image) = widgets::card(ui, row, &card);
    if response.hovered() || ui.rect_contains_pointer(image) {
        let add = Rect::from_min_size(image.right_top() + vec2(-46.0, 12.0), vec2(34.0, 30.0));
        let button = egui::Button::new(icons::sized(Icon::Plus, 16.0))
            .fill(Color32::from_black_alpha(180))
            .corner_radius(10);
        if ui
            .place(add, button)
            .on_hover_text("Add to My Library without playing")
            .clicked()
        {
            actions.push(Action::AddFromCatalog {
                item: item.clone(),
                play: false,
            });
            return;
        }
    }
    let response = if item.description.is_empty() {
        response
    } else {
        response.on_hover_ui(|ui| {
            ui.set_max_width(360.0);
            ui.label(RichText::new(&item.title).strong().color(ACCENT));
            ui.label(truncate(&item.description, 400));
        })
    };
    if response.hovered() {
        actions.push(Action::HoverCatalog(item.clone()));
    }
    if response.clicked() {
        actions.push(Action::AddFromCatalog {
            item: item.clone(),
            play: true,
        });
    }
}

fn truncate(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_owned()
    } else {
        format!("{}…", text.chars().take(max).collect::<String>())
    }
}
