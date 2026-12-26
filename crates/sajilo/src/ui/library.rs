//! The Library page: every saved title as a poster grid, sortable, with a Random
//! Pick for when nothing comes to mind.

use crate::ui::i18n::{t, tf};
use eframe::egui::{self, Color32, FontId, Rect, RichText, Ui, pos2, vec2};
use torrent::controller::{Command, Snapshot, TitleView};
use torrent::discovery::TitleCard;

use super::filters::What;
use super::icons::{self, Icon};
use super::theme::{self, ACCENT, MARGIN};
use super::{Action, posters};

const GAP: f32 = 22.0;

/// Which titles the grid shows.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Shelf {
    #[default]
    All,
    Watchlist,
    Favorites,
    Following,
    NeedsMatch,
}

impl Shelf {
    const ALL: [(Self, &'static str); 5] = [
        (Self::All, "All"),
        (Self::Watchlist, "Watchlist"),
        (Self::Favorites, "Favorites"),
        (Self::Following, "Following"),
        (Self::NeedsMatch, "Needs a match"),
    ];

    const fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Watchlist => "Watchlist",
            Self::Favorites => "Favorites",
            Self::Following => "Following",
            Self::NeedsMatch => "Needs a match",
        }
    }

    const fn keeps(self, title: &TitleView) -> bool {
        match self {
            Self::All => true,
            Self::Watchlist => title.watchlist,
            Self::Favorites => title.favorite,
            Self::Following => title.follow,
            Self::NeedsMatch => title.needs_match,
        }
    }
}

/// Which source kind the grid shows.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum SourceFilter {
    #[default]
    All,
    YourFiles,
    Servers,
    Downloaded,
    Streaming,
}

impl SourceFilter {
    const ALL: [(Self, &'static str); 5] = [
        (Self::All, "All sources"),
        (Self::YourFiles, "Your files"),
        (Self::Servers, "Servers"),
        (Self::Downloaded, "Downloaded"),
        (Self::Streaming, "Streaming"),
    ];

    const fn label(self) -> &'static str {
        match self {
            Self::All => "All sources",
            Self::YourFiles => "Your files",
            Self::Servers => "Servers",
            Self::Downloaded => "Downloaded",
            Self::Streaming => "Streaming",
        }
    }

    const fn keeps(self, title: &TitleView) -> bool {
        match self {
            Self::All => true,
            Self::YourFiles => title.has_local_file,
            Self::Servers => title.has_server,
            Self::Downloaded => title.bytes_on_disk > 0 || title.keep_downloaded,
            Self::Streaming => {
                !title.has_local_file && !title.has_server && title.bytes_on_disk == 0
            }
        }
    }
}

/// How the grid is ordered.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Sort {
    #[default]
    RecentlyWatched,
    RecentlyAdded,
    Name,
    OnDisk,
}

impl Sort {
    const ALL: [(Self, &'static str); 4] = [
        (Self::RecentlyWatched, "Recently watched"),
        (Self::RecentlyAdded, "Recently added"),
        (Self::Name, "A–Z"),
        (Self::OnDisk, "Downloaded"),
    ];

    const fn label(self) -> &'static str {
        match self {
            Self::RecentlyWatched => "Recently watched",
            Self::RecentlyAdded => "Recently added",
            Self::Name => "A–Z",
            Self::OnDisk => "Downloaded",
        }
    }

    fn apply(self, titles: &mut Vec<&TitleView>) {
        match self {
            Self::RecentlyWatched => titles.sort_by_key(|t| {
                (
                    std::cmp::Reverse(t.last_watched_at),
                    std::cmp::Reverse(t.added_at),
                )
            }),
            Self::RecentlyAdded => titles.sort_by_key(|t| std::cmp::Reverse(t.added_at)),
            Self::Name => titles.sort_by_cached_key(|t| sort_name(&t.name)),
            Self::OnDisk => {
                titles.retain(|t| t.bytes_on_disk > 0 || t.keep_downloaded);
                titles.sort_by_key(|t| std::cmp::Reverse(t.bytes_on_disk));
            }
        }
    }
}

/// The name without a leading "The"/"A", lowercased, for A–Z.
fn sort_name(name: &str) -> String {
    let lower = name.to_lowercase();
    for article in ["the ", "a ", "an "] {
        if let Some(rest) = lower.strip_prefix(article) {
            return rest.to_owned();
        }
    }
    lower
}

/// A library title as a poster card.
pub fn card_of(title: &TitleView) -> TitleCard {
    TitleCard {
        id: title.id.clone(),
        kind: title.kind,
        name: title.name.clone(),
        year: title.year,
        poster: title.poster_url.clone(),
        overview: title.overview.clone(),
        source: "your library".to_owned(),
        rating: title.rating,
        genres: title.genres.clone(),
        popularity: 0,
    }
}

pub fn show(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    show_with_default(ui, snap, None, None, actions);
}

/// Shows a dedicated collection (`Watchlist`, `Favorites`, or `Following`).
pub fn show_shelf(ui: &mut Ui, snap: &Snapshot, shelf: Shelf, actions: &mut Vec<Action>) {
    show_with_default(ui, snap, None, Some(shelf), actions);
}

/// Pickers for movies or series and for a genre, of those the library has.
fn kind_and_genre(
    ui: &mut Ui,
    id: egui::Id,
    titles: &[TitleView],
    what: &mut What,
    genre: &mut Option<&'static str>,
) {
    let kinds = [
        (What::All, t("Movies and series")),
        (What::Movies, t("Movies")),
        (What::Series, t("Series")),
    ];
    let shown = kinds
        .iter()
        .find(|(w, _)| w == what)
        .map_or("", |(_, name)| name);
    egui::ComboBox::from_id_salt(id.with("kind"))
        .selected_text(RichText::new(shown).size(14.0))
        .show_ui(ui, |ui| {
            for (option, name) in kinds {
                ui.selectable_value(what, option, name);
            }
        });
    egui::ComboBox::from_id_salt(id.with("genre"))
        .selected_text(RichText::new(genre.unwrap_or(t("Any genre"))).size(14.0))
        .height(420.0)
        .show_ui(ui, |ui| {
            ui.selectable_value(genre, None, t("Any genre"));
            for g in torrent::genres::ALL {
                let there = titles
                    .iter()
                    .any(|t| what.keeps(t.kind) && t.genres.contains(&g.name));
                if there || *genre == Some(g.name) {
                    ui.selectable_value(genre, Some(g.name), t(g.name));
                }
            }
        });
}

fn show_with_default(
    ui: &mut Ui,
    snap: &Snapshot,
    forced_sort: Option<Sort>,
    forced_shelf: Option<Shelf>,
    actions: &mut Vec<Action>,
) {
    let id = ui.scope_id().with("library-sort");
    let mut sort: Sort =
        forced_sort.unwrap_or_else(|| ui.data_mut(|d| d.get_temp(id)).unwrap_or_default());
    let shelf_id = id.with("shelf");
    let mut shelf: Shelf =
        forced_shelf.unwrap_or_else(|| ui.data_mut(|d| d.get_temp(shelf_id)).unwrap_or_default());
    let dedicated = forced_shelf.is_some() || forced_sort.is_some();
    let src_id = id.with("source-filter");
    let mut source_filter: SourceFilter = if dedicated {
        SourceFilter::All
    } else {
        ui.data_mut(|d| d.get_temp(src_id)).unwrap_or_default()
    };
    let kind_id = id.with("kind-genre");
    let (mut what, mut genre): (What, Option<&'static str>) = if dedicated {
        (What::All, None)
    } else {
        ui.data(|d| d.get_temp(kind_id)).unwrap_or_default()
    };
    let offline = snap.settings.offline_mode || snap.auto_offline;
    let mut titles: Vec<&TitleView> = snap
        .titles
        .iter()
        .filter(|t| shelf.keeps(t) && source_filter.keeps(t) && (!offline || t.bytes_on_disk > 0))
        .filter(|t| what.keeps(t.kind) && genre.is_none_or(|g| t.genres.contains(&g)))
        .collect();
    sort.apply(&mut titles);

    if dedicated && titles.is_empty() {
        empty_state(
            ui,
            shelf,
            forced_sort == Some(Sort::OnDisk),
            snap.titles.is_empty(),
            actions,
        );
        return;
    }

    let pick_id = id.with("pick");
    let mut pick: Option<String> = ui.data_mut(|d| d.get_temp(pick_id)).flatten();
    let unfinished: Vec<&TitleView> = titles
        .iter()
        .copied()
        .filter(|t| t.total == 0 || t.watched < t.total)
        .collect();
    let width = 2.0f32.mul_add(-MARGIN, ui.available_width()).max(320.0);
    let heading = if forced_sort == Some(Sort::OnDisk) {
        t("Downloaded")
    } else if dedicated {
        t(shelf.label())
    } else {
        t("Library")
    };
    let on_disk: u64 = titles.iter().map(|t| t.bytes_on_disk).sum();
    let going = titles
        .iter()
        .filter(|t| t.watched > 0 && t.watched < t.total)
        .count();

    let mut bar = Vec::new();
    if on_disk > 0 {
        bar.push((theme::format_bytes(on_disk), "on this computer".to_owned()));
    }
    if going > 0 {
        bar.push((going.to_string(), "in progress".to_owned()));
    }
    theme::publish_bar_stats(ui.ctx(), bar);
    ui.add_space(28.0);
    ui.horizontal(|ui| {
        ui.add_space(MARGIN);
        ui.vertical(|ui| {
            ui.set_width(width);
            let numbers = |ui: &mut Ui| {
                let word = if titles.len() == 1 { "title" } else { "titles" };
                theme::two_tone(ui, heading, &tf(format!("{} {word}", titles.len())), 40.0);
            };
            let tools = |ui: &mut Ui,
                         sort: &mut Sort,
                         source: &mut SourceFilter,
                         pick: &mut Option<String>| {
                if !dedicated {
                    egui::ComboBox::from_id_salt(src_id.with("combo"))
                        .selected_text(RichText::new(t(source.label())).size(14.0))
                        .height(400.0)
                        .show_ui(ui, |ui| {
                            for (option, name) in SourceFilter::ALL {
                                ui.selectable_value(source, option, t(name));
                            }
                        });
                    egui::ComboBox::from_id_salt(id.with("combo"))
                        .selected_text(
                            RichText::new(tf(format!("Sort: {}", t(sort.label())))).size(14.0),
                        )
                        .show_ui(ui, |ui| {
                            for (option, name) in Sort::ALL {
                                ui.selectable_value(sort, option, t(name));
                            }
                        });
                }
                if !unfinished.is_empty()
                    && ui
                        .add(
                            egui::Button::new(
                                RichText::new(icons::with_label(Icon::Shuffle, t("Surprise me")))
                                    .size(14.0)
                                    .family(theme::semibold())
                                    .color(theme::bg()),
                            )
                            .fill(theme::text())
                            .stroke(egui::Stroke::NONE)
                            .corner_radius(theme::CONTROL_RADIUS)
                            .min_size(vec2(0.0, theme::CONTROL_H)),
                        )
                        .on_hover_text(t("Pick something you haven't finished"))
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                {
                    *pick = pick_random(&unfinished).map(|t| t.id.clone());
                }
            };
            theme::header_row(ui, 1000.0, numbers, |ui| {
                tools(ui, &mut sort, &mut source_filter, &mut pick);
            });
            if !dedicated {
                ui.add_space(24.0);
                let needs_match = snap.titles.iter().any(|t| t.needs_match);
                let shelves: Vec<(Shelf, &str)> = Shelf::ALL
                    .into_iter()
                    .filter(|(option, _)| {
                        !matches!(option, Shelf::NeedsMatch)
                            || needs_match
                            || shelf == Shelf::NeedsMatch
                    })
                    .collect();
                let labels: Vec<String> = shelves
                    .iter()
                    .map(|(option, name)| {
                        let count = snap.titles.iter().filter(|t| option.keeps(t)).count();
                        format!("{name}  {count}")
                    })
                    .collect();
                let selected = shelves.iter().position(|(o, _)| *o == shelf).unwrap_or(0);
                ui.horizontal_wrapped(|ui| {
                    if let Some(i) = theme::segmented_tabs(
                        ui,
                        shelf_id.with("tabs"),
                        &labels,
                        selected,
                        false,
                        true,
                        0.0,
                        44.0,
                    ) {
                        shelf = shelves[i].0;
                    }
                    kind_and_genre(ui, kind_id, &snap.titles, &mut what, &mut genre);
                });
            }
            if let Some(chosen) = pick
                .as_ref()
                .and_then(|p| snap.titles.iter().find(|t| &t.id == p))
            {
                ui.add_space(20.0);
                if !pick_banner(ui, chosen, &unfinished, &mut pick, actions) {
                    pick = None;
                }
            }
        });
    });
    ui.data_mut(|d| {
        if forced_sort.is_none() {
            d.insert_temp(id, sort);
        }
        if forced_shelf.is_none() {
            d.insert_temp(shelf_id, shelf);
        }
        if !dedicated {
            d.insert_temp(src_id, source_filter);
            d.insert_temp(kind_id, (what, genre));
        }
        d.insert_temp(pick_id, pick);
    });
    ui.add_space(28.0);

    if titles.is_empty() && (what != What::All || genre.is_some()) {
        ui.vertical_centered(|ui| {
            ui.label(RichText::new(t("Nothing fits these filters")).size(18.0));
            ui.add_space(12.0);
            if theme::secondary_button(ui, t("Clear filters")).clicked() {
                ui.data_mut(|d| d.remove::<(What, Option<&'static str>)>(kind_id));
            }
        });
        return;
    }
    if titles.is_empty() {
        empty_state(ui, shelf, false, snap.titles.is_empty(), actions);
        return;
    }
    let width = 2.0f32.mul_add(-MARGIN, ui.available_width());
    let per_row = posters::per_row(width, GAP);
    for chunk in titles.chunks(per_row) {
        if !theme::row_on_screen(ui, posters::WIDTH.mul_add(1.5, posters::CAPTION)) {
            ui.add_space(22.0);
            continue;
        }
        ui.horizontal(|ui| {
            ui.add_space(MARGIN);
            ui.spacing_mut().item_spacing.x = GAP;
            for title in chunk {
                library_card(ui, title, actions);
            }
        });
        ui.add_space(22.0);
    }
    ui.add_space(40.0);
}

fn library_card(ui: &mut Ui, title: &TitleView, actions: &mut Vec<Action>) {
    let response = posters::card(ui, "library", &card_of(title));
    let image = Rect::from_min_size(
        response.rect.min,
        vec2(posters::WIDTH, posters::WIDTH * 1.5),
    );
    theme::on_dark(|| badges(ui, title, image));
    if response.clicked() {
        actions.push(Action::OpenLibraryTitle(title.id.clone()));
    }
    response.context_menu(|ui| menu(ui, title, actions));
}

/// Progress along the bottom of the poster, and a chip for what is on disk.
fn badges(ui: &Ui, title: &TitleView, image: Rect) {
    let painter = ui.painter();
    if title.total > 0 && title.watched > 0 {
        #[expect(clippy::cast_precision_loss, reason = "episode counts")]
        let fraction = title.watched as f32 / title.total as f32;
        let line = Rect::from_min_max(
            pos2(image.left() + 10.0, image.bottom() - 10.0),
            pos2(image.right() - 10.0, image.bottom() - 7.0),
        );
        theme::progress_line(ui, line, fraction, ACCENT);
    }
    let chip = if title.keep_downloaded {
        Some((icons::with_label(Icon::Pin, t("Kept")), theme::good()))
    } else if title.has_local_file {
        Some((
            icons::with_label(Icon::FolderOpen, t("File")),
            theme::good(),
        ))
    } else if title.has_server {
        Some((icons::with_label(Icon::ServerCog, t("Server")), ACCENT))
    } else if title.bytes_on_disk > 0 {
        Some((
            icons::with_label(Icon::HardDrive, &theme::format_bytes(title.bytes_on_disk)),
            theme::text(),
        ))
    } else {
        None
    };
    // The best there is, in the other corner; plain 1080p is no news.
    if let Some(best) = title.quality.first().filter(|q| **q != "1080p") {
        let galley = painter.layout_no_wrap(
            (*best).to_owned(),
            FontId::proportional(11.5),
            theme::text(),
        );
        let size = galley.size() + vec2(14.0, 8.0);
        let rect = Rect::from_min_size(pos2(image.right() - 8.0 - size.x, image.top() + 8.0), size);
        painter.rect_filled(rect, theme::RADIUS_SM, Color32::from_black_alpha(190));
        painter.galley(rect.min + vec2(7.0, 4.0), galley, theme::text());
    }
    if let Some((text, color)) = chip {
        let galley = painter.layout_no_wrap(text, FontId::proportional(11.5), color);
        let rect = Rect::from_min_size(image.min + vec2(8.0, 8.0), galley.size() + vec2(14.0, 8.0));
        painter.rect_filled(rect, theme::RADIUS_SM, Color32::from_black_alpha(190));
        painter.galley(rect.min + vec2(7.0, 4.0), galley, color);
    }
}

fn menu(ui: &mut Ui, title: &TitleView, actions: &mut Vec<Action>) {
    let keep_text = if title.keep_downloaded {
        t("Stop keeping downloaded")
    } else {
        t("Keep downloaded")
    };
    if ui.button(icons::with_label(Icon::Pin, keep_text)).clicked() {
        actions.push(Action::Send(Command::SetKeepDownloaded {
            title: title.id.clone(),
            keep: !title.keep_downloaded,
        }));
        ui.close();
    }
    let finished = title.total > 0 && title.watched >= title.total;
    let watched_text = if finished {
        t("Mark all unwatched")
    } else {
        t("Mark all watched")
    };
    if ui
        .button(icons::with_label(Icon::Check, watched_text))
        .clicked()
    {
        actions.push(Action::Send(Command::SetVideoWatched {
            title: title.id.clone(),
            video_key: None,
            watched: !finished,
        }));
        ui.close();
    }
    ui.separator();
    if ui
        .button(icons::with_label(Icon::X, t("Remove from library")))
        .on_hover_text(t(
            "Forget the title and its progress; downloaded files stay on disk",
        ))
        .clicked()
    {
        actions.push(Action::Send(Command::RemoveTitle {
            title: title.id.clone(),
            delete_files: false,
        }));
        ui.close();
    }
    if title.bytes_on_disk > 0
        && ui
            .button(
                RichText::new(icons::with_label(
                    Icon::Trash2,
                    t("Remove and delete files"),
                ))
                .color(theme::error()),
            )
            .clicked()
    {
        actions.push(Action::Send(Command::RemoveTitle {
            title: title.id.clone(),
            delete_files: true,
        }));
        ui.close();
    }
}

/// Centered blank state for empty collections or library views.
fn empty_state(
    ui: &mut Ui,
    shelf: Shelf,
    downloads_only: bool,
    library_empty: bool,
    actions: &mut Vec<Action>,
) {
    let (icon, title, subtitle) = match (downloads_only, library_empty, shelf) {
        (true, _, _) => (
            Icon::Download,
            t("No downloads yet"),
            t("Download a movie or episode to watch it offline."),
        ),
        (_, _, Shelf::Watchlist) => (
            Icon::Star,
            t("Your Watchlist is empty"),
            t("Add a movie or series from Home or Search to save it for later."),
        ),
        (_, _, Shelf::Favorites) => (
            Icon::Heart,
            t("No favorites yet"),
            t("Use the heart on a movie or series page to add it to Favorites."),
        ),
        (_, _, Shelf::Following) => (
            Icon::Bell,
            t("Not following any series"),
            t("Open a series page and click Follow to track new episodes."),
        ),
        (_, _, Shelf::NeedsMatch) => (
            Icon::Check,
            t("Every local folder is matched"),
            t("All your local files are matched to TMDB titles."),
        ),
        (_, true, Shelf::All) => (
            Icon::Film,
            t("Your library is empty"),
            t("Add a movie or series from Home or Search to get started."),
        ),
        (_, false, Shelf::All) => (
            Icon::Download,
            t("Nothing downloaded right now"),
            t("Download a movie or episode to keep it cached for offline playback."),
        ),
    };

    let top_pad = ((ui.available_height() - 180.0) * 0.38).max(48.0);
    ui.add_space(top_pad);
    ui.vertical_centered(|ui| {
        let (badge, _) = ui.allocate_exact_size(vec2(72.0, 72.0), egui::Sense::hover());
        ui.painter().rect(
            badge,
            18.0,
            theme::surface(),
            egui::Stroke::new(1.0, theme::border()),
            egui::StrokeKind::Inside,
        );
        ui.painter().text(
            badge.center(),
            egui::Align2::CENTER_CENTER,
            icons::icon(icon),
            FontId::proportional(32.0),
            theme::muted(),
        );
        ui.add_space(16.0);
        ui.label(
            RichText::new(title)
                .size(18.0)
                .strong()
                .color(theme::text()),
        );
        ui.add_space(6.0);
        ui.label(RichText::new(subtitle).size(13.5).color(theme::muted()));
        // Matched folders are good news: nothing to do.
        if shelf == Shelf::NeedsMatch && !downloads_only {
            return;
        }
        ui.add_space(16.0);
        if theme::primary_button(ui, t("Find something to watch")).clicked() {
            actions.push(Action::Home);
        }
    });
}

/// The red bar for Surprise me: the pick, Play, another, or close. Returns
/// false when closed.
fn pick_banner(
    ui: &mut Ui,
    title: &TitleView,
    unfinished: &[&TitleView],
    pick: &mut Option<String>,
    actions: &mut Vec<Action>,
) -> bool {
    let white = Color32::WHITE;
    let mut open = true;
    egui::Frame::new()
        .fill(ACCENT)
        .corner_radius(theme::RADIUS_PANEL)
        .inner_margin(vec2(24.0, 20.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 20.0;
                let (poster, _) = ui.allocate_exact_size(vec2(52.0, 76.0), egui::Sense::hover());
                let (top, bottom) = theme::title_colors(&title.name);
                theme::cover_or_colors(
                    ui,
                    title.poster_url.as_deref(),
                    poster,
                    2.0 / 3.0,
                    4,
                    (top, bottom),
                );
                ui.vertical(|ui| {
                    ui.add_space(14.0);
                    theme::two_tone_in(
                        ui,
                        &title.name,
                        "Tonight\u{2019}s pick from your library",
                        18.0,
                        white,
                        Color32::from_white_alpha(180),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new(icons::icon(Icon::X)).size(16.0).color(white),
                            )
                            .fill(Color32::from_white_alpha(40))
                            .stroke(egui::Stroke::NONE)
                            .corner_radius(theme::RADIUS_MD)
                            .min_size(vec2(48.0, 48.0)),
                        )
                        .on_hover_text(t("Close"))
                        .clicked()
                    {
                        open = false;
                    }
                    if unfinished.len() > 1
                        && ui
                            .add(
                                egui::Button::new(
                                    RichText::new(icons::icon(Icon::Shuffle))
                                        .size(16.0)
                                        .color(white),
                                )
                                .fill(Color32::from_white_alpha(40))
                                .stroke(egui::Stroke::NONE)
                                .corner_radius(theme::RADIUS_MD)
                                .min_size(vec2(48.0, 48.0)),
                            )
                            .on_hover_text(t("Pick another"))
                            .clicked()
                    {
                        let others: Vec<&TitleView> = unfinished
                            .iter()
                            .copied()
                            .filter(|t| t.id != title.id)
                            .collect();
                        *pick = pick_random(&others).map(|t| t.id.clone());
                    }
                    let play = title.up_next.is_some();
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new(if play { "\u{25B6}  Play" } else { t("Open") })
                                    .size(15.0)
                                    .strong()
                                    .color(ACCENT),
                            )
                            .fill(white)
                            .stroke(egui::Stroke::NONE)
                            .corner_radius(theme::RADIUS_MD)
                            .min_size(vec2(110.0, 48.0)),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                    {
                        actions.push(if play {
                            Action::ResumeTitle(title.id.clone())
                        } else {
                            Action::OpenLibraryTitle(title.id.clone())
                        });
                        open = false;
                    }
                });
            });
        });
    open
}

/// One title at random, seeded from the clock.
fn pick_random<'a>(titles: &[&'a TitleView]) -> Option<&'a TitleView> {
    if titles.is_empty() {
        return None;
    }
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    let index = usize::try_from(nanos).unwrap_or(0) % titles.len();
    Some(titles[index])
}
