//! The Library page: every saved title as a poster grid, sortable, with a Random
//! Pick for when nothing comes to mind.

use eframe::egui::{self, Color32, FontId, Rect, RichText, Ui, pos2, vec2};
use torrent::controller::{Command, Snapshot, TitleView};
use torrent::discovery::TitleCard;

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
    }
}

pub fn show(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    show_with_default(ui, snap, None, None, actions);
}

/// Shows a dedicated collection (`Watchlist`, `Favorites`, or `Following`).
pub fn show_shelf(ui: &mut Ui, snap: &Snapshot, shelf: Shelf, actions: &mut Vec<Action>) {
    show_with_default(ui, snap, None, Some(shelf), actions);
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
    let offline = snap.settings.offline_mode || snap.auto_offline;
    let mut titles: Vec<&TitleView> = snap
        .titles
        .iter()
        .filter(|t| shelf.keeps(t) && source_filter.keeps(t) && (!offline || t.bytes_on_disk > 0))
        .collect();
    sort.apply(&mut titles);

    if dedicated && titles.is_empty() {
        empty_state(
            ui,
            shelf,
            forced_sort == Some(Sort::OnDisk),
            snap.titles.is_empty(),
        );
        return;
    }

    ui.add_space(20.0);
    ui.horizontal(|ui| {
        ui.add_space(MARGIN);
        ui.label(
            RichText::new(format!("{} titles", titles.len()))
                .size(13.5)
                .color(theme::muted()),
        );
        if !dedicated {
            ui.add_space(12.0);
            let shelf_count = snap.titles.iter().filter(|t| shelf.keeps(t)).count();
            egui::ComboBox::from_id_salt(shelf_id.with("combo"))
                .selected_text(format!("{} ({shelf_count})", shelf.label()))
                .show_ui(ui, |ui| {
                    for (option, name) in Shelf::ALL {
                        let count = snap.titles.iter().filter(|t| option.keeps(t)).count();
                        ui.selectable_value(&mut shelf, option, format!("{name} ({count})"));
                    }
                });
            ui.add_space(6.0);
            egui::ComboBox::from_id_salt(id.with("combo"))
                .selected_text(sort.label())
                .show_ui(ui, |ui| {
                    for (option, name) in Sort::ALL {
                        ui.selectable_value(&mut sort, option, name);
                    }
                });
            ui.add_space(6.0);
            egui::ComboBox::from_id_salt(src_id.with("combo"))
                .selected_text(source_filter.label())
                .show_ui(ui, |ui| {
                    for (option, name) in SourceFilter::ALL {
                        ui.selectable_value(&mut source_filter, option, name);
                    }
                });
            let needs_match_count = snap.titles.iter().filter(|t| t.needs_match).count();
            if needs_match_count > 0 {
                ui.add_space(6.0);
                let active = shelf == Shelf::NeedsMatch;
                let chip_label = icons::with_label(
                    Icon::Search,
                    &format!("Needs a match ({needs_match_count})"),
                );
                if theme::pill(ui, &chip_label, active)
                    .on_hover_text("Show local folders that couldn't be matched on TMDB yet")
                    .clicked()
                {
                    shelf = if active {
                        Shelf::All
                    } else {
                        Shelf::NeedsMatch
                    };
                }
            }
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add_space(MARGIN);
            let unfinished: Vec<&TitleView> = titles
                .iter()
                .copied()
                .filter(|t| t.total == 0 || t.watched < t.total)
                .collect();
            if !unfinished.is_empty() {
                let label = icons::with_label(Icon::Shuffle, "Random pick");
                let random = theme::Btn::new(&label, theme::Kind::Secondary)
                    .size(theme::Size::Small)
                    .show(ui);
                if random
                    .on_hover_text("Open a title you haven't finished, at random")
                    .clicked()
                    && let Some(pick) = pick_random(&unfinished)
                {
                    actions.push(Action::OpenLibraryTitle(pick.id.clone()));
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
        }
    });
    ui.add_space(20.0);

    if titles.is_empty() {
        empty_state(ui, shelf, false, snap.titles.is_empty());
        return;
    }
    let width = 2.0f32.mul_add(-MARGIN, ui.available_width());
    let per_row = posters::per_row(width, GAP);
    for chunk in titles.chunks(per_row) {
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
    badges(ui, title, image);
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
        Some((icons::with_label(Icon::Pin, "Kept"), theme::good()))
    } else if title.has_local_file {
        Some((icons::with_label(Icon::FolderOpen, "File"), theme::good()))
    } else if title.has_server {
        Some((icons::with_label(Icon::ServerCog, "Server"), ACCENT))
    } else if title.bytes_on_disk > 0 {
        Some((
            icons::with_label(Icon::HardDrive, &theme::format_bytes(title.bytes_on_disk)),
            theme::text(),
        ))
    } else {
        None
    };
    if let Some((text, color)) = chip {
        let galley = painter.layout_no_wrap(text, FontId::proportional(11.5), color);
        let rect = Rect::from_min_size(image.min + vec2(8.0, 8.0), galley.size() + vec2(14.0, 8.0));
        painter.rect_filled(rect, 8, Color32::from_black_alpha(190));
        painter.galley(rect.min + vec2(7.0, 4.0), galley, color);
    }
}

fn menu(ui: &mut Ui, title: &TitleView, actions: &mut Vec<Action>) {
    let keep_text = if title.keep_downloaded {
        "Stop keeping downloaded"
    } else {
        "Keep downloaded"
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
        "Mark all unwatched"
    } else {
        "Mark all watched"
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
        .button(icons::with_label(Icon::X, "Remove from library"))
        .on_hover_text("Forget the title and its progress; downloaded files stay on disk")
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
                RichText::new(icons::with_label(Icon::Trash2, "Remove and delete files"))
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
fn empty_state(ui: &mut Ui, shelf: Shelf, downloads_only: bool, library_empty: bool) {
    let (icon, title, subtitle) = match (downloads_only, library_empty, shelf) {
        (true, _, _) => (
            Icon::Download,
            "No downloads yet",
            "Seems empty here. Download a movie or episode to watch it offline.",
        ),
        (_, _, Shelf::Watchlist) => (
            Icon::Star,
            "Your Watchlist is empty",
            "Seems empty here. Add a movie or series from Home or Search to save it for later.",
        ),
        (_, _, Shelf::Favorites) => (
            Icon::Heart,
            "No favorites yet",
            "Seems empty here. Use the heart on a movie or series page to add it to Favorites.",
        ),
        (_, _, Shelf::Following) => (
            Icon::Bell,
            "Not following any series",
            "Seems empty here. Open a series page and click Follow to track new episodes.",
        ),
        (_, _, Shelf::NeedsMatch) => (
            Icon::Check,
            "Every local folder is matched",
            "All your local files are matched to TMDB titles.",
        ),
        (_, true, Shelf::All) => (
            Icon::Film,
            "Your library is empty",
            "Seems empty here. Add a movie or series from Home or Search to get started.",
        ),
        (_, false, Shelf::All) => (
            Icon::Download,
            "Nothing downloaded right now",
            "Download a movie or episode to keep it cached for offline playback.",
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
    });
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
