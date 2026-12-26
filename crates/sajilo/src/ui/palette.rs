//! ⌘K (Ctrl K): one box that opens any title, page, setting or profile.

use crate::ui::i18n::{t, tf};
use eframe::egui::{
    self, Align2, FontId, Key, Modifiers, RichText, Sense, TextEdit, Ui, pos2, vec2,
};
use torrent::controller::{Command, Snapshot};
use torrent::library::TitleKind;
use torrent::search::name_score;

use super::icons::{self, Icon};
use super::{Action, Screen, settings_index, theme};

const WIDTH: f32 = 560.0;
const ROW: f32 = 44.0;
/// The whole box with every row in it.
const FULL: f32 = 540.0;
/// Most rows shown: a longer list means typing one more letter is quicker.
const ROWS: usize = 9;
/// Titles offered before anything is typed.
const RECENT: usize = 5;

/// The pages, with other words people use for them.
const PAGES: &[(Icon, &str, &str, Screen)] = &[
    (Icon::House, "Home", "start", Screen::Home),
    (Icon::Tv, "Series", "shows tv", Screen::Series),
    (Icon::Film, "Movies", "films", Screen::Movies),
    (Icon::Radio, "Live TV", "channels iptv", Screen::Tv),
    (Icon::Library, "Library", "collection", Screen::Library),
    (
        Icon::Download,
        "Downloads",
        "torrents storage",
        Screen::Downloads,
    ),
    (Icon::Star, "Watchlist", "saved later", Screen::Watchlist),
    (
        Icon::Heart,
        "Favorites",
        "favourites liked",
        Screen::Favorites,
    ),
    (Icon::Bell, "Following", "new episodes", Screen::Following),
    (
        Icon::Calendar,
        "Calendar",
        "upcoming schedule",
        Screen::Calendar,
    ),
    (
        Icon::Users,
        "Watch together",
        "party friends",
        Screen::Together,
    ),
    (
        Icon::ChartColumn,
        "Stats",
        "year in review statistics hours watched wrapped",
        Screen::Review,
    ),
    (
        Icon::Settings,
        "Settings",
        "preferences options",
        Screen::Settings,
    ),
];

/// What a row does.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Run {
    Go(Screen),
    Title(String),
    /// Continue a title where it was left.
    Resume(String),
    Setting(&'static str),
    /// Switch to a profile without a PIN.
    Profile(String),
    /// Who's watching, where a PIN can be typed.
    Profiles,
    Appearance,
    Private(bool),
    BigScreen,
    /// Search everything, online too.
    Search(String),
}

#[derive(Clone)]
pub struct Item {
    icon: Icon,
    name: String,
    detail: String,
    run: Run,
}

impl Item {
    fn new(icon: Icon, name: &str, detail: &str, run: Run) -> Self {
        Self {
            icon,
            name: name.to_owned(),
            detail: detail.to_owned(),
            run,
        }
    }
}

/// The best rows for what was typed, best first; recent titles and the pages
/// before anything is.
pub fn find(query: &str, snap: &Snapshot) -> Vec<Item> {
    let query = query.trim();
    if query.is_empty() {
        return suggestions(snap);
    }
    let mut found: Vec<(u32, Item)> = Vec::new();
    for title in snap.titles.iter() {
        let score = name_score(query, &title.name);
        if score > 0 {
            found.push((score + 20, title_item(title, false)));
        }
    }
    for (icon, name, words, screen) in PAGES {
        let score = name_score(query, name)
            .max(name_score(query, t(name)))
            .max(name_score(query, words).min(600));
        found.push((
            score,
            Item::new(*icon, name, t("Page"), Run::Go(screen.clone())),
        ));
    }
    for (words, item) in switches(snap) {
        let score = name_score(query, words).max(name_score(query, &item.name));
        found.push((score.min(700), item));
    }
    for (rank, entry) in (0u32..).zip(settings_index::search(query).into_iter().take(4)) {
        let named = name_score(query, entry.title).max(name_score(query, t(entry.title)));
        let score = named.max(400) - rank;
        let detail = tf(format!("Settings · {}", entry.tab.label()));
        let item = Item::new(
            Icon::Settings,
            entry.title,
            &detail,
            Run::Setting(entry.title),
        );
        found.push((score, item));
    }
    found.retain(|(score, _)| *score > 0);
    // Stable: equal scores keep titles before pages before settings.
    found.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    let mut items: Vec<Item> = found
        .into_iter()
        .map(|(_, item)| item)
        .take(ROWS - 1)
        .collect();
    let everywhere = tf(format!("Search everywhere for “{query}”"));
    items.push(Item::new(
        Icon::Search,
        &everywhere,
        "",
        Run::Search(query.to_owned()),
    ));
    items
}

fn suggestions(snap: &Snapshot) -> Vec<Item> {
    let mut recent: Vec<_> = snap
        .titles
        .iter()
        .filter(|t| t.last_watched_at > 0)
        .collect();
    recent.sort_by_key(|t| std::cmp::Reverse(t.last_watched_at));
    let mut items: Vec<Item> = recent
        .into_iter()
        .take(RECENT)
        .map(|t| title_item(t, true))
        .collect();
    let pages = PAGES
        .iter()
        .map(|(icon, name, _, screen)| Item::new(*icon, name, t("Page"), Run::Go(screen.clone())));
    items.extend(pages.take(ROWS.saturating_sub(items.len())));
    items
}

fn title_item(title: &torrent::controller::TitleView, resume: bool) -> Item {
    let (icon, kind) = match title.kind {
        TitleKind::Movie => (Icon::Film, t("Movie")),
        TitleKind::Series => (Icon::Tv, t("Series")),
    };
    let detail = title
        .year
        .map_or_else(|| kind.to_owned(), |year| format!("{kind} · {year}"));
    if resume {
        let run = Run::Resume(title.id.clone());
        return Item::new(Icon::Play, &title.name, t("Continue watching"), run);
    }
    Item::new(icon, &title.name, &detail, Run::Title(title.id.clone()))
}

/// Things to switch, each with the words that find it.
fn switches(snap: &Snapshot) -> Vec<(&'static str, Item)> {
    let (icon, look) = if snap.settings.light_theme {
        (Icon::Moon, t("Switch to dark"))
    } else {
        (Icon::Sun, t("Switch to light"))
    };
    let private = if snap.private_session {
        t("End private session")
    } else {
        t("Start private session")
    };
    let mut items = vec![
        (
            "switch dark light theme appearance mode",
            Item::new(icon, look, t("Appearance"), Run::Appearance),
        ),
        (
            "start end private session incognito history",
            Item::new(
                Icon::EyeOff,
                private,
                t("Nothing watched is remembered"),
                Run::Private(!snap.private_session),
            ),
        ),
        (
            "big screen mode tv couch sofa game controller gamepad 10-foot",
            Item::new(
                Icon::Tv,
                if snap.settings.big_screen {
                    t("Leave big-screen mode")
                } else {
                    t("Big-screen mode")
                },
                t("Larger, for the sofa and a game controller"),
                Run::BigScreen,
            ),
        ),
    ];
    for profile in &snap.household_profiles {
        if profile.id == snap.active_profile.id {
            continue;
        }
        let run = if profile.pin.is_some() {
            Run::Profiles
        } else {
            Run::Profile(profile.id.clone())
        };
        let name = tf(format!("Switch to {}", profile.name));
        items.push((
            "switch profile user account",
            Item::new(Icon::User, &name, t("Profile"), run),
        ));
    }
    items
}

/// The box: open or not, what is typed, and the row picked with the arrows.
#[derive(Default)]
pub struct Palette {
    open: bool,
    query: String,
    picked: usize,
    /// Worked out when the text changes, not on every frame.
    items: Vec<Item>,
}

impl Palette {
    pub const fn is_open(&self) -> bool {
        self.open
    }

    /// Opens the box, or closes it when it is open.
    pub fn toggle(&mut self, snap: &Snapshot) {
        self.open = !self.open;
        self.query.clear();
        self.picked = 0;
        self.items = if self.open {
            find("", snap)
        } else {
            Vec::new()
        };
    }

    /// Draws the box while it is open. Returns the row that was chosen.
    pub fn show(&mut self, ctx: &egui::Context, snap: &Snapshot) -> Option<Run> {
        if !self.open {
            return None;
        }
        let id = egui::Id::NULL.with("palette");
        // Higher up in a short window, where a full list needs the room.
        let height = ctx.content_rect().height();
        let top = ((height - FULL) / 2.0).clamp(12.0, 96.0);
        let area = egui::Modal::default_area(id).anchor(Align2::CENTER_TOP, vec2(0.0, top));
        let modal = egui::Modal::new(id)
            .area(area)
            .frame(
                egui::Frame::new()
                    .fill(theme::surface())
                    .stroke(egui::Stroke::new(1.0, theme::border()))
                    .corner_radius(theme::RADIUS_LG)
                    .inner_margin(10.0),
            )
            .show(ctx, |ui| {
                ui.set_width(WIDTH.min(ctx.content_rect().width() - 48.0));
                self.contents(ui, snap, height - top - 88.0)
            });
        let dismissed = modal.should_close();
        let chosen = modal.inner;
        if chosen.is_some() || dismissed {
            self.open = false;
        }
        chosen
    }

    fn contents(&mut self, ui: &mut Ui, snap: &Snapshot, room: f32) -> Option<Run> {
        // Taken before the text field, which would move its cursor with them.
        let (up, down, enter) = ui.input_mut(|i| {
            (
                i.consume_key(Modifiers::NONE, Key::ArrowUp),
                i.consume_key(Modifiers::NONE, Key::ArrowDown),
                i.consume_key(Modifiers::NONE, Key::Enter),
            )
        });
        ui.horizontal(|ui| {
            ui.set_height(36.0);
            ui.add_space(8.0);
            ui.label(icons::sized(Icon::Search, 16.0).color(theme::muted()));
            let field = ui.add(
                TextEdit::singleline(&mut self.query)
                    .id(egui::Id::NULL.with("palette-field"))
                    .frame(egui::Frame::NONE)
                    .align(Align2::LEFT_CENTER)
                    .hint_text(
                        RichText::new(t("Go to a title, page or setting")).color(theme::muted()),
                    )
                    .font(FontId::proportional(16.0))
                    .desired_width(f32::INFINITY),
            );
            field.request_focus();
            if field.changed() {
                self.items = find(&self.query, snap);
                self.picked = 0;
            }
        });
        ui.add_space(4.0);
        let count = self.items.len();
        self.picked = step(self.picked, count, up, down);
        let mut chosen = enter
            .then(|| self.items.get(self.picked).map(|i| i.run.clone()))
            .flatten();
        let moved = ui.input(|i| i.pointer.delta() != egui::Vec2::ZERO);
        egui::ScrollArea::vertical()
            .max_height(room)
            .min_scrolled_height(room)
            .show(ui, |ui| {
                for (at, item) in self.items.iter().enumerate() {
                    let response = row(ui, item, at == self.picked);
                    if (up || down) && at == self.picked {
                        response.scroll_to_me(None);
                    }
                    // Only a moving pointer picks, so one resting there doesn't
                    // fight the arrows.
                    if moved && response.hovered() {
                        self.picked = at;
                    }
                    if response.clicked() {
                        chosen = Some(item.run.clone());
                    }
                }
            });
        chosen
    }
}

/// The row picked after an arrow key; past either end it wraps around.
const fn step(at: usize, count: usize, up: bool, down: bool) -> usize {
    if count == 0 {
        0
    } else if up {
        (at + count - 1) % count
    } else if down {
        (at + 1) % count
    } else {
        at
    }
}

fn row(ui: &mut Ui, item: &Item, picked: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, item.name.as_str()));
    let painter = ui.painter();
    if picked {
        painter.rect_filled(rect, theme::RADIUS_LG, theme::surface_highest());
    }
    painter.text(
        pos2(rect.left() + 22.0, rect.center().y),
        Align2::CENTER_CENTER,
        icons::icon(item.icon),
        FontId::proportional(16.0),
        theme::muted(),
    );
    let detail = painter.layout_no_wrap(
        t(&item.detail).to_owned(),
        FontId::proportional(12.5),
        theme::muted(),
    );
    let room = rect.width() - 44.0 - 28.0 - detail.size().x;
    let mut job = egui::text::LayoutJob::single_section(
        t(&item.name).to_owned(),
        egui::TextFormat::simple(FontId::proportional(14.5), theme::text()),
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(room.max(0.0));
    let name = painter.layout_job(job);
    painter.galley(
        pos2(rect.left() + 44.0, rect.center().y - name.size().y / 2.0),
        name,
        theme::text(),
    );
    painter.galley(
        pos2(
            rect.right() - 14.0 - detail.size().x,
            rect.center().y - detail.size().y / 2.0,
        ),
        detail,
        theme::muted(),
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

impl super::SajiloApp {
    /// ⌘K opens the box from anywhere but full screen; draws it and does what
    /// was chosen.
    pub(super) fn quick_open(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        // On a Mac the menu bar takes the shortcut and leaves this mark.
        let menu = egui::Id::NULL.with(super::OPEN_PALETTE);
        let from_menu = ctx.data_mut(|d| d.remove_temp::<bool>(menu)).is_some();
        let pressed = ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::K));
        if (from_menu || pressed) && !self.fullscreen && self.popped.is_none() {
            self.palette.toggle(snap);
        }
        let Some(run) = self.palette.show(ctx, snap) else {
            return;
        };
        let action = match run {
            Run::Go(screen) => Action::Go(screen),
            Run::Title(id) => Action::OpenLibraryTitle(id),
            Run::Resume(id) => Action::ResumeTitle(id),
            Run::Setting(title) => Action::OpenSettings(title.to_owned()),
            Run::Profile(id) => Action::Send(Command::SwitchProfile(id)),
            Run::Private(on) => Action::Send(Command::SetPrivateSession(on)),
            Run::Search(query) => Action::SearchTitles(query),
            Run::Profiles => return self.profiles.open(),
            Run::Appearance => return self.toggle_appearance(snap),
            Run::BigScreen => return self.toggle_big_screen(snap),
        };
        self.apply(ctx, snap, action);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use torrent::controller::{ProfileView, TitleView};

    fn title(id: &str, name: &str, kind: TitleKind, last_watched_at: u64) -> TitleView {
        TitleView {
            id: id.to_owned(),
            name: name.to_owned(),
            kind,
            last_watched_at,
            ..TitleView::default()
        }
    }

    fn snapshot() -> Snapshot {
        Snapshot {
            titles: vec![
                title("a", "Big Buck Bunny", TitleKind::Movie, 5),
                title("b", "Tears of Steel", TitleKind::Movie, 9),
                title("c", "Caminandes", TitleKind::Series, 0),
            ]
            .into(),
            ..Snapshot::default()
        }
    }

    #[test]
    fn starts_with_what_was_watched_last() {
        let items = find("", &snapshot());
        assert_eq!(items[0].run, Run::Resume("b".to_owned()));
        assert_eq!(items[1].run, Run::Resume("a".to_owned()));
        assert_eq!(items[2].run, Run::Go(Screen::Home));
        assert_eq!(items.len(), ROWS);
    }

    #[test]
    fn finds_titles_pages_settings_and_switches() {
        let snap = snapshot();
        let first = |query: &str| find(query, &snap)[0].run.clone();
        assert_eq!(first("camin"), Run::Title("c".to_owned()));
        assert_eq!(first("tears of stell"), Run::Title("b".to_owned()));
        assert_eq!(first("downloads"), Run::Go(Screen::Downloads));
        assert_eq!(first("iptv"), Run::Go(Screen::Tv));
        assert_eq!(first("dark"), Run::Appearance);
        assert!(
            find("volume", &snap)
                .iter()
                .any(|i| matches!(i.run, Run::Setting(_)))
        );
    }

    #[test]
    fn always_offers_a_full_search_last() {
        let items = find("zzqx", &snapshot());
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].run, Run::Search("zzqx".to_owned()));
        assert!(find("s", &snapshot()).len() <= ROWS);
    }

    #[test]
    fn a_profile_with_a_pin_goes_through_the_picker() {
        let profile = |id: &str, pin: Option<&str>| ProfileView {
            id: id.to_owned(),
            name: id.to_owned(),
            pin: pin.map(str::to_owned),
            ..ProfileView::default()
        };
        let snap = Snapshot {
            household_profiles: vec![profile("open", None), profile("shut", Some("hash"))],
            ..Snapshot::default()
        };
        let runs: Vec<Run> = find("profile", &snap).into_iter().map(|i| i.run).collect();
        assert!(runs.contains(&Run::Profile("open".to_owned())));
        assert!(runs.contains(&Run::Profiles));
        assert!(!runs.contains(&Run::Profile("shut".to_owned())));
    }

    #[test]
    fn arrows_wrap_around() {
        assert_eq!(step(0, 3, true, false), 2);
        assert_eq!(step(2, 3, false, true), 0);
        assert_eq!(step(0, 0, false, true), 0);
    }
}
