//! The Library page: every saved title as a poster grid, sortable, with a Random
//! Pick for when nothing comes to mind.

use eframe::egui::{self, Color32, FontId, Rect, RichText, Ui, pos2, vec2};
use torrent::controller::{Command, Snapshot, TitleView};
use torrent::discovery::TitleCard;

use super::icons::{self, Icon};
use super::theme::{self, ACCENT, GOOD, MARGIN, MUTED, TEXT};
use super::{Action, posters};

const GAP: f32 = 22.0;

/// Which titles the grid shows.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Shelf {
    #[default]
    All,
    Watchlist,
    Favorites,
    Following,
}

impl Shelf {
    const ALL: [(Self, &'static str); 4] = [
        (Self::All, "All"),
        (Self::Watchlist, "Watchlist"),
        (Self::Favorites, "Favorites"),
        (Self::Following, "Following"),
    ];

    const fn keeps(self, title: &TitleView) -> bool {
        match self {
            Self::All => true,
            Self::Watchlist => title.watchlist,
            Self::Favorites => title.favorite,
            Self::Following => title.follow,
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
    show_with_default(ui, snap, None, actions);
}

/// Shows only titles stored on disk (`Downloads` sidebar item).
pub fn show_downloads(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    show_with_default(ui, snap, Some(Sort::OnDisk), actions);
}

fn show_with_default(
    ui: &mut Ui,
    snap: &Snapshot,
    forced_sort: Option<Sort>,
    actions: &mut Vec<Action>,
) {
    let id = ui.scope_id().with("library-sort");
    let mut sort: Sort =
        forced_sort.unwrap_or_else(|| ui.data_mut(|d| d.get_temp(id)).unwrap_or_default());
    let shelf_id = id.with("shelf");
    let mut shelf: Shelf = ui.data_mut(|d| d.get_temp(shelf_id)).unwrap_or_default();
    let sidebar_shelf_id = egui::Id::NULL.with("library-shelf");
    if let Some(idx) = ui
        .ctx()
        .data_mut(|d| d.remove_temp::<usize>(sidebar_shelf_id))
    {
        shelf = match idx {
            1 => Shelf::Watchlist,
            2 => Shelf::Favorites,
            3 => Shelf::Following,
            _ => Shelf::All,
        };
    }
    let offline = snap.settings.offline_mode || snap.auto_offline;
    let mut titles: Vec<&TitleView> = snap
        .titles
        .iter()
        .filter(|t| shelf.keeps(t) && (!offline || t.bytes_on_disk > 0))
        .collect();

    ui.add_space(28.0);
    ui.horizontal(|ui| {
        ui.add_space(MARGIN);
        ui.label(RichText::new("Library").size(28.0).strong());
        ui.add_space(10.0);
        ui.label(
            RichText::new(format!("{} titles", titles.len()))
                .size(13.5)
                .color(MUTED),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add_space(MARGIN);
            let unfinished: Vec<&TitleView> = titles
                .iter()
                .copied()
                .filter(|t| t.total == 0 || t.watched < t.total)
                .collect();
            let random = ui.add_enabled(
                !unfinished.is_empty(),
                egui::Button::new(
                    RichText::new(icons::with_label(Icon::Shuffle, "Random pick")).size(13.5),
                )
                .corner_radius(16)
                .min_size(vec2(0.0, 32.0)),
            );
            if random
                .on_hover_text("Open a title you haven't finished, at random")
                .clicked()
                && let Some(pick) = pick_random(&unfinished)
            {
                actions.push(Action::OpenLibraryTitle(pick.id.clone()));
            }
        });
    });
    ui.add_space(14.0);
    ui.horizontal_wrapped(|ui| {
        ui.add_space(MARGIN);
        for (option, name) in Shelf::ALL {
            let count = snap.titles.iter().filter(|t| option.keeps(t)).count();
            if theme::pill(ui, &format!("{name}  {count}"), shelf == option).clicked() {
                shelf = option;
            }
        }
        ui.add_space(8.0);
        ui.separator();
        ui.add_space(8.0);
        for (option, name) in Sort::ALL {
            if theme::pill(ui, name, sort == option).clicked() {
                sort = option;
            }
        }
    });
    ui.data_mut(|d| {
        d.insert_temp(id, sort);
        d.insert_temp(shelf_id, shelf);
    });
    ui.add_space(20.0);

    sort.apply(&mut titles);
    if titles.is_empty() {
        ui.horizontal(|ui| {
            ui.add_space(MARGIN);
            ui.label(
                RichText::new(match (snap.titles.is_empty(), shelf, sort) {
                    (true, _, _) => {
                        "Nothing saved yet. Titles you play from Home or Search show up here."
                    }
                    (_, Shelf::Watchlist, _) => {
                        "Your Watchlist is empty. Add titles from their page in Search."
                    }
                    (_, Shelf::Favorites, _) => {
                        "No favorites yet. Use the heart on a title's page."
                    }
                    (_, Shelf::Following, _) => {
                        "You don't follow any series. Use Follow on a series' page."
                    }
                    (_, Shelf::All, _) => "Nothing downloaded right now.",
                })
                .color(MUTED),
            );
        });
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
        Some((icons::with_label(Icon::Pin, "Kept"), GOOD))
    } else if title.bytes_on_disk > 0 {
        Some((
            icons::with_label(Icon::HardDrive, &theme::format_bytes(title.bytes_on_disk)),
            TEXT,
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
                    .color(theme::ERROR),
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
