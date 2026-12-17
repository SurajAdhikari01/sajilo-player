//! The Settings page: grouped cards of rows, each a title and a short explanation
//! on the left with its control on the right. Changes apply as soon as they are made.

use eframe::egui::{
    self, Align, Color32, FontId, Layout, RichText, Sense, TextEdit, Ui, pos2, vec2,
};
use torrent::controller::{AddonView, AddonsView, Command, ServerStatus, Snapshot};

use super::Action;
use super::access::Named as _;
use super::settings_index::{self as index, Id, Place, Tab};
use torrent::indexer::{Indexer, Kind};
use torrent::library::Settings;
use torrent::planner::QualityProfile;
use torrent::torznab_server::ServerSettings;

use super::icons::{self, Icon};
use super::theme::{self, ACCENT, MARGIN};

/// Widest the settings column grows, so rows stay easy to scan on big screens.
const MAX_WIDTH: f32 = 920.0;

/// Icons beside each tab's name.
const fn tab_icon(tab: Tab) -> Icon {
    match tab {
        Tab::Playback => Icon::Play,
        Tab::Sources => Icon::Puzzle,
        Tab::Downloads => Icon::Download,
        Tab::General => Icon::Settings,
    }
}

/// What every entry needs to draw itself.
struct Page<'a> {
    draft: &'a mut Settings,
    snap: &'a Snapshot,
    updater: &'a mut crate::updater::Updater,
    actions: &'a mut Vec<Action>,
}

pub fn show(
    ui: &mut Ui,
    draft: &mut Settings,
    snap: &Snapshot,
    updater: &mut crate::updater::Updater,
    actions: &mut Vec<Action>,
) {
    let width = 2.0f32.mul_add(-MARGIN, ui.available_width()).min(MAX_WIDTH);
    ui.add_space(20.0);
    // Centred on wide windows.
    let indent = ((ui.available_width() - width) / 2.0).max(MARGIN);
    let mut page = Page {
        draft,
        snap,
        updater,
        actions,
    };
    ui.horizontal(|ui| {
        ui.add_space(indent);
        ui.vertical(|ui| {
            ui.set_width(width);
            let query_id = egui::Id::NULL.with(QUERY_ID);
            let mut query = ui.data_mut(|d| d.get_temp::<String>(query_id).unwrap_or_default());
            search_field(ui, &mut query);
            ui.data_mut(|d| d.insert_temp(query_id, query.clone()));
            ui.add_space(16.0);
            if query.trim().is_empty() {
                tabs(ui, width, &mut page);
            } else {
                results(ui, width, &query, &mut page);
            }
            ui.add_space(40.0);
        });
    });
}

/// Where the Settings search text is kept between frames.
pub const QUERY_ID: &str = "settings-search";

/// Opens Settings searching for `query`, as ⌘K's settings results do.
pub fn search_for(ctx: &egui::Context, query: &str) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::NULL.with(QUERY_ID), query.to_owned()));
}

fn search_field(ui: &mut Ui, query: &mut String) {
    let id = egui::Id::NULL.with("settings-search-field");
    let find = ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::F));
    let opened = ui.ctx().memory(|m| m.focused().is_none())
        && ui.data(|d| d.get_temp::<bool>(id.with("focused-once")).is_none());
    if find || opened {
        ui.ctx().memory_mut(|m| m.request_focus(id));
        ui.data_mut(|d| d.insert_temp(id.with("focused-once"), true));
    }
    let focused = ui.ctx().memory(|m| m.has_focus(id));
    egui::Frame::new()
        .fill(theme::surface())
        .stroke(egui::Stroke::new(
            1.0,
            if focused { ACCENT } else { theme::border() },
        ))
        .corner_radius(10)
        .inner_margin(egui::Margin::symmetric(14, 6))
        .show(ui, |ui| {
            ui.set_height(28.0);
            ui.horizontal_centered(|ui| {
                ui.label(icons::sized(Icon::Search, 15.0).color(theme::muted()));
                let response = ui.add(
                    TextEdit::singleline(query)
                        .id(id)
                        .frame(egui::Frame::NONE)
                        .align(egui::Align2::LEFT_CENTER)
                        .hint_text("Search settings")
                        .font(FontId::proportional(14.5))
                        .desired_width(ui.available_width() - 30.0),
                );
                if response.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    query.clear();
                }
                if !query.is_empty()
                    && ui
                        .add(
                            egui::Button::new(icons::sized(Icon::X, 14.0).color(theme::muted()))
                                .frame(false),
                        )
                        .on_hover_text("Clear")
                        .clicked()
                {
                    query.clear();
                }
            });
        });
}

fn tabs(ui: &mut Ui, width: f32, page: &mut Page<'_>) {
    let tab_id = ui.make_persistent_id("settings_active_tab");
    let mut tab = ui.data_mut(|d| d.get_temp::<Tab>(tab_id).unwrap_or_default());
    ui.horizontal_wrapped(|ui| {
        let labels: Vec<String> = Tab::ALL
            .iter()
            .map(|t| icons::with_label(tab_icon(*t), t.label()))
            .collect();
        // ⌘1–⌘4 pick a tab.
        let keys = [
            egui::Key::Num1,
            egui::Key::Num2,
            egui::Key::Num3,
            egui::Key::Num4,
        ];
        if let Some(picked) = ui.input(|i| {
            i.modifiers
                .command
                .then(|| keys.iter().position(|k| i.key_pressed(*k)))
                .flatten()
        }) && let Some(picked) = Tab::ALL.get(picked)
        {
            tab = *picked;
        }
        let selected = Tab::ALL.iter().position(|t| *t == tab).unwrap_or(0);
        if let Some(idx) =
            theme::segmented_tabs(ui, tab_id, &labels, selected, false, true, 0.0, 28.0)
            && let Some(picked) = Tab::ALL.get(idx)
        {
            tab = *picked;
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(
                RichText::new("Changes are saved automatically")
                    .size(12.5)
                    .color(theme::muted()),
            );
        });
    });
    ui.data_mut(|d| d.insert_temp(tab_id, tab));
    ui.add_space(20.0);

    let in_tab = |advanced: bool| {
        index::ENTRIES
            .iter()
            .filter(move |e| e.tab == tab && e.advanced == advanced && e.place == Place::Settings)
    };
    if tab == Tab::Sources {
        sources_overview(ui, width, page);
    }
    let basics: Vec<&index::Entry> = in_tab(false)
        .filter(|e| SOURCES.iter().all(|s| s.id != e.id))
        .collect();
    if !basics.is_empty() {
        card(ui, width, |ui| {
            for (i, entry) in basics.iter().enumerate() {
                if i > 0 {
                    divider(ui);
                }
                draw(ui, entry.id, page);
            }
        });
    }
    let advanced: Vec<&index::Entry> = in_tab(true).collect();
    if !advanced.is_empty() {
        advanced_fold(ui, width, tab, &advanced, page);
    }
    reset_tab(ui, width, tab, page.draft);
}

/// The closed "Advanced" heading under a tab, and its rows when open.
fn advanced_fold(
    ui: &mut Ui,
    width: f32,
    tab: Tab,
    advanced: &[&index::Entry],
    page: &mut Page<'_>,
) {
    let open_id = ui.make_persistent_id(("settings-advanced", tab.label()));
    let mut open = ui.data_mut(|d| d.get_temp::<bool>(open_id).unwrap_or(false));
    let names: Vec<&str> = advanced.iter().map(|e| e.title).take(3).collect();
    let more = advanced.len().saturating_sub(names.len());
    let summary = if more > 0 {
        format!("{} and {more} more", names.join(", "))
    } else {
        names.join(", ")
    };
    // One row that takes the click, painted rather than built from labels
    // (selectable labels would catch the click first).
    let (row, header) = ui.allocate_exact_size(egui::vec2(width, 30.0), Sense::click());
    let header = header.on_hover_cursor(egui::CursorIcon::PointingHand);
    let painter = ui.painter();
    if header.hovered() {
        painter.rect_filled(row.expand2(egui::vec2(6.0, 0.0)), 8, theme::surface());
    }
    let mid = row.center().y;
    painter.text(
        egui::pos2(row.left(), mid),
        egui::Align2::LEFT_CENTER,
        icons::icon(if open {
            Icon::ChevronDown
        } else {
            Icon::ChevronRight
        }),
        FontId::proportional(15.0),
        theme::muted(),
    );
    let title = painter.text(
        egui::pos2(row.left() + 24.0, mid),
        egui::Align2::LEFT_CENTER,
        "Advanced",
        FontId::proportional(15.0),
        theme::text(),
    );
    if !open {
        let room = (row.right() - title.right() - 12.0).max(0.0);
        let mut job = egui::text::LayoutJob::single_section(
            summary,
            egui::TextFormat::simple(FontId::proportional(12.5), theme::muted()),
        );
        job.wrap = egui::text::TextWrapping::truncate_at_width(room);
        let galley = painter.layout_job(job);
        painter.galley(
            egui::pos2(title.right() + 12.0, mid - galley.size().y / 2.0),
            galley,
            theme::muted(),
        );
    }
    if header.clicked() {
        open = !open;
        ui.data_mut(|d| d.insert_temp(open_id, open));
    }
    ui.add_space(if open { 8.0 } else { 16.0 });
    if open {
        card(ui, width, |ui| {
            for (i, entry) in advanced.iter().enumerate() {
                if i > 0 {
                    divider(ui);
                }
                draw(ui, entry.id, page);
            }
        });
    }
}

/// How long "Undo" stays after a tab is reset, in seconds.
const UNDO_FOR: f64 = 10.0;

/// "Reset this tab" at the foot of a tab, then "Undo" for a few seconds.
fn reset_tab(ui: &mut Ui, width: f32, tab: Tab, draft: &mut Settings) {
    let id = egui::Id::NULL.with("settings-reset-undo");
    let now = ui.input(|i| i.time);
    let undo = ui
        .data(|d| d.get_temp::<(String, f64, Settings)>(id))
        .filter(|(label, at, _)| label == tab.label() && now - at < UNDO_FOR);
    ui.allocate_ui_with_layout(
        vec2(width, 32.0),
        Layout::left_to_right(Align::Center),
        |ui| {
            if let Some((_, at, before)) = &undo {
                ui.label(
                    RichText::new(format!(
                        "{} settings are back to their defaults.",
                        tab.label()
                    ))
                    .size(13.0)
                    .color(theme::text_soft()),
                );
                if theme::Btn::new(&icons::with_label(Icon::Undo2, "Undo"), theme::Kind::Secondary)
                    .size(theme::Size::Small)
                    .show(ui)
                    .clicked()
                {
                    index::copy_tab(tab, before, draft);
                    ui.data_mut(|d| d.remove::<(String, f64, Settings)>(id));
                }
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_secs_f64(
                        (UNDO_FOR - (now - at)).max(0.1),
                    ));
            } else {
                let mut probe = draft.clone();
                let defaults = Settings::default();
                if !index::copy_tab(tab, &defaults, &mut probe) {
                    return;
                }
                let changed = probe != *draft;
                let text = format!("Reset {} to defaults", tab.label());
                if theme::Btn::new(&icons::with_label(Icon::RotateCcw, &text), theme::Kind::Quiet)
                    .size(theme::Size::Small)
                    .enabled(changed)
                    .show(ui)
                    .on_hover_text("Puts this tab's choices back as they were when Sajilo was installed. Your sources, accounts and download folder stay.")
                    .clicked()
                {
                    let before = draft.clone();
                    *draft = probe;
                    ui.data_mut(|d| d.insert_temp(id, (tab.label().to_owned(), now, before)));
                }
            }
        },
    );
}

/// One card per kind of source on the Sources tab.
struct SourceCard {
    id: Id,
    icon: Icon,
    name: &'static str,
}

const SOURCES: [SourceCard; 5] = [
    SourceCard {
        id: Id::Folders,
        icon: Icon::FolderOpen,
        name: "Your folders",
    },
    SourceCard {
        id: Id::MediaServers,
        icon: Icon::Server,
        name: "Media servers",
    },
    SourceCard {
        id: Id::Addons,
        icon: Icon::Puzzle,
        name: "Add-ons",
    },
    SourceCard {
        id: Id::LiveTv,
        icon: Icon::Radio,
        name: "Live TV",
    },
    SourceCard {
        id: Id::Debrid,
        icon: Icon::Zap,
        name: "Debrid",
    },
];

/// "3 folders", "1 folder", or `None` for none.
fn count(n: usize, one: &str, many: &str) -> Option<String> {
    match n {
        0 => None,
        1 => Some(format!("1 {one}")),
        n => Some(format!("{n} {many}")),
    }
}

/// What a source has set up, or `None` when nothing is.
fn source_status(id: Id, draft: &Settings, snap: &Snapshot) -> Option<String> {
    match id {
        Id::Folders => count(draft.folders.len(), "folder", "folders"),
        Id::MediaServers => count(
            draft.servers.len() + draft.webdav_shares.len(),
            "server",
            "servers",
        ),
        Id::Addons => count(snap.addons.installed.len(), "add-on", "add-ons"),
        Id::LiveTv => count(draft.iptv_sources.len(), "channel list", "channel lists"),
        Id::Debrid => {
            let mut names: Vec<&str> = draft
                .debrid_service
                .iter()
                .chain(draft.debrid_accounts.iter().map(|a| &a.service))
                .map(|s| s.name())
                .collect();
            names.dedup();
            (!names.is_empty()).then(|| names.join(", "))
        }
        _ => None,
    }
}

/// The Sources tab's top: a card per kind of source saying whether it's set
/// up, and the one picked opened below. "Add a source" picks one too.
fn sources_overview(ui: &mut Ui, width: f32, page: &mut Page<'_>) {
    let open_id = egui::Id::NULL.with("settings-source-open");
    let mut open: Option<Id> = ui.data(|d| d.get_temp::<Option<Id>>(open_id)).flatten();
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("Where Sajilo finds things to watch")
                .size(13.0)
                .color(theme::muted()),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let button = theme::Btn::new(
                &icons::with_label(Icon::Plus, "Add a source"),
                theme::Kind::Primary,
            )
            .size(theme::Size::Small)
            .show(ui);
            egui::Popup::menu(&button)
                .align(egui::RectAlign::BOTTOM_END)
                .gap(6.0)
                .width(220.0)
                .show(|ui| {
                    for source in &SOURCES {
                        if ui
                            .button(icons::with_label(source.icon, source.name))
                            .clicked()
                        {
                            open = Some(source.id);
                        }
                    }
                });
        });
    });
    ui.add_space(10.0);
    let gap = 12.0;
    let columns = super::home::columns_for(width + gap, 200.0, SOURCES.len());
    #[expect(clippy::cast_precision_loss, reason = "a handful of columns")]
    let card_w = gap.mul_add(-((columns - 1) as f32), width) / columns as f32;
    for chunk in SOURCES.chunks(columns) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for source in chunk {
                let status = source_status(source.id, page.draft, page.snap);
                if source_card(
                    ui,
                    card_w,
                    source,
                    status.as_deref(),
                    open == Some(source.id),
                )
                .clicked()
                {
                    open = if open == Some(source.id) {
                        None
                    } else {
                        Some(source.id)
                    };
                }
            }
        });
        ui.add_space(gap);
    }
    ui.data_mut(|d| d.insert_temp(open_id, open));
    if let Some(id) = open {
        ui.add_space(4.0);
        card(ui, width, |ui| draw(ui, id, page));
    } else {
        ui.add_space(12.0);
    }
}

/// A source's card: icon, name, and what it has set up.
fn source_card(
    ui: &mut Ui,
    width: f32,
    source: &SourceCard,
    status: Option<&str>,
    open: bool,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(width, 76.0), Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let hover = ui
        .ctx()
        .animate_bool_with_time(response.id, response.hovered() || open, 0.12);
    let painter = ui.painter();
    let fill = theme::sidebar_bg().lerp_to_gamma(theme::surface_hover(), hover * 0.6);
    let stroke = if open {
        egui::Stroke::new(1.5, ACCENT)
    } else {
        egui::Stroke::new(1.0, theme::border())
    };
    painter.rect(rect, 12, fill, stroke, egui::StrokeKind::Inside);
    let disc =
        egui::Rect::from_center_size(pos2(rect.left() + 34.0, rect.center().y), vec2(36.0, 36.0));
    let tint = if status.is_some() {
        ACCENT
    } else {
        theme::muted()
    };
    painter.rect_filled(disc, 10, tint.gamma_multiply(0.14));
    painter.text(
        disc.center(),
        egui::Align2::CENTER_CENTER,
        icons::icon(source.icon),
        FontId::proportional(17.0),
        tint,
    );
    let left = disc.right() + 12.0;
    let room = rect.right() - left - 12.0;
    if let Some(name) = super::home::fit(
        ui,
        source.name,
        FontId::new(14.5, theme::semibold()),
        theme::text(),
        room,
    ) {
        painter.galley(pos2(left, rect.center().y - 19.0), name, theme::text());
    }
    let (line, color) =
        status.map_or_else(|| ("Not set up", theme::muted()), |s| (s, theme::good()));
    let dot = pos2(left + 4.0, rect.center().y + 10.0);
    if status.is_some() {
        painter.circle_filled(dot, 3.5, color);
    }
    let text_left = if status.is_some() { left + 13.0 } else { left };
    if let Some(galley) = super::home::fit(
        ui,
        line,
        FontId::proportional(12.5),
        if status.is_some() {
            theme::text_soft()
        } else {
            color
        },
        rect.right() - text_left - 12.0,
    ) {
        painter.galley(
            pos2(text_left, dot.y - galley.size().y / 2.0),
            galley,
            theme::muted(),
        );
    }
    response
}

/// The settings matching `query`, grouped by tab, each working in place.
fn results(ui: &mut Ui, width: f32, query: &str, page: &mut Page<'_>) {
    let found = index::search(query);
    if found.is_empty() {
        ui.label(
            RichText::new(format!("No setting matches “{}”.", query.trim()))
                .size(14.0)
                .color(theme::text()),
        );
        if let Some(title) = index::did_you_mean(query) {
            ui.add_space(6.0);
            if theme::pill(ui, &format!("Did you mean {title}?"), false).clicked() {
                search_for(ui.ctx(), title);
            }
        }
        return;
    }
    for tab in Tab::ALL {
        let here: Vec<&index::Entry> = found.iter().copied().filter(|e| e.tab == tab).collect();
        if here.is_empty() {
            continue;
        }
        section(ui, width, tab_icon(tab), tab.label(), |ui| {
            for (i, entry) in here.iter().enumerate() {
                if i > 0 {
                    divider(ui);
                }
                if entry.advanced {
                    ui.add_space(10.0);
                    chip(ui, "Advanced", theme::muted());
                }
                match entry.place {
                    Place::Settings => draw(ui, entry.id, page),
                    Place::Player(path) => row(ui, entry.title, entry.description, |ui| {
                        ui.label(
                            RichText::new(format!("In the player: {path}"))
                                .size(12.5)
                                .color(theme::muted()),
                        );
                    }),
                }
            }
        });
    }
}

/// A card holding rows, with no heading.
fn card(ui: &mut Ui, width: f32, add: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .fill(theme::sidebar_bg())
        .corner_radius(12)
        .stroke(egui::Stroke::new(1.0, theme::border()))
        .inner_margin(egui::Margin::symmetric(20, 6))
        .show(ui, |ui| {
            ui.set_width(width - 40.0);
            add(ui);
        });
    ui.add_space(24.0);
}

/// A row for `id`, with its title and description from the settings table.
fn entry_row(ui: &mut Ui, id: Id, control: impl FnOnce(&mut Ui)) {
    let (title, description) = index::entry(id).map_or(("", ""), |e| (e.title, e.description));
    row(ui, title, description, control);
}

/// Pills for each of `choices`, lighting the one `current` is.
fn choice_pills<T: Copy + PartialEq>(ui: &mut Ui, choices: &[(T, &str)], current: T) -> Option<T> {
    let mut picked = None;
    for (choice, label) in choices {
        if theme::pill(ui, label, *choice == current).clicked() {
            picked = Some(*choice);
        }
    }
    picked
}

/// Draws the setting, or block of settings, `id` names.
#[expect(
    clippy::too_many_lines,
    reason = "one arm per setting; each is short and reads best beside the others"
)]
fn draw(ui: &mut Ui, id: Id, page: &mut Page<'_>) {
    use torrent::library::choices::{Ahead, Autoplay, InterfaceSize, IntroSkip, Spoilers};
    let Page {
        draft,
        snap,
        updater,
        actions,
    } = page;
    let draft: &mut Settings = draft;
    let snap: &Snapshot = snap;
    match id {
        Id::Languages => {
            let (title, description) =
                index::entry(id).map_or(("", ""), |e| (e.title, e.description));
            stacked_row(ui, title, description, |ui| {
                labeled_field(ui, "Subtitles", &mut draft.subtitle_languages, "en,eng");
                ui.add_space(16.0);
                labeled_field(ui, "Audio", &mut draft.audio_languages, "original");
            });
        }
        Id::Autoplay => entry_row(ui, id, |ui| {
            let choices = Autoplay::CHOICES;
            // Right to left: the last choice is drawn first.
            if let Some(c) = choice_pills(ui, &reversed(&choices), Autoplay::of(draft)) {
                c.apply(draft);
            }
        }),
        Id::SkipIntros => entry_row(ui, id, |ui| {
            if let Some(c) = choice_pills(ui, &reversed(&IntroSkip::CHOICES), IntroSkip::of(draft))
            {
                c.apply(draft);
            }
        }),
        Id::Spoilers => entry_row(ui, id, |ui| {
            if let Some(c) = choice_pills(ui, &reversed(&Spoilers::CHOICES), Spoilers::of(draft)) {
                c.apply(draft);
            }
        }),
        Id::FindSubtitles => entry_row(ui, id, |ui| {
            theme::switch(ui, &mut draft.auto_subtitles);
        }),
        Id::IntroLookup => entry_row(ui, id, |ui| {
            theme::switch(ui, &mut draft.skip_lookup);
        }),
        Id::JumpLength => entry_row(ui, id, |ui| {
            for (secs, label) in [(30, "30 s"), (15, "15 s"), (10, "10 s"), (5, "5 s")] {
                if theme::pill(ui, label, draft.jump_secs == secs).clicked() {
                    draft.jump_secs = secs;
                }
            }
        }),
        Id::StillWatching => entry_row(ui, id, |ui| {
            let mut episodes = draft.still_there_after as usize;
            stepper(ui, &mut episodes, 0, 10);
            draft.still_there_after = u32::try_from(episodes).unwrap_or(3);
        }),
        Id::WheelVolume => entry_row(ui, id, |ui| {
            theme::switch(ui, &mut draft.wheel_volume);
        }),
        Id::FullscreenScreen => entry_row(ui, id, |ui| {
            use torrent::library::FullscreenScreen;
            for (choice, label) in [
                (FullscreenScreen::Main, "Main screen"),
                (FullscreenScreen::Current, "This screen"),
            ] {
                if theme::pill(ui, label, draft.fullscreen_screen == choice).clicked() {
                    draft.fullscreen_screen = choice;
                }
            }
        }),
        Id::SubtitleLook => subtitle_style(ui, &mut draft.subtitle_style),
        Id::Anime4k => entry_row(ui, id, |ui| {
            theme::switch(ui, &mut draft.anime_upscale);
        }),
        // Changed only in the player; search shows where.
        Id::PictureFit
        | Id::SubtitleTiming
        | Id::AudioSync
        | Id::Speed
        | Id::LevelLoudness
        | Id::PictureEnhancement
        | Id::SmoothMotion => {}
        Id::Folders => folders(ui, snap, actions),
        Id::MediaServers => media_servers(ui, draft, snap, actions),
        Id::Addons => {
            addons(ui, &snap.addons, actions);
            stremio_import_block(ui, snap, actions);
        }
        Id::LiveTv => live_tv(ui, draft, snap, actions),
        Id::Debrid => debrid(ui, draft, snap),
        Id::Trackers => trackers_ui(ui, snap, actions),
        Id::Anime => anime_ui(ui, snap, actions),
        Id::Indexers => indexers(ui, &mut draft.indexers),
        Id::TorznabServer => server(ui, &mut draft.torznab_server, &snap.server),
        Id::OpenSubtitlesKey => key_row(
            ui,
            "OpenSubtitles",
            index::entry(id).map_or("", |e| e.description),
            &mut draft.opensubtitles_api_key,
            "https://www.opensubtitles.com/en/consumers",
        ),
        Id::SubdlKey => key_row(
            ui,
            "SubDL",
            index::entry(id).map_or("", |e| e.description),
            &mut draft.subdl_api_key,
            "https://subdl.com/panel/api",
        ),
        Id::MdblistKey => {
            key_row(
                ui,
                "MDBList",
                index::entry(id).map_or("", |e| e.description),
                &mut draft.mdblist_api_key,
                "https://mdblist.com/preferences/",
            );
            mdblist_lists_ui(ui, &mut draft.mdblist_lists);
        }
        Id::TmdbKey => key_row(
            ui,
            "TMDB",
            index::entry(id).map_or("", |e| e.description),
            &mut draft.tmdb_api_key,
            "https://www.themoviedb.org/settings/api",
        ),
        Id::SpaceUsed => {
            storage_usage_bar(ui, draft, snap, actions);
            space_limit(ui, draft);
        }
        Id::Ahead => entry_row(ui, id, |ui| {
            if let Some(c) = choice_pills(ui, &reversed(&Ahead::CHOICES), Ahead::of(draft)) {
                c.apply(draft);
            }
        }),
        Id::DeleteWatched => entry_row(ui, id, |ui| {
            theme::switch(ui, &mut draft.delete_watched);
        }),
        Id::DownloadFolder => entry_row(ui, id, |ui| {
            if theme::Btn::new(
                &icons::with_label(Icon::FolderOpen, "Change…"),
                theme::Kind::Secondary,
            )
            .size(theme::Size::Small)
            .show(ui)
            .clicked()
                && let Some(dir) = rfd::FileDialog::new()
                    .set_directory(&draft.download_dir)
                    .pick_folder()
            {
                draft.download_dir = dir;
            }
            if theme::Btn::new(
                crate::logging::show_in_file_manager(),
                theme::Kind::Secondary,
            )
            .size(theme::Size::Small)
            .show(ui)
            .clicked()
            {
                crate::logging::open_folder(&draft.download_dir);
            }
            ui.label(
                RichText::new(crate::logging::short_path(&draft.download_dir))
                    .size(13.0)
                    .color(theme::muted()),
            )
            .on_hover_text(draft.download_dir.display().to_string());
        }),
        Id::DownloadsAtOnce => entry_row(ui, id, |ui| {
            stepper(ui, &mut draft.downloads_at_once, 0, 10);
        }),
        Id::KeepFree => entry_row(ui, id, |ui| {
            for (label, gb) in [
                ("50 GB", 50_u32),
                ("20 GB", 20),
                ("10 GB", 10),
                ("5 GB", 5),
                ("Off", 0),
            ] {
                if theme::pill(ui, label, draft.min_free_gb == gb).clicked() {
                    draft.min_free_gb = gb;
                }
            }
        }),
        Id::ScheduleSeeding => schedule_and_seeding(ui, draft),
        Id::VpnGuard => vpn_guard(ui, draft, snap, actions),
        Id::Household => household_profiles(ui, snap, actions),
        Id::QualityProfiles => profiles(ui, &mut draft.profiles),
        Id::Blocklist => blocklist(ui, snap, actions),
        Id::InterfaceSize => {
            let (title, description) =
                index::entry(id).map_or(("", ""), |e| (e.title, e.description));
            stacked_row(ui, title, description, |ui| {
                let current = InterfaceSize::of(draft);
                if let Some(c) = choice_pills(ui, &InterfaceSize::CHOICES, current) {
                    c.apply(draft);
                }
            });
        }
        Id::Notifications => {
            let was_on =
                draft.notify_reminders || draft.notify_ready_download || draft.notify_new_episode;
            entry_row(ui, id, |ui| {
                ui.checkbox(&mut draft.notify_reminders, "Reminders");
                ui.checkbox(&mut draft.notify_ready_download, "Finished downloads");
                ui.checkbox(&mut draft.notify_new_episode, "New episodes");
            });
            let on =
                draft.notify_reminders || draft.notify_ready_download || draft.notify_new_episode;
            if on && cfg!(target_os = "macos") {
                ui.horizontal(|ui| {
                    // A developer's check; release builds ask for permission
                    // when notifications are first turned on (below).
                    if cfg!(debug_assertions)
                        && theme::pill(ui, "Send a test notification", false).clicked()
                    {
                        actions.push(Action::Send(Command::TestNotification));
                    }
                    ui.label(
                        RichText::new(
                            "Not seeing them? Allow Sajilo in System Settings → Notifications.",
                        )
                        .size(12.0)
                        .color(theme::muted()),
                    );
                });
            }
            if on && !was_on {
                // Ask macOS for permission now, while the viewer is looking.
                actions.push(Action::Send(Command::TestNotification));
            }
        }
        Id::Updates => {
            entry_row(ui, id, |ui| {
                theme::switch(ui, &mut draft.check_updates);
            });
            divider(ui);
            update_row(ui, updater);
        }
        Id::BackupSync => backup_and_sync_ui(ui, snap, actions),
        Id::About => about(ui),
        Id::LanStreaming => entry_row(ui, id, |ui| {
            theme::switch(ui, &mut draft.lan_streaming);
        }),
        Id::HomeSharing => home_sharing(ui, snap, actions),
        Id::Speech => speech_ui(ui, draft, snap, actions),
    }
}

/// `choices` last first: rows lay their controls out right to left.
fn reversed<T: Copy>(choices: &[(T, &'static str)]) -> Vec<(T, &'static str)> {
    choices.iter().rev().copied().collect()
}

fn about(ui: &mut Ui) {
    row(
        ui,
        "Diagnostics & logs",
        "Crash reports and runtime logs are saved locally in your data folder.",
        |ui| {
            if theme::Btn::new(
                &icons::with_label(Icon::FolderOpen, "Open log folder"),
                theme::Kind::Secondary,
            )
            .size(theme::Size::Small)
            .show(ui)
            .clicked()
            {
                crate::logging::open_log_folder();
            }
            if theme::Btn::new(
                &icons::with_label(Icon::ExternalLink, "Report crash on GitHub"),
                theme::Kind::Secondary,
            )
            .size(theme::Size::Small)
            .show(ui)
            .clicked()
            {
                ui.ctx()
                    .open_url(egui::OpenUrl::new_tab(crate::logging::crash_report_url()));
            }
        },
    );
    divider(ui);
    row(
        ui,
        "Credits",
        "Film and TV data from TMDB, TVmaze and Wikipedia. This product uses the TMDB API but is not endorsed or certified by TMDB. Playback by mpv (GPL).",
        |ui| {
            ui.hyperlink_to(
                "Licenses",
                "https://github.com/SurajAdhikari01/sajilo-player/blob/main/THIRD_PARTY_NOTICES.md",
            );
        },
    );
}

/// The default subtitle look. A title can have its own, set from the player's
/// subtitle menu.
fn subtitle_style(ui: &mut Ui, style: &mut torrent::player::SubtitleStyle) {
    let percent = |ui: &mut Ui, value: &mut u32, range: std::ops::RangeInclusive<u32>| {
        ui.spacing_mut().slider_width = 200.0;
        ui.add(egui::Slider::new(value, range).suffix("%"));
    };
    row(
        ui,
        "Size",
        "Text size, from half to twice the normal size.",
        |ui| {
            percent(ui, &mut style.size, 50..=200);
        },
    );
    divider(ui);
    row(
        ui,
        "Position",
        "100% sits at the bottom of the picture; lower raises the text.",
        |ui| {
            percent(ui, &mut style.position, 50..=100);
        },
    );
    divider(ui);
    row(
        ui,
        "Backdrop",
        "A dark box behind the text, for busy or bright scenes. 0% draws only an outline.",
        |ui| {
            percent(ui, &mut style.background, 0..=100);
        },
    );
    divider(ui);
    row(ui, "Colour", "The colour of the text.", |ui| {
        if let Some(c) = theme::color_swatches(ui, style.color, &torrent::player::SUBTITLE_COLORS) {
            style.color = c;
        }
    });
    divider(ui);
    row(
        ui,
        "Outline",
        "The edge around each letter, and its colour. 0 draws none.",
        |ui| {
            if let Some(c) =
                theme::color_swatches(ui, style.outline_color, &torrent::player::OUTLINE_COLORS)
            {
                style.outline_color = c;
            }
            ui.add_space(8.0);
            ui.spacing_mut().slider_width = 140.0;
            ui.add(
                egui::Slider::new(&mut style.outline, 0..=60)
                    .custom_formatter(|v, _| format!("{:.1} px", v / 10.0)),
            );
        },
    );
    divider(ui);
    row(
        ui,
        "Keep styled subtitles' look",
        "Show .ass subtitles (common for anime) with their own fonts, colours and signs instead of Sajilo's plain style.",
        |ui| {
            theme::switch(ui, &mut style.native_ass);
        },
    );
    ui.add_space(4.0);
    ui.label(
        RichText::new("To give one title its own look, open the subtitle menu while it plays and tick “Only for this title”.")
            .size(12.0)
            .color(theme::muted()),
    );
}

#[expect(
    clippy::cast_precision_loss,
    reason = "storage usage bar fraction only needs display precision"
)]
fn storage_usage_bar(ui: &mut Ui, draft: &Settings, snap: &Snapshot, actions: &mut Vec<Action>) {
    let used_bytes: u64 =
        snap.titles.iter().map(|t| t.bytes_on_disk).sum::<u64>() + snap.whisper.models_bytes;
    let used_text = theme::format_bytes(used_bytes);
    let limit_bytes = u64::from(draft.cache_limit_gb) * 1_000_000_000;
    let mut parts = Vec::new();
    if limit_bytes > 0 {
        parts.push(format!(
            "{used_text} used of {} GB limit",
            draft.cache_limit_gb
        ));
    } else {
        parts.push(format!("{used_text} used (no limit)"));
    }
    if snap.bytes_freed > 0 {
        parts.push(format!(
            "saved {} total",
            theme::format_bytes(snap.bytes_freed)
        ));
    }
    if let Some(free) = snap.free_space {
        parts.push(format!("{} free on disk", theme::format_bytes(free)));
    }
    let subtitle = parts.join(" · ");
    row(ui, "Space used", &subtitle, |ui| {
        if theme::Btn::new(
            &icons::with_label(Icon::Trash2, "Free up space now"),
            theme::Kind::Secondary,
        )
        .enabled(used_bytes > 0)
        .show(ui)
        .clicked()
        {
            actions.push(Action::Send(Command::ClearWatchCache));
        }
    });
    // Against the limit, or against the disk when there is none.
    let whole = if limit_bytes > 0 {
        Some(limit_bytes)
    } else {
        snap.free_space.map(|free| free + used_bytes)
    };
    if let Some(whole) = whole.filter(|w| *w > 0) {
        let frac = (used_bytes as f32 / whole as f32).clamp(0.0, 1.0);
        let fill = if limit_bytes > 0 && frac > 0.9 {
            theme::warn()
        } else {
            ACCENT
        };
        ui.add(
            egui::ProgressBar::new(frac.max(0.004))
                .desired_height(6.0)
                .corner_radius(3)
                .fill(fill),
        );
        ui.add_space(4.0);
    }
}

/// The most downloads may use, as a switch and a slider.
fn space_limit(ui: &mut Ui, draft: &mut Settings) {
    row(
        ui,
        "Limit",
        "When downloads pass this, the ones you used least recently are deleted. Saved offline titles are never touched; progress is always kept.",
        |ui| {
            let was_limited = draft.cache_limit_gb > 0;
            let mut limited = was_limited;
            theme::switch(ui, &mut limited);
            if limited != was_limited {
                draft.cache_limit_gb = if limited { 20 } else { 0 };
            }
            if limited {
                ui.label(
                    RichText::new(format!("{} GB", draft.cache_limit_gb))
                        .size(14.0)
                        .strong(),
                );
                ui.add(
                    egui::Slider::new(&mut draft.cache_limit_gb, 10..=2_000)
                        .logarithmic(true)
                        .show_value(false),
                );
            }
        },
    );
}

fn household_profiles(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    ui.add_space(6.0);
    ui.label(RichText::new("Household profiles").size(15.0).strong());
    ui.label(
        RichText::new("Separate Continue Watching, Watchlist, and watched history while sharing downloads and sources.")
            .size(12.5)
            .color(theme::muted()),
    );
    ui.add_space(8.0);
    ui.horizontal_wrapped(|ui| {
        for p in &snap.household_profiles {
            let active = p.id == snap.active_profile.id;
            let label = if p.kids_safe {
                format!("{} (Kids)", p.name)
            } else {
                p.name.clone()
            };
            if theme::pill(ui, &label, active).clicked() && !active {
                actions.push(Action::Send(Command::SwitchProfile(p.id.clone())));
            }
            if p.id != "default"
                && ui
                    .small_button(icons::icon(Icon::Trash2))
                    .on_hover_text("Delete profile")
                    .pipe_name("Delete profile")
                    .clicked()
            {
                actions.push(Action::Send(Command::DeleteProfile(p.id.clone())));
            }
            ui.add_space(4.0);
        }
    });
    ui.add_space(8.0);
    let name_id = ui.make_persistent_id("new-household-profile-name");
    let kids_id = ui.make_persistent_id("new-household-profile-kids");
    let mut name = ui.data_mut(|d| d.get_temp::<String>(name_id).unwrap_or_default());
    let mut kids = ui.data_mut(|d| d.get_temp::<bool>(kids_id).unwrap_or(false));
    ui.horizontal(|ui| {
        ui.add(
            TextEdit::singleline(&mut name)
                .hint_text("New profile name (e.g. Kids)")
                .desired_width(200.0),
        );
        ui.checkbox(
            &mut kids,
            "Kids mode (only titles rated for children; no NSFW Live TV)",
        );
        if theme::Btn::new(
            &icons::with_label(Icon::Plus, "Add profile"),
            theme::Kind::Secondary,
        )
        .enabled(!name.trim().is_empty())
        .show(ui)
        .clicked()
        {
            actions.push(Action::Send(Command::CreateProfile {
                name: name.trim().to_owned(),
                kids_safe: kids,
                avatar: None,
                pin: None,
            }));
            name.clear();
            kids = false;
        }
    });
    ui.data_mut(|d| {
        d.insert_temp(name_id, name);
        d.insert_temp(kids_id, kids);
    });
}

/// Settings › Home sharing: on or off, the name, guests, what each profile
/// may see on other devices, and the devices signed in.
fn home_sharing(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    let home = &snap.home;
    let send = |actions: &mut Vec<Action>, enabled: bool, guest: bool, name: String, ask: bool| {
        actions.push(Action::Send(Command::SetHomeSharing {
            enabled,
            guest,
            name,
            ask_new_devices: ask,
        }));
    };
    let ask = home.ask_new_devices;
    entry_row(ui, Id::HomeSharing, |ui| {
        let mut on = home.enabled;
        if theme::switch(ui, &mut on) {
            send(actions, on, home.guest, home.name.clone(), ask);
        }
    });
    if !home.enabled {
        return;
    }
    divider(ui);
    row(
        ui,
        "Address",
        "Open it in any browser on your Wi-Fi. Phones can also scan the code under the phone button at the bottom left.",
        |ui| {
            ui.vertical(|ui| {
                for url in [home.local_url.as_deref(), home.ip_url.as_deref()]
                    .into_iter()
                    .flatten()
                {
                    ui.horizontal(|ui| {
                        if ui
                            .small_button(icons::icon(Icon::Copy))
                            .on_hover_text("Copy")
                            .clicked()
                        {
                            ui.ctx().copy_text(url.to_owned());
                        }
                        ui.label(RichText::new(url).monospace().size(13.0));
                    });
                }
                if !home.running {
                    ui.spinner();
                }
            });
        },
    );
    if home.ffmpeg_missing {
        ui.label(
            RichText::new(if cfg!(target_os = "macos") {
                "Phones need ffmpeg to play most videos. Install it with: brew install ffmpeg"
            } else {
                "Phones need ffmpeg to play most videos. Install it and restart Sajilo."
            })
            .size(12.5)
            .color(theme::warn()),
        );
    }
    divider(ui);
    row(
        ui,
        "Name",
        "What devices show, and the address: “Living room” becomes living-room.local.",
        |ui| {
            let id = ui.make_persistent_id("home-sharing-name");
            let mut name = ui.data_mut(|d| {
                d.get_temp::<String>(id)
                    .unwrap_or_else(|| home.name.clone())
            });
            let field = ui.add(
                TextEdit::singleline(&mut name)
                    .hint_text("Sajilo")
                    .desired_width(180.0),
            );
            if field.lost_focus() && name.trim() != home.name.trim() {
                send(actions, true, home.guest, name.trim().to_owned(), ask);
            }
            ui.data_mut(|d| d.insert_temp(id, name));
        },
    );
    divider(ui);
    row(
        ui,
        "Guests",
        "Anyone on your Wi-Fi can watch without a profile. What they watch isn't saved to anyone's history.",
        |ui| {
            if home.guest
                && let Some(access) = access_picker(
                    ui,
                    "home-guest-access",
                    &snap.settings.home_sharing.guest_access,
                    &snap.titles,
                )
            {
                actions.push(Action::Send(Command::SetGuestAccess(access)));
            }
            let mut guest = home.guest;
            if theme::switch(ui, &mut guest) {
                send(actions, true, guest, home.name.clone(), ask);
            }
        },
    );
    divider(ui);
    let allowed = home.known_devices.iter().filter(|d| !d.blocked).count();
    row(
        ui,
        "Ask before new devices join",
        "On: a device this computer hasn't seen asks first, and you allow it from a popup. Devices allowed before, and phones that scan the code on this screen, come straight in. Off: anyone on your Wi-Fi may join. Blocked devices stay out either way.",
        |ui| {
            let mut asking = ask;
            if theme::switch(ui, &mut asking) {
                send(actions, true, home.guest, home.name.clone(), asking);
            }
            if allowed > 0
                && theme::secondary_button(ui, "Forget allowed")
                    .on_hover_text("Every allowed device must ask again")
                    .clicked()
            {
                actions.push(Action::Send(Command::ForgetDevices));
            }
        },
    );
    for knock in &home.knocks {
        ui.horizontal(|ui| {
            if let Some(allow) = super::knock_row(ui, knock) {
                actions.push(Action::Send(Command::AnswerDevice {
                    id: knock.id.clone(),
                    allow,
                }));
            }
        });
    }
    for (blocked, title, empty) in [
        (false, "Allowed devices", None),
        (
            true,
            "Blocked devices",
            Some(
                "None. A device you turn away lands here and never asks again until you unblock it.",
            ),
        ),
    ] {
        let devices: Vec<_> = home
            .known_devices
            .iter()
            .filter(|d| d.blocked == blocked)
            .collect();
        if devices.is_empty() && empty.is_none() {
            continue;
        }
        divider(ui);
        ui.label(
            RichText::new(title)
                .size(13.5)
                .strong()
                .color(theme::text()),
        );
        if devices.is_empty()
            && let Some(empty) = empty
        {
            ui.label(RichText::new(empty).size(12.0).color(theme::muted()));
        }
        for device in devices {
            if let Some(verdict) = super::known_device_row(ui, device) {
                actions.push(Action::Send(Command::JudgeDevice {
                    id: device.id.clone(),
                    verdict,
                }));
            }
        }
    }
    for profile in &snap.household_profiles {
        divider(ui);
        let pin = if profile.pin.is_some() {
            "Asks for its PIN."
        } else {
            "No PIN, so anyone on your Wi-Fi can use it. Set one from the profile menu."
        };
        let finds = if profile.sharing.browse && profile.sharing.access.is_everything() {
            " Can find new shows and films, and this computer gets them."
        } else {
            " Watches only what's here."
        };
        let note = if profile.sharing.hidden {
            "Only on this computer.".to_owned()
        } else {
            format!("Offered on other devices. {pin}{finds}")
        };
        row(ui, &profile.name, &note, |ui| {
            let sharing = &profile.sharing;
            if !sharing.hidden
                && let Some(access) = access_picker(
                    ui,
                    &format!("home-access-{}", profile.id),
                    &sharing.access,
                    &snap.titles,
                )
            {
                actions.push(Action::Send(Command::SetProfileSharing {
                    id: profile.id.clone(),
                    hidden: false,
                    access,
                    browse: sharing.browse,
                }));
            }
            if !sharing.hidden && sharing.access.is_everything() {
                let mut browse = sharing.browse;
                if ui
                    .checkbox(&mut browse, "Finds new")
                    .on_hover_text("Can search for shows and films on their device, and this computer gets them")
                    .changed()
                {
                    actions.push(Action::Send(Command::SetProfileSharing {
                        id: profile.id.clone(),
                        hidden: false,
                        access: sharing.access.clone(),
                        browse,
                    }));
                }
            }
            let mut offered = !sharing.hidden;
            if theme::switch(ui, &mut offered) {
                actions.push(Action::Send(Command::SetProfileSharing {
                    id: profile.id.clone(),
                    hidden: !offered,
                    access: sharing.access.clone(),
                    browse: sharing.browse,
                }));
            }
        });
    }
    divider(ui);
    ui.add_space(10.0);
    ui.label(
        RichText::new(match home.devices.len() {
            0 => "No devices signed in yet".to_owned(),
            1 => "1 device signed in".to_owned(),
            n => format!("{n} devices signed in"),
        })
        .size(14.0)
        .strong(),
    );
    ui.add_space(4.0);
    for device in &home.devices {
        ui.horizontal(|ui| {
            super::device_row(ui, device);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if theme::secondary_button(ui, "Sign out").clicked() {
                    actions.push(Action::Send(Command::SignOutDevice(device.id.clone())));
                }
            });
        });
        ui.add_space(2.0);
    }
}

/// A button saying what someone may see, opening a list to change it.
/// Returns the new choice when it changes.
fn access_picker(
    ui: &mut Ui,
    salt: &str,
    current: &torrent::home::TitleAccess,
    titles: &[torrent::controller::TitleView],
) -> Option<torrent::home::TitleAccess> {
    use torrent::home::TitleAccess;
    let label = match current {
        TitleAccess::Everything => "Sees everything".to_owned(),
        TitleAccess::Only(ids) if ids.len() == 1 => "Sees 1 title".to_owned(),
        TitleAccess::Only(ids) => format!("Sees {} titles", ids.len()),
    };
    let button = theme::secondary_button(ui, &label);
    let mut changed = None;
    egui::Popup::menu(&button)
        .id(ui.make_persistent_id(salt))
        .width(300.0)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            let mut everything = matches!(current, TitleAccess::Everything);
            if ui
                .checkbox(&mut everything, "Everything, including what's added later")
                .changed()
            {
                changed = Some(if everything {
                    TitleAccess::Everything
                } else {
                    TitleAccess::Only(Vec::new())
                });
            }
            if let TitleAccess::Only(ids) = current {
                ui.separator();
                egui::ScrollArea::vertical()
                    .max_height(320.0)
                    .show(ui, |ui| {
                        for title in titles {
                            let mut on = ids.contains(&title.id);
                            if ui.checkbox(&mut on, &title.name).changed() {
                                let mut next: Vec<String> =
                                    ids.iter().filter(|id| **id != title.id).cloned().collect();
                                if on {
                                    next.push(title.id.clone());
                                }
                                changed = Some(TitleAccess::Only(next));
                            }
                        }
                        if titles.is_empty() {
                            ui.label(RichText::new("The library is empty.").color(theme::muted()));
                        }
                    });
            }
        });
    changed
}

/// Releases that stalled or were blocked from the stream picker, newest first,
/// each with an Unblock button.
fn blocklist(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    ui.add_space(14.0);
    if snap.blocklist.is_empty() {
        ui.label(
            RichText::new(
                "Nothing blocked. Streams that stall are blocked here so Auto-Play skips them; \
                 right-click a stream in the picker to block it yourself.",
            )
            .size(12.5)
            .color(theme::muted()),
        );
        ui.add_space(14.0);
        return;
    }
    for (index, blocked) in snap.blocklist.iter().rev().enumerate() {
        if index > 0 {
            divider(ui);
        }
        let title = snap
            .titles
            .iter()
            .find(|t| t.id == blocked.title_id)
            .map_or(blocked.title_id.as_str(), |t| t.name.as_str());
        let scope = blocked.video_key.as_deref().map_or_else(
            || "every episode".to_owned(),
            super::stream_picker::episode_label,
        );
        row(
            ui,
            &blocked.name,
            &format!("{title} · {scope} · {}", blocked.reason),
            |ui| {
                if theme::secondary_button(ui, "Unblock").clicked() {
                    actions.push(Action::Send(Command::Unblock {
                        title: blocked.title_id.clone(),
                        key: blocked.key.clone(),
                    }));
                }
            },
        );
    }
}

/// The viewer's indexers for the Search page: each a Torznab API or an RSS feed,
/// with its address, key, an on/off switch, a connection test and a remove button.
fn indexers(ui: &mut Ui, list: &mut Vec<Indexer>) {
    ui.add_space(14.0);
    ui.add(
        egui::Label::new(
            RichText::new(
                "Search uses the indexers you add here: Torznab APIs (Jackett, Prowlarr or a tracker's own) and torrent RSS feeds that projects publish. Sajilo doesn't include any.",
            )
            .size(12.5)
            .color(theme::muted()),
        )
        .wrap(),
    );
    ui.add_space(10.0);
    prowlarr_import(ui, list);
    ui.add_space(10.0);
    let mut remove = None;
    for (index, indexer) in list.iter_mut().enumerate() {
        let id = ui.scope_id().with(("indexer", index));
        egui::Frame::new()
            .fill(theme::wash(5))
            .corner_radius(12)
            .inner_margin(14)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                indexer_card(ui, id, indexer, &mut remove, index);
            });
        ui.add_space(8.0);
    }
    if let Some(index) = remove {
        list.remove(index);
    }
    ui.horizontal(|ui| {
        if ui
            .button(icons::with_label(Icon::Plus, "Add Torznab indexer"))
            .clicked()
        {
            list.push(Indexer::new(Kind::Torznab));
        }
        if ui
            .button(icons::with_label(Icon::Rss, "Add RSS feed"))
            .clicked()
        {
            list.push(Indexer::new(Kind::Rss));
        }
        if ui
            .button(icons::with_label(Icon::Braces, "Add JSON API"))
            .clicked()
        {
            list.push(Indexer::new(Kind::Json));
        }
    });
    ui.add_space(8.0);
    templates(ui, list);
    ui.add_space(14.0);
}

/// Importing indexers from a template file, and saving them as one: Sajilo's own
/// JSON format, with keys and credentials left out.
fn templates(ui: &mut Ui, list: &mut Vec<Indexer>) {
    let id = ui.scope_id().with("templates");
    let mut message: Option<(String, bool)> = ui.data_mut(|d| d.get_temp(id));
    ui.horizontal(|ui| {
        if ui
            .button(icons::with_label(Icon::FileInput, "Import template…"))
            .on_hover_text("Add indexers from a Sajilo template file. Their keys are left for you to fill in.")
            .clicked()
            && let Some(path) = rfd::FileDialog::new()
                .add_filter("Sajilo indexer template", &["json"])
                .pick_file()
        {
            message = Some(match std::fs::read_to_string(&path)
                .map_err(anyhow::Error::from)
                .and_then(|text| torrent::indexer::template::import(&text))
            {
                Ok(found) => {
                    let total = found.len();
                    let needs_key = found.iter().any(|i| i.kind != Kind::Rss);
                    let added = torrent::indexer::merge(list, found);
                    let mut text = format!("Added {added} of {total} indexers.");
                    if added > 0 && needs_key {
                        text.push_str(" Add your API keys where they need one.");
                    }
                    (text, true)
                }
                Err(e) => (format!("Couldn't import it: {e:#}"), false),
            });
        }
        if !list.is_empty() && ui
            .button(icons::with_label(Icon::FileOutput, "Export as template…"))
            .on_hover_text("Save these indexers to share. API keys, credential headers and key parameters are left out.")
            .clicked()
            && let Some(saved) = save_template(list)
        {
            message = Some(saved);
        }
    });
    if let Some((text, ok)) = &message {
        ui.label(RichText::new(text.as_str()).size(12.5).color(if *ok {
            theme::muted()
        } else {
            theme::error()
        }));
    }
    ui.data_mut(|d| match message {
        Some(message) => {
            d.insert_temp(id, message);
        }
        None => d.remove::<(String, bool)>(id),
    });
}

/// Asks where to save `indexers` as a template, and saves it there; says how it
/// went, and whether it worked.
fn save_template(indexers: &[Indexer]) -> Option<(String, bool)> {
    let name = match indexers {
        [one] if !one.label().is_empty() => {
            format!("{}.json", one.label().replace(['/', ':', '\\'], "-"))
        }
        _ => "indexers.json".to_owned(),
    };
    let path = rfd::FileDialog::new()
        .add_filter("Sajilo indexer template", &["json"])
        .set_file_name(name)
        .save_file()?;
    let saved = torrent::indexer::template::export(indexers)
        .and_then(|text| torrent::library::write_atomically(&path, text.as_bytes()));
    Some(match saved {
        Ok(()) => (format!("Saved {} without keys.", path.display()), true),
        Err(e) => (format!("Couldn't save it: {e:#}"), false),
    })
}

/// The JSON API description: request, where the results are and what each field
/// is, with problems listed as they are typed.
fn json_settings(ui: &mut Ui, id: egui::Id, indexer: &mut Indexer) {
    use torrent::indexer::json::{CategoryMap, Method};
    let api_key = indexer.api_key.clone();
    let api = &mut indexer.json;
    ui.add_space(6.0);
    ui.checkbox(
        &mut indexer.allow_local,
        "Allow addresses on this computer or local network",
    )
    .on_hover_text("Off by default so a typed URL can't reach private services. Turn on only for an API you run yourself.");
    egui::CollapsingHeader::new(RichText::new("API settings").size(13.0))
        .id_salt(id.with("json"))
        .default_open(indexer.url.trim().is_empty())
        .show(ui, |ui| {
            hint(ui, "Placeholders: {query} {category} {offset} {limit} {page} {apikey}. Paths are dotted field names such as data.items or files.0.size.");
            labelled(ui, "Search path", |ui| {
                sized_field(ui, &mut api.path, "/search", false, 260.0);
                for (method, label) in [(Method::Get, "GET"), (Method::Post, "POST (JSON body)")] {
                    ui.selectable_value(&mut api.method, method, label);
                }
            });
            pairs(ui, "Parameters", &mut api.params, "q", "{query}", false);
            pairs(ui, "Headers", &mut api.headers, "Authorization", "Bearer {apikey}", true);
            labelled(ui, "Results list", |ui| {
                sized_field(ui, &mut api.results_path, "empty if the answer is the list", false, 260.0);
            });
            labelled(ui, "Total count", |ui| {
                sized_field(ui, &mut api.total_path, "optional, e.g. total", false, 260.0);
            });
            ui.add_space(4.0);
            ui.label(RichText::new("Fields in each result").size(12.5).strong());
            let fields = &mut api.fields;
            egui::Grid::new(id.with("fields"))
                .num_columns(4)
                .spacing(vec2(10.0, 6.0))
                .show(ui, |ui| {
                    let rows: [(&str, &mut String); 10] = [
                        ("Title *", &mut fields.title),
                        ("Info hash", &mut fields.infohash),
                        ("Magnet", &mut fields.magnet),
                        ("Download URL", &mut fields.download),
                        ("Seeders", &mut fields.seeders),
                        ("Leechers", &mut fields.leechers),
                        ("Size (bytes)", &mut fields.size),
                        ("Category", &mut fields.category),
                        ("Details page", &mut fields.details),
                        ("Published", &mut fields.published),
                    ];
                    for (index, (label, value)) in rows.into_iter().enumerate() {
                        ui.label(RichText::new(label).size(12.5).color(theme::muted()));
                        sized_field(ui, value, "not given", false, 180.0);
                        if index % 2 == 1 {
                            ui.end_row();
                        }
                    }
                });
            hint(ui, "* Needed, plus an info hash, magnet or download URL. With only a hash, Sajilo builds the magnet link.");
            ui.add_space(4.0);
            ui.label(RichText::new("Categories").size(12.5).strong());
            hint(ui, "The API's own value for each category, used for {category} and to label results.");
            let mut remove = None;
            for (index, map) in api.categories.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    egui::ComboBox::from_id_salt(id.with(("cat", index)))
                        .selected_text(category_name(map.torznab))
                        .width(150.0)
                        .show_ui(ui, |ui| {
                            for (torznab, name) in TORZNAB_CATEGORIES {
                                ui.selectable_value(&mut map.torznab, *torznab, *name);
                            }
                        });
                    sized_field(ui, &mut map.value, "the API's value", false, 180.0);
                    if step_button(ui, Icon::X, true).clicked() {
                        remove = Some(index);
                    }
                });
            }
            if let Some(index) = remove {
                api.categories.remove(index);
            }
            if ui.small_button(icons::with_label(Icon::Plus, "Map a category")).clicked() {
                api.categories.push(CategoryMap {
                    torznab: 5000,
                    value: String::new(),
                });
            }
        });
    for problem in api.problems(&api_key) {
        ui.label(
            RichText::new(icons::with_label(Icon::TriangleAlert, &problem))
                .size(12.0)
                .color(theme::warn()),
        );
    }
}

const TORZNAB_CATEGORIES: &[(u32, &str)] = &[
    (2000, "Movies"),
    (2040, "Movies/HD"),
    (3000, "Audio"),
    (4000, "Software"),
    (5000, "TV"),
    (5040, "TV/HD"),
    (7000, "Books"),
    (8000, "Other"),
];

fn category_name(id: u32) -> String {
    TORZNAB_CATEGORIES
        .iter()
        .find(|(c, _)| *c == id)
        .map_or_else(|| id.to_string(), |(_, name)| (*name).to_owned())
}

fn hint(ui: &mut Ui, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).size(11.5).color(theme::muted())).wrap());
}

fn labelled(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.add_sized(
            vec2(100.0, 20.0),
            egui::Label::new(RichText::new(label).size(12.5).color(theme::muted())),
        );
        add(ui);
    });
}

/// Editable name/value rows; `secret` masks values (for headers that carry keys).
fn pairs(
    ui: &mut Ui,
    label: &str,
    list: &mut Vec<torrent::indexer::json::Pair>,
    name_hint: &str,
    value_hint: &str,
    secret: bool,
) {
    ui.add_space(4.0);
    ui.label(RichText::new(label).size(12.5).strong());
    let mut remove = None;
    for (index, pair) in list.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            sized_field(ui, &mut pair.name, name_hint, false, 160.0);
            let mask = secret && !pair.value.contains('{');
            sized_field(ui, &mut pair.value, value_hint, mask, 240.0);
            if step_button(ui, Icon::X, true).clicked() {
                remove = Some(index);
            }
        });
    }
    if let Some(index) = remove {
        list.remove(index);
    }
    if ui
        .small_button(icons::with_label(
            Icon::Plus,
            &format!("Add {}", label.to_lowercase().trim_end_matches('s')),
        ))
        .clicked()
    {
        list.push(torrent::indexer::json::Pair::default());
    }
}

/// Stremio add-ons: install by manifest URL, then switch on and off, configure,
/// test, update or remove each one.
fn addons(ui: &mut Ui, view: &AddonsView, actions: &mut Vec<Action>) {
    ui.add_space(14.0);
    ui.add(
        egui::Label::new(
            RichText::new(
                "Add-ons that speak the Stremio add-on protocol add catalogs, details, streams and subtitles. Sajilo doesn't include any; paste the manifest URL of one you trust, or open a link a friend shared.",
            )
            .size(12.5)
            .color(theme::muted()),
        )
        .wrap(),
    );
    ui.add_space(10.0);
    let id = ui.scope_id().with("addon-install");
    let (mut url, mut allow_local) = ui
        .data_mut(|d| d.get_temp::<(String, bool)>(id))
        .unwrap_or_default();
    ui.horizontal(|ui| {
        let width = (ui.available_width() - 130.0).max(240.0);
        sized_field(
            ui,
            &mut url,
            "https://…/manifest.json or stremio://…",
            false,
            width,
        );
        let ready = !view.installing && !url.trim().is_empty();
        if theme::Btn::new(
            &icons::with_label(Icon::Download, "Install"),
            theme::Kind::Secondary,
        )
        .enabled(ready)
        .min_width(110.0)
        .show(ui)
        .clicked()
        {
            actions.push(Action::Send(Command::InstallAddon {
                url: url.clone(),
                allow_local,
            }));
        }
    });
    ui.checkbox(
        &mut allow_local,
        "It runs on this computer or my local network",
    )
    .on_hover_text("Off by default, so a pasted URL can't reach private services.");
    if view.installing {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(
                RichText::new("Loading the manifest…")
                    .size(12.5)
                    .color(theme::muted()),
            );
        });
    } else if let Some((ok, message)) = &view.message {
        let (icon, color) = if *ok {
            (Icon::Check, theme::good())
        } else {
            (Icon::TriangleAlert, theme::error())
        };
        ui.label(
            RichText::new(icons::with_label(icon, message))
                .size(12.5)
                .color(color),
        );
        if *ok {
            url.clear();
        }
    }
    ui.data_mut(|d| d.insert_temp(id, (url, allow_local)));
    super::addon_link::share_block(ui, view);
    ui.add_space(10.0);
    for addon in &view.installed {
        egui::Frame::new()
            .fill(theme::wash(5))
            .corner_radius(12)
            .inner_margin(14)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                addon_card(ui, addon, view.busy.contains(&addon.id), actions);
            });
        ui.add_space(8.0);
    }
    ui.add_space(6.0);
}

/// One-click migration from Stremio (used in Settings and the welcome wizard).
pub(super) fn stremio_import_block(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    let email_id = egui::Id::NULL.with("stremio-import-email");
    let pass_id = egui::Id::NULL.with("stremio-import-pass");
    let file_err_id = egui::Id::NULL.with("stremio-import-file-err");
    let mut email = ui.data_mut(|d| d.get_temp::<String>(email_id).unwrap_or_default());
    let mut password = ui.data_mut(|d| d.get_temp::<String>(pass_id).unwrap_or_default());
    let mut file_err = ui.data_mut(|d| d.get_temp::<Option<String>>(file_err_id).flatten());

    ui.label(
        RichText::new("Coming from Stremio? Bring your addons and library.")
            .size(14.5)
            .strong()
            .color(theme::text()),
    );
    ui.add_space(2.0);
    hint(
        ui,
        "Your email and password are used once to fetch your add-ons and watch history, then discarded immediately.",
    );
    ui.add_space(8.0);
    ui.horizontal_wrapped(|ui| {
        sized_field(ui, &mut email, "Stremio email", false, 210.0);
        sized_field(ui, &mut password, "Password", true, 180.0);
        let ready = !snap.stremio_import.busy && !email.trim().is_empty() && !password.is_empty();
        if theme::Btn::new("Import from Stremio", theme::Kind::Primary)
            .size(theme::Size::Small)
            .enabled(ready)
            .show(ui)
            .clicked()
        {
            actions.push(Action::Send(Command::ImportStremio {
                email: email.trim().to_owned(),
                password: std::mem::take(&mut password),
            }));
            file_err = None;
        }
        if theme::Btn::new(
            &icons::with_label(Icon::Upload, "Import exported addons (.json)"),
            theme::Kind::Secondary,
        )
        .size(theme::Size::Small)
        .enabled(!snap.stremio_import.busy)
        .show(ui)
        .clicked()
            && let Some(path) = rfd::FileDialog::new()
                .add_filter("JSON", &["json"])
                .pick_file()
        {
            match std::fs::read_to_string(&path) {
                Ok(text) => {
                    actions.push(Action::Send(Command::ImportStremioAddonsJson(text)));
                    file_err = None;
                }
                Err(err) => {
                    file_err = Some(format!("Could not read file: {err}"));
                }
            }
        }
        if snap.stremio_import.busy {
            ui.spinner();
        }
    });

    if let Some(summary) = &snap.stremio_import.summary {
        ui.add_space(6.0);
        ui.label(RichText::new(summary).size(12.5).color(theme::good()));
    }
    if let Some(err) = file_err.as_ref().or(snap.stremio_import.error.as_ref()) {
        ui.add_space(6.0);
        ui.label(RichText::new(err).size(12.5).color(theme::error()));
    }

    ui.data_mut(|d| {
        d.insert_temp(email_id, email);
        d.insert_temp(pass_id, password);
        d.insert_temp(file_err_id, file_err);
    });
}

fn addon_card(ui: &mut Ui, addon: &AddonView, busy: bool, actions: &mut Vec<Action>) {
    ui.horizontal(|ui| {
        ui.label(icons::sized(Icon::Puzzle, 22.0).color(ACCENT));
        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(&addon.name).size(15.0).strong());
                ui.label(RichText::new(format!("v{}", addon.version)).size(12.0).color(theme::muted()));
            });
            ui.label(RichText::new(&addon.host).size(11.5).color(theme::muted()))
                .on_hover_text("The full URL is kept private: it can hold the add-on's settings.");
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if step_button(ui, Icon::Trash2, !busy)
                .on_hover_text("Uninstall")
                .clicked()
            {
                actions.push(Action::Send(Command::RemoveAddon(addon.id.clone())));
            }
            ui.add_space(6.0);
            let mut enabled = addon.enabled;
            theme::switch(ui, &mut enabled);
            if enabled != addon.enabled {
                actions.push(Action::Send(Command::SetAddonEnabled {
                    id: addon.id.clone(),
                    enabled,
                }));
            }
            ui.add_space(8.0);
            if theme::Btn::new(&icons::with_label(Icon::RefreshCw, "Update"), theme::Kind::Secondary).enabled(!busy).show(ui).clicked()
            {
                actions.push(Action::Send(Command::UpdateAddon(addon.id.clone())));
            }
            if theme::Btn::new(&icons::with_label(Icon::PlugZap, "Test"), theme::Kind::Secondary).enabled(!busy).show(ui).clicked()
            {
                actions.push(Action::Send(Command::TestAddon(addon.id.clone())));
            }
            if let Some(url) = &addon.configure_url
                && ui
                    .button(icons::with_label(Icon::Settings2, "Configure"))
                    .on_hover_text("Opens the add-on's settings page in your browser. After saving there, install the new URL it gives you.")
                    .clicked()
            {
                ui.ctx().open_url(egui::OpenUrl::new_tab(url));
            }
        });
    });
    if !addon.description.trim().is_empty() {
        ui.add(
            egui::Label::new(
                RichText::new(addon.description.trim())
                    .size(12.5)
                    .color(theme::muted()),
            )
            .wrap(),
        );
    }
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        for resource in &addon.resources {
            chip(ui, resource, ACCENT);
        }
        for kind in &addon.types {
            chip(ui, kind, theme::muted());
        }
        if addon.catalogs > 0 {
            chip(ui, &format!("{} catalogs", addon.catalogs), theme::muted());
        }
        if addon.p2p {
            chip(ui, "torrent streams", theme::muted());
        }
        if addon.adult {
            chip(ui, "adult", theme::error());
        }
        if addon.allow_local {
            chip(ui, "local network", theme::muted());
        }
    });
    if addon.configuration_required {
        ui.label(
            RichText::new(icons::with_label(
                Icon::TriangleAlert,
                "Needs configuring first: use Configure, then install the URL it gives you.",
            ))
            .size(12.0)
            .color(theme::warn()),
        );
    }
    if busy {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(RichText::new("Working…").size(12.5).color(theme::muted()));
        });
    } else {
        match &addon.test {
            Some(Ok(what)) => {
                ui.label(
                    RichText::new(icons::with_label(Icon::Check, what))
                        .size(12.5)
                        .color(theme::good()),
                );
            }
            Some(Err(why)) => {
                ui.label(
                    RichText::new(icons::with_label(Icon::TriangleAlert, why))
                        .size(12.5)
                        .color(theme::error()),
                );
            }
            None => {}
        }
    }
}

/// Where a connection test is.
#[derive(Clone, Default)]
enum TestState {
    #[default]
    Untested,
    Testing,
    Passed(String),
    Failed(String),
}

type SharedTest = std::sync::Arc<std::sync::Mutex<TestState>>;

fn indexer_card(
    ui: &mut Ui,
    id: egui::Id,
    indexer: &mut Indexer,
    remove: &mut Option<usize>,
    index: usize,
) {
    let test: SharedTest = ui.data_mut(|d| d.get_temp_mut_or_default::<SharedTest>(id).clone());
    let state = test.lock().map(|s| s.clone()).unwrap_or_default();
    ui.horizontal(|ui| {
        let (dot, tip) = match &state {
            TestState::Untested => (theme::wash(50), "Not tested yet".to_owned()),
            TestState::Testing => (theme::text(), "Testing…".to_owned()),
            TestState::Passed(what) => (theme::good(), what.clone()),
            TestState::Failed(why) => (theme::error(), why.clone()),
        };
        let (rect, response) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
        ui.painter().circle_filled(rect.center(), 4.5, dot);
        response.on_hover_text(tip);
        sized_field(ui, &mut indexer.name, "Name", false, 190.0);
        ui.add_space(4.0);
        for (kind, label) in [
            (Kind::Torznab, "Torznab"),
            (Kind::Rss, "RSS feed"),
            (Kind::Json, "JSON API"),
        ] {
            if ui.selectable_label(indexer.kind == kind, label).clicked() && indexer.kind != kind {
                indexer.kind = kind;
                if kind == Kind::Torznab && indexer.api_path.is_empty() {
                    "/api".clone_into(&mut indexer.api_path);
                }
            }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if step_button(ui, Icon::Trash2, true)
                .on_hover_text("Remove this indexer")
                .clicked()
            {
                *remove = Some(index);
            }
            if step_button(ui, Icon::FileOutput, true)
                .on_hover_text("Save this indexer as a template to share, without its key")
                .clicked()
                && let Some(text) = save_template(std::slice::from_ref(indexer))
            {
                ui.data_mut(|d| d.insert_temp(id.with("saved"), text));
            }
            ui.add_space(6.0);
            theme::switch(ui, &mut indexer.enabled);
            ui.label(
                RichText::new("Use in search")
                    .size(12.5)
                    .color(theme::muted()),
            );
            ui.add_space(10.0);
            let testing = matches!(state, TestState::Testing);
            if theme::Btn::new(
                &icons::with_label(Icon::PlugZap, "Test"),
                theme::Kind::Secondary,
            )
            .enabled(!testing)
            .show(ui)
            .clicked()
            {
                start_test(ui.ctx(), &test, indexer.clone());
            }
        });
    });
    if let Some((text, ok)) = ui.data(|d| d.get_temp::<(String, bool)>(id.with("saved"))) {
        ui.label(RichText::new(text).size(12.5).color(if ok {
            theme::muted()
        } else {
            theme::error()
        }));
    }
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        let available = ui.available_width();
        match indexer.kind {
            Kind::Torznab => {
                let url_width = (available - 360.0).max(220.0);
                sized_field(
                    ui,
                    &mut indexer.url,
                    "Base URL, e.g. http://localhost:9696/1",
                    false,
                    url_width,
                );
                sized_field(ui, &mut indexer.api_path, "/api", false, 140.0);
                sized_field(ui, &mut indexer.api_key, "API key (if needed)", true, 200.0);
            }
            Kind::Rss => {
                let url_width = (available - 220.0).max(220.0);
                sized_field(
                    ui,
                    &mut indexer.url,
                    "Feed URL, e.g. https://example.org/torrents.xml",
                    false,
                    url_width,
                );
                feed_category(ui, id, &mut indexer.categories);
            }
            Kind::Json => {
                let url_width = (available - 220.0).max(220.0);
                sized_field(
                    ui,
                    &mut indexer.url,
                    "Base URL, e.g. https://api.example.org",
                    false,
                    url_width,
                );
                sized_field(ui, &mut indexer.api_key, "API key (if needed)", true, 200.0);
            }
        }
    });
    if indexer.kind == Kind::Json {
        json_settings(ui, id, indexer);
    }
    if indexer.kind == Kind::Torznab && !indexer.url.trim().is_empty() {
        ui.label(
            RichText::new(format!("Requests go to {}", indexer.endpoint()))
                .size(11.5)
                .color(theme::muted()),
        );
    }
    let url = indexer.url.trim();
    if !url.is_empty() && !url.starts_with("http") {
        ui.label(
            RichText::new("The URL should start with http:// or https://")
                .size(12.0)
                .color(theme::error()),
        );
    }
    match &state {
        TestState::Testing => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(RichText::new("Testing…").size(12.5).color(theme::muted()));
            });
        }
        TestState::Passed(what) => {
            ui.label(
                RichText::new(icons::with_label(
                    Icon::Check,
                    &format!("Connected: {what}"),
                ))
                .size(12.5)
                .color(theme::good()),
            );
        }
        TestState::Failed(why) => {
            ui.label(
                RichText::new(icons::with_label(Icon::TriangleAlert, why))
                    .size(12.5)
                    .color(theme::error()),
            );
        }
        TestState::Untested => {}
    }
}

fn start_test(ctx: &egui::Context, test: &SharedTest, indexer: Indexer) {
    if let Ok(mut state) = test.lock() {
        *state = TestState::Testing;
    }
    let (test, ctx) = (test.clone(), ctx.clone());
    crate::updater::spawn(move || async move {
        let next = match torrent::indexer::test(&indexer).await {
            Ok(what) => TestState::Passed(what),
            Err(why) => TestState::Failed(why.to_string()),
        };
        if let Ok(mut state) = test.lock() {
            *state = next;
        }
        ctx.request_repaint();
    });
}

/// What an RSS feed holds, so category searches skip feeds that can't match.
fn feed_category(ui: &mut Ui, id: egui::Id, categories: &mut Vec<u32>) {
    const CHOICES: &[(Option<u32>, &str)] = &[
        (None, "Anything"),
        (Some(2000), "Movies"),
        (Some(5000), "TV"),
        (Some(3000), "Audio"),
        (Some(4000), "Software"),
        (Some(7000), "Books"),
        (Some(8000), "Other"),
    ];
    let current = categories.first().copied();
    let label = CHOICES
        .iter()
        .find(|(c, _)| *c == current)
        .map_or("Custom", |(_, l)| l);
    egui::ComboBox::from_id_salt(id.with("feed-category"))
        .selected_text(format!("Holds: {label}"))
        .width(180.0)
        .show_ui(ui, |ui| {
            for (choice, name) in CHOICES {
                if ui.selectable_label(current == *choice, *name).clicked() {
                    *categories = choice.iter().copied().collect();
                }
            }
        });
}

/// Sajilo's own Torznab API: a switch, the port, and the URL and key to give
/// Sonarr, Radarr or Prowlarr.
fn server(ui: &mut Ui, settings: &mut ServerSettings, status: &ServerStatus) {
    row(
        ui,
        "Serve a Torznab API",
        "Lets apps on this computer (Sonarr, Radarr, Prowlarr) search all your indexers through Sajilo, as one indexer.",
        |ui| {
            theme::switch(ui, &mut settings.enabled);
        },
    );
    // Made here, in the copy being edited, so later edits keep the same key.
    if settings.enabled && settings.api_key.is_empty() {
        settings.api_key = torrent::torznab_server::new_api_key();
    }
    divider(ui);
    row(
        ui,
        "Port",
        "On 127.0.0.1, so only this computer can connect.",
        |ui| {
            let mut port = i64::from(settings.port);
            if ui
                .add(
                    egui::DragValue::new(&mut port)
                        .range(1024..=65535)
                        .speed(1.0),
                )
                .changed()
            {
                settings.port = u16::try_from(port).unwrap_or(settings.port);
            }
        },
    );
    if !settings.enabled {
        return;
    }
    divider(ui);
    row(
        ui,
        "URL",
        "Add Sajilo in the other app as a Torznab indexer with this URL.",
        |ui| {
            copy_value(ui, &settings.url(), false);
        },
    );
    divider(ui);
    row(
        ui,
        "API key",
        "The other app sends this key. Make a new one to lock out apps that have the old one.",
        |ui| {
            if ui
                .button(icons::with_label(Icon::RefreshCw, "New key"))
                .clicked()
            {
                settings.api_key = torrent::torznab_server::new_api_key();
            }
            copy_value(ui, &settings.api_key, true);
        },
    );
    divider(ui);
    ui.add_space(10.0);
    match (&status.listening, &status.error) {
        (_, Some(why)) => {
            ui.label(
                RichText::new(icons::with_label(
                    Icon::TriangleAlert,
                    &format!("Couldn't start: {why}"),
                ))
                .size(12.5)
                .color(theme::error()),
            );
        }
        (Some(url), None) => {
            ui.label(
                RichText::new(icons::with_label(Icon::Check, &format!("Serving at {url}")))
                    .size(12.5)
                    .color(theme::good()),
            );
        }
        (None, None) => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(RichText::new("Starting…").size(12.5).color(theme::muted()));
            });
        }
    }
    ui.add_space(10.0);
}

/// A value with a Copy button; secrets are shown masked.
fn copy_value(ui: &mut Ui, value: &str, secret: bool) {
    if theme::Btn::new(
        &icons::with_label(Icon::Copy, "Copy"),
        theme::Kind::Secondary,
    )
    .size(theme::Size::Small)
    .show(ui)
    .clicked()
    {
        ui.ctx().copy_text(value.to_owned());
    }
    let shown = if secret && !value.is_empty() {
        format!("{}…", &value[..value.len().min(6)])
    } else {
        value.to_owned()
    };
    ui.label(RichText::new(shown).monospace().size(12.5));
}

/// Where a Prowlarr import is.
#[derive(Clone, Default)]
enum ImportState {
    #[default]
    Idle,
    Working,
    Found(Vec<Indexer>),
    Imported {
        added: usize,
        total: usize,
    },
    Failed(String),
}

/// The Prowlarr box's fields, kept between frames.
#[derive(Clone, Default)]
struct ProwlarrImport {
    url: String,
    key: String,
    state: std::sync::Arc<std::sync::Mutex<ImportState>>,
}

/// Address and key of a Prowlarr instance, and a button that adds every torrent
/// indexer set up there.
fn prowlarr_import(ui: &mut Ui, list: &mut Vec<Indexer>) {
    let id = ui.scope_id().with("prowlarr");
    let mut import: ProwlarrImport =
        ui.data_mut(|d| d.get_temp(id))
            .unwrap_or_else(|| ProwlarrImport {
                url: "http://localhost:9696".to_owned(),
                ..ProwlarrImport::default()
            });
    let mut state = import.state.lock().map(|s| s.clone()).unwrap_or_default();
    if let ImportState::Found(found) = state {
        let total = found.len();
        let added = torrent::indexer::merge(list, found);
        state = ImportState::Imported { added, total };
        if let Ok(mut shared) = import.state.lock() {
            *shared = state.clone();
        }
    }
    egui::Frame::new()
        .fill(ACCENT.gamma_multiply(0.08))
        .stroke(egui::Stroke::new(1.0, ACCENT.gamma_multiply(0.3)))
        .corner_radius(12)
        .inner_margin(14)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("Import from Prowlarr").strong());
            ui.label(
                RichText::new("Adds every torrent indexer set up in Prowlarr, each with its own switch below. The API key is in Prowlarr under Settings → General.")
                    .size(12.0)
                    .color(theme::muted()),
            );
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let url_width = (ui.available_width() - 360.0).max(200.0);
                sized_field(ui, &mut import.url, "http://localhost:9696", false, url_width);
                sized_field(ui, &mut import.key, "Prowlarr API key", true, 200.0);
                let working = matches!(state, ImportState::Working);
                let ready = !working && !import.url.trim().is_empty() && !import.key.trim().is_empty();
                if theme::Btn::new(&icons::with_label(Icon::Download, "Import"), theme::Kind::Secondary).enabled(ready).min_width(110.0).show(ui).clicked()
                {
                    if let Ok(mut shared) = import.state.lock() {
                        *shared = ImportState::Working;
                    }
                    let (url, key, shared, ctx) = (import.url.clone(), import.key.clone(), import.state.clone(), ui.ctx().clone());
                    crate::updater::spawn(move || async move {
                        let next = match torrent::indexer::prowlarr_indexers(&url, &key).await {
                            Ok(found) => ImportState::Found(found),
                            Err(e) => ImportState::Failed(format!("{e:#}")),
                        };
                        if let Ok(mut shared) = shared.lock() {
                            *shared = next;
                        }
                        ctx.request_repaint();
                    });
                }
            });
            match &state {
                ImportState::Idle | ImportState::Found(_) => {}
                ImportState::Working => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(RichText::new("Asking Prowlarr…").size(12.5).color(theme::muted()));
                    });
                }
                ImportState::Imported { added, total } => {
                    let text = if *total == 0 {
                        "Prowlarr has no torrent indexers set up yet.".to_owned()
                    } else if *added == 0 {
                        format!("All {total} Prowlarr indexers are already here.")
                    } else {
                        format!("Added {added} of {total} indexers from Prowlarr.")
                    };
                    ui.label(RichText::new(text).size(12.5).color(theme::good()));
                }
                ImportState::Failed(why) => {
                    ui.label(RichText::new(why).size(12.5).color(theme::error()));
                }
            }
        });
    ui.data_mut(|d| d.insert_temp(id, import));
}

/// A dark rounded text field of a given width.
fn sized_field(ui: &mut Ui, text: &mut String, hint: &str, secret: bool, width: f32) {
    egui::Frame::new()
        .fill(theme::sunken())
        .corner_radius(10)
        .stroke(egui::Stroke::new(1.0, theme::wash(16)))
        .inner_margin(egui::Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.add(
                TextEdit::singleline(text)
                    .hint_text(hint)
                    .password(secret)
                    .frame(egui::Frame::NONE)
                    .align(egui::Align2::LEFT_CENTER)
                    .desired_width(width - 24.0),
            );
        });
}

/// The running version, the last check's result and a button to check now.
fn update_row(ui: &mut Ui, updater: &mut crate::updater::Updater) {
    use crate::updater::{State, VERSION};
    let state = updater.state();
    let status = match &state {
        State::Idle => String::new(),
        State::Checking => "Checking…".to_owned(),
        State::UpToDate => "You're up to date.".to_owned(),
        State::Available(r) => format!("v{} available.", r.version),
        State::Installing(r) => format!("Downloading & installing v{}…", r.version),
        State::Ready => "Restart to apply.".to_owned(),
        State::Failed { message, .. } => message.clone(),
    };
    let description = if status.is_empty() {
        format!("Sajilo {VERSION}")
    } else {
        format!("Sajilo {VERSION} · {status}")
    };
    row(ui, "Version", &description, |ui| match &state {
        State::Available(release) => {
            if let Some(how) = release.manual {
                ui.hyperlink_to("Open releases page", &release.page_url)
                    .on_hover_text(how);
            } else if ui
                .button(icons::with_label(Icon::Download, "Update & Restart"))
                .clicked()
            {
                updater.install(ui.ctx(), release.clone());
            }
        }
        State::Checking | State::Installing(_) | State::Ready => {
            ui.spinner();
        }
        State::Failed {
            page_url: Some(url),
            ..
        } => {
            ui.horizontal(|ui| {
                ui.hyperlink_to("Open releases page", url);
                if ui
                    .button(icons::with_label(Icon::RefreshCw, "Check for Updates"))
                    .clicked()
                {
                    updater.check(ui.ctx());
                }
            });
        }
        _ => {
            if ui
                .button(icons::with_label(Icon::RefreshCw, "Check for Updates"))
                .clicked()
            {
                updater.check(ui.ctx());
            }
        }
    });
}

/// A titled card holding rows.
/// Resolutions a profile can list.
const RESOLUTIONS: [&str; 4] = ["2160p", "1080p", "720p", "480p"];

/// The quality profiles: one to edit at a time, picked from a row of pills.
fn profiles(ui: &mut Ui, list: &mut Vec<QualityProfile>) {
    use torrent::planner::DEFAULT_PROFILE;
    if !list.iter().any(|p| p.id == DEFAULT_PROFILE) {
        list.insert(0, QualityProfile::default());
    }
    let editing_id = ui.scope_id().with("editing-profile");
    let mut editing: String = ui
        .data_mut(|d| d.get_temp(editing_id))
        .filter(|id: &String| list.iter().any(|p| &p.id == id))
        .unwrap_or_else(|| DEFAULT_PROFILE.to_owned());
    ui.add_space(12.0);
    hint(
        ui,
        "Which releases a title accepts and how they are ordered. Titles use the default profile unless you pick another on their page.",
    );
    ui.add_space(8.0);
    ui.horizontal_wrapped(|ui| {
        for profile in list.iter() {
            if theme::pill(ui, &profile.name, profile.id == editing).clicked() {
                editing.clone_from(&profile.id);
            }
        }
        for preset in QualityProfile::presets() {
            let has = list.iter().any(|p| p.id == preset.id);
            if !has && theme::pill(ui, &format!("+ {}", preset.name), false).clicked() {
                editing.clone_from(&preset.id);
                list.push(preset);
            }
        }
        if theme::pill(ui, &icons::with_label(Icon::Plus, "New profile"), false).clicked() {
            let millis = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_millis());
            let profile = QualityProfile {
                id: format!("profile-{millis}"),
                name: format!("Profile {}", list.len() + 1),
                ..QualityProfile::default()
            };
            editing.clone_from(&profile.id);
            list.push(profile);
        }
    });
    ui.add_space(6.0);
    let delete = list
        .iter_mut()
        .find(|p| p.id == editing)
        .is_some_and(|profile| profile_editor(ui, profile));
    if delete {
        list.retain(|p| p.id != editing);
        DEFAULT_PROFILE.clone_into(&mut editing);
    }
    ui.data_mut(|d| d.insert_temp(editing_id, editing));
}

/// Plain names for the resolutions, beside their technical ones.
fn resolution_name(resolution: &str) -> &'static str {
    match resolution {
        "2160p" => "4K",
        "1080p" => "Full HD",
        "720p" => "HD",
        "480p" => "SD",
        _ => "",
    }
}

/// What one row of the resolution list asked for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ResolutionEdit {
    Up(usize),
    Down(usize),
    Toggle(&'static str),
}

/// Applies a change from the resolution list: moves a chosen one up or down,
/// or switches one on (to the bottom of the chosen ones) or off.
fn edit_resolutions(chosen: &mut Vec<String>, edit: ResolutionEdit) {
    match edit {
        ResolutionEdit::Up(index) if index > 0 && index < chosen.len() => {
            chosen.swap(index - 1, index);
        }
        ResolutionEdit::Down(index) if index + 1 < chosen.len() => chosen.swap(index, index + 1),
        ResolutionEdit::Toggle(resolution) => {
            if let Some(at) = chosen.iter().position(|r| r == resolution) {
                chosen.remove(at);
            } else {
                chosen.push(resolution.to_owned());
            }
        }
        ResolutionEdit::Up(_) | ResolutionEdit::Down(_) => {}
    }
}

/// The resolutions as a ranked list: chosen ones first, numbered, with arrows
/// to reorder and a switch each; the ones switched off follow, greyed.
fn resolution_list(ui: &mut Ui, chosen: &mut Vec<String>) {
    let mut edit = None;
    let rows: Vec<(Option<usize>, &'static str)> = chosen
        .iter()
        .filter_map(|c| RESOLUTIONS.iter().copied().find(|r| r == c))
        .enumerate()
        .map(|(i, r)| (Some(i), r))
        .chain(
            RESOLUTIONS
                .into_iter()
                .filter(|r| !chosen.iter().any(|c| c == r))
                .map(|r| (None, r)),
        )
        .collect();
    let count = chosen.len();
    egui::Frame::new()
        .fill(theme::surface())
        .corner_radius(theme::CONTROL_RADIUS)
        .inner_margin(egui::vec2(6.0, 6.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width().min(520.0));
            ui.spacing_mut().item_spacing.y = 2.0;
            for (rank, resolution) in rows {
                let on = rank.is_some();
                ui.horizontal(|ui| {
                    ui.set_min_height(44.0);
                    ui.add_space(8.0);
                    let number = rank.map_or_else(|| "–".to_owned(), |i| (i + 1).to_string());
                    let (badge, _) =
                        ui.allocate_exact_size(egui::vec2(26.0, 26.0), egui::Sense::hover());
                    ui.painter().rect_filled(
                        badge,
                        8,
                        if on { theme::ACCENT } else { theme::wash(14) },
                    );
                    ui.painter().text(
                        badge.center(),
                        egui::Align2::CENTER_CENTER,
                        number,
                        egui::FontId::new(13.0, theme::semibold()),
                        if on { Color32::WHITE } else { theme::muted() },
                    );
                    ui.add_space(6.0);
                    let ink = if on { theme::text() } else { theme::muted() };
                    ui.label(
                        RichText::new(resolution_name(resolution))
                            .size(15.0)
                            .family(theme::semibold())
                            .color(ink),
                    );
                    ui.label(RichText::new(resolution).size(13.0).color(theme::muted()));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add_space(8.0);
                        let mut enabled = on;
                        if theme::switch(ui, &mut enabled) {
                            edit = Some(ResolutionEdit::Toggle(resolution));
                        }
                        if let Some(index) = rank {
                            ui.add_space(10.0);
                            let down = ui.add_enabled(
                                index + 1 < count,
                                egui::Button::new(icons::icon(Icon::ChevronDown))
                                    .min_size(egui::vec2(32.0, 32.0))
                                    .corner_radius(8),
                            );
                            if down.on_hover_text("Lower").clicked() {
                                edit = Some(ResolutionEdit::Down(index));
                            }
                            let up = ui.add_enabled(
                                index > 0,
                                egui::Button::new(icons::icon(Icon::ChevronUp))
                                    .min_size(egui::vec2(32.0, 32.0))
                                    .corner_radius(8),
                            );
                            if up.on_hover_text("Prefer it").clicked() {
                                edit = Some(ResolutionEdit::Up(index));
                            }
                        }
                    });
                });
            }
        });
    if let Some(edit) = edit {
        edit_resolutions(chosen, edit);
    }
}

/// The settings of one profile; true when the viewer asks to delete it.
fn profile_editor(ui: &mut Ui, profile: &mut QualityProfile) -> bool {
    let built_in = profile.id == torrent::planner::DEFAULT_PROFILE;
    row(ui, "Name", "Shown on title pages.", |ui| {
        field(ui, &mut profile.name, "Profile name", false);
    });
    divider(ui);
    ui.add_space(14.0);
    ui.label(RichText::new("Preferred quality").size(15.0));
    ui.label(
        RichText::new(
            "Sajilo plays the first one on this list it can find. Move them with the arrows; \
             switch off any you never want.",
        )
        .size(12.5)
        .color(theme::muted()),
    );
    ui.add_space(10.0);
    resolution_list(ui, &mut profile.resolutions);
    ui.add_space(14.0);
    divider(ui);
    row(
        ui,
        "Accept other resolutions",
        "Also accept releases whose resolution isn't listed or isn't known, after the listed ones.",
        |ui| {
            theme::switch(ui, &mut profile.allow_other_resolutions);
        },
    );
    divider(ui);
    row(
        ui,
        "File size",
        "Smallest and largest file to accept, in MB; 0 for no limit. Season packs are exempt.",
        |ui| {
            ui.add(
                egui::DragValue::new(&mut profile.max_size_mb)
                    .speed(50)
                    .prefix("max ")
                    .suffix(" MB"),
            );
            ui.add(
                egui::DragValue::new(&mut profile.min_size_mb)
                    .speed(10)
                    .prefix("min ")
                    .suffix(" MB"),
            );
        },
    );
    divider(ui);
    row(
        ui,
        "Minimum seeders",
        "Torrents with fewer are passed over. Ones whose seeders aren't known still count.",
        |ui| {
            ui.add(egui::DragValue::new(&mut profile.min_seeders).range(0..=1000));
        },
    );
    divider(ui);
    row(
        ui,
        "Reject words",
        "Releases whose name has any of these, comma separated, e.g. CAM, TS, HDCAM.",
        |ui| {
            field(ui, &mut profile.reject_words, "CAM, TS, HDCAM", false);
        },
    );
    divider(ui);
    row(
        ui,
        "Prefer words",
        "Codecs, HDR or release groups that go first among the same resolution, e.g. x265, HDR, NTb.",
        |ui| {
            field(ui, &mut profile.prefer_words, "x265, HDR", false);
        },
    );
    divider(ui);
    rules_editor(ui, profile);
    if built_in {
        return false;
    }
    divider(ui);
    let mut delete = false;
    row(
        ui,
        "Delete profile",
        "Titles using it go back to the default profile.",
        |ui| {
            delete = ui
                .button(
                    RichText::new(icons::with_label(Icon::Trash2, "Delete")).color(theme::error()),
                )
                .clicked();
        },
    );
    delete
}

fn rules_editor(ui: &mut Ui, profile: &mut QualityProfile) {
    use torrent::planner::Cond;

    row(
        ui,
        "Deduplicate across add-ons",
        "Merge identical torrents and streams found in multiple add-ons into one row.",
        |ui| {
            theme::switch(ui, &mut profile.rules.dedupe);
        },
    );
    divider(ui);
    stacked_row(
        ui,
        "Stream rules",
        "Require or exclude streams matching these rules.",
        |ui| {
            ui.horizontal_wrapped(|ui| {
                let mut toggle_req = |label: &str, cond: Cond| {
                    let on = profile.rules.require.contains(&cond);
                    if theme::pill(ui, label, on).clicked() {
                        if on {
                            profile.rules.require.retain(|c| *c != cond);
                        } else {
                            profile.rules.require.push(cond);
                        }
                    }
                };
                toggle_req("Require HDR / DV", Cond::Hdr);
                toggle_req("Require Cached", Cond::Cached);
                toggle_req("Require 1080p+", Cond::MinResolution("1080p".to_owned()));

                let cam = Cond::Regex("^(.*\\b(CAM|HDCAM|TS|TELESYNC)\\b.*)$".to_owned());
                let exc_cam = profile.rules.exclude.contains(&cam);
                if theme::pill(ui, "Exclude CAM / TS", exc_cam).clicked() {
                    if exc_cam {
                        profile.rules.exclude.retain(|c| *c != cam);
                    } else {
                        profile.rules.exclude.push(cam);
                    }
                }
            });
        },
    );
    egui::CollapsingHeader::new("Advanced (Regex rules)")
        .id_salt(("profile-regex", &profile.id))
        .show(ui, |ui| {
            let pat_id = egui::Id::NULL.with(("profile-regex-input", &profile.id));
            let mut pat = ui.data_mut(|d| d.get_temp::<String>(pat_id).unwrap_or_default());
            ui.horizontal(|ui| {
                sized_field(ui, &mut pat, "Case-insensitive regex…", false, 240.0);
                let has_pat = !pat.trim().is_empty();
                if theme::Btn::new("Require", theme::Kind::Secondary)
                    .size(theme::Size::Small)
                    .enabled(has_pat)
                    .show(ui)
                    .clicked()
                {
                    profile
                        .rules
                        .require
                        .push(Cond::Regex(pat.trim().to_owned()));
                    pat.clear();
                }
                if theme::Btn::new("Exclude", theme::Kind::Secondary)
                    .size(theme::Size::Small)
                    .enabled(has_pat)
                    .show(ui)
                    .clicked()
                {
                    profile
                        .rules
                        .exclude
                        .push(Cond::Regex(pat.trim().to_owned()));
                    pat.clear();
                }
            });
            ui.data_mut(|d| d.insert_temp(pat_id, pat));
            let mut drop_req = None;
            for (idx, cond) in profile.rules.require.iter().enumerate() {
                if let Cond::Regex(p) = cond {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!("Require /{p}/"))
                                .size(12.0)
                                .color(theme::good()),
                        );
                        if step_button(ui, Icon::X, true).clicked() {
                            drop_req = Some(idx);
                        }
                    });
                }
            }
            if let Some(idx) = drop_req {
                profile.rules.require.remove(idx);
            }
            let mut drop_exc = None;
            for (idx, cond) in profile.rules.exclude.iter().enumerate() {
                if let Cond::Regex(p) = cond {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!("Exclude /{p}/"))
                                .size(12.0)
                                .color(theme::warn()),
                        );
                        if step_button(ui, Icon::X, true).clicked() {
                            drop_exc = Some(idx);
                        }
                    });
                }
            }
            if let Some(idx) = drop_exc {
                profile.rules.exclude.remove(idx);
            }
        });
}

fn live_tv(ui: &mut Ui, draft: &mut Settings, snap: &Snapshot, actions: &mut Vec<Action>) {
    use torrent::iptv::IptvSource;

    let has_iptv_org = draft
        .iptv_sources
        .iter()
        .any(|s| matches!(s, IptvSource::IptvOrg));
    row(
        ui,
        "Public directory",
        "Free, publicly listed IPTV channels from iptv-org (only channels with working feeds appear).",
        |ui| {
            if has_iptv_org {
                if ui
                    .button(icons::with_label(Icon::Trash2, "Remove iptv-org"))
                    .clicked()
                {
                    draft
                        .iptv_sources
                        .retain(|s| !matches!(s, IptvSource::IptvOrg));
                }
            } else if theme::primary_button(
                ui,
                &icons::with_label(Icon::Plus, "Add iptv-org public directory"),
            )
            .clicked()
            {
                draft.iptv_sources.push(IptvSource::IptvOrg);
            }
        },
    );
    divider(ui);

    let m3u_id = ui.scope_id().with("live-tv-m3u-input");
    let mut loc: String = ui.data_mut(|d| d.get_temp(m3u_id)).unwrap_or_default();
    row(
        ui,
        "Custom M3U / M3U8",
        "Add any M3U playlist URL or local .m3u file.",
        |ui| {
            ui.add(
                egui::TextEdit::singleline(&mut loc)
                    .hint_text("https://... or /path/to/list.m3u")
                    .desired_width(240.0),
            );
            if theme::Btn::new("Browse…", theme::Kind::Secondary)
                .size(theme::Size::Small)
                .show(ui)
                .clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("Playlists", &["m3u", "m3u8"])
                    .pick_file()
            {
                loc = path.display().to_string();
            }
            let trimmed = loc.trim().to_owned();
            if theme::Btn::new("Add", theme::Kind::Secondary)
                .enabled(!trimmed.is_empty())
                .show(ui)
                .clicked()
            {
                draft.iptv_sources.push(IptvSource::M3u {
                    name: String::new(),
                    location: trimmed,
                });
                loc.clear();
            }
        },
    );
    ui.data_mut(|d| d.insert_temp(m3u_id, loc));

    let mut remove_idx = None;
    for (idx, source) in draft.iptv_sources.iter().enumerate() {
        if matches!(source, IptvSource::IptvOrg) {
            continue;
        }
        divider(ui);
        row(ui, source.label(), "M3U playlist", |ui| {
            if ui
                .button(icons::with_label(Icon::Trash2, "Remove"))
                .clicked()
            {
                remove_idx = Some(idx);
            }
        });
    }
    if let Some(idx) = remove_idx {
        draft.iptv_sources.remove(idx);
    }

    divider(ui);
    row(
        ui,
        "Include NSFW channels",
        "Show adult channels from iptv-org (off by default).",
        |ui| {
            theme::switch(ui, &mut draft.iptv_show_nsfw);
        },
    );
    divider(ui);
    row(
        ui,
        "Catalog",
        &format!(
            "{} channels loaded{}",
            snap.tv.channels.len(),
            if snap.tv.loading {
                " (refreshing…)"
            } else {
                ""
            }
        ),
        |ui| {
            if theme::Btn::new(
                &icons::with_label(Icon::RefreshCw, "Refresh now"),
                theme::Kind::Secondary,
            )
            .enabled(!snap.tv.loading && !draft.iptv_sources.is_empty())
            .show(ui)
            .clicked()
            {
                actions.push(Action::Send(torrent::controller::Command::LoadIptv {
                    refresh: true,
                }));
            }
        },
    );
}

fn section(ui: &mut Ui, width: f32, icon: Icon, title: &str, add: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.label(icons::sized(icon, 15.0).color(ACCENT));
        ui.label(
            RichText::new(title)
                .size(15.0)
                .strong()
                .color(theme::text()),
        );
    });
    ui.add_space(8.0);
    egui::Frame::new()
        .fill(theme::sidebar_bg())
        .corner_radius(12)
        .stroke(egui::Stroke::new(1.0, theme::border()))
        .inner_margin(egui::Margin::symmetric(20, 6))
        .show(ui, |ui| {
            ui.set_width(width - 40.0);
            add(ui);
        });
    ui.add_space(24.0);
}

/// Title and explanation on the left, the control right-aligned.
fn row(ui: &mut Ui, title: &str, description: &str, control: impl FnOnce(&mut Ui)) {
    let width = ui.available_width();
    let text_width = (width * 0.55).max(220.0);
    ui.allocate_ui_with_layout(
        vec2(width, 0.0),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.allocate_ui_with_layout(vec2(text_width, 0.0), Layout::top_down(Align::Min), |ui| {
                ui.add_space(12.0);
                ui.label(
                    RichText::new(title)
                        .size(14.0)
                        .strong()
                        .color(theme::text()),
                );
                ui.add(
                    egui::Label::new(RichText::new(description).size(12.5).color(theme::muted()))
                        .wrap(),
                );
                ui.add_space(12.0);
            });
            ui.with_layout(Layout::right_to_left(Align::Center), control);
        },
    );
}

/// Title and explanation, then the controls on their own full-width line: for
/// rows with more controls than fit beside the text.
fn stacked_row(ui: &mut Ui, title: &str, description: &str, controls: impl FnOnce(&mut Ui)) {
    ui.add_space(12.0);
    ui.label(
        RichText::new(title)
            .size(14.0)
            .strong()
            .color(theme::text()),
    );
    ui.add(egui::Label::new(RichText::new(description).size(12.5).color(theme::muted())).wrap());
    ui.add_space(10.0);
    ui.horizontal_wrapped(controls);
    ui.add_space(12.0);
}

fn divider(ui: &Ui) {
    let rect = ui.max_rect();
    let y = ui.cursor().top();
    ui.painter()
        .hline(rect.x_range(), y, egui::Stroke::new(1.0, theme::border()));
}

/// − value + with the value in the middle.
pub(super) fn stepper(ui: &mut Ui, value: &mut usize, min: usize, max: usize) {
    let enabled = ui.is_enabled();
    egui::Frame::new()
        .fill(theme::wash(8))
        .corner_radius(10)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let size = vec2(152.0, 34.0);
            ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
                if step_button(ui, Icon::Minus, *value > min).clicked() {
                    *value = value.saturating_sub(1).max(min);
                }
                let (rect, _) = ui.allocate_exact_size(vec2(84.0, 34.0), Sense::hover());
                let text = match *value {
                    1 => "1 episode".to_owned(),
                    n => format!("{n} episodes"),
                };
                let color = if enabled {
                    theme::text()
                } else {
                    theme::muted()
                };
                ui.painter().text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    text,
                    FontId::proportional(13.5),
                    color,
                );
                if step_button(ui, Icon::Plus, *value < max).clicked() {
                    *value = (*value + 1).min(max);
                }
            });
        });
}

fn step_button(ui: &mut Ui, icon: Icon, enabled: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(
        vec2(34.0, 34.0),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    let active = enabled && ui.is_enabled();
    if active && response.hovered() {
        ui.painter().rect_filled(rect, 10, theme::wash(14));
    }
    let color = if active {
        theme::text()
    } else {
        theme::wash(60)
    };
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        icons::icon(icon),
        FontId::proportional(15.0),
        color,
    );
    response
}

/// A dark rounded text field.
fn field(ui: &mut Ui, text: &mut String, hint: &str, secret: bool) {
    // A fixed box: inside the row's centred layout the frame would otherwise
    // stretch to the height of the text beside it.
    let size = vec2(246.0, 38.0);
    ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
        field_box(ui, text, hint, secret);
    });
}

/// A label and its field side by side, centred on one line; the pair wraps
/// as one piece, so a label never sits on a different line from its box.
fn labeled_field(ui: &mut Ui, label: &str, text: &mut String, hint: &str) {
    let label =
        ui.painter()
            .layout_no_wrap(label.to_owned(), FontId::proportional(13.0), theme::muted());
    let size = vec2(label.size().x + 10.0 + 246.0, 38.0);
    ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        ui.label(RichText::new(label.text()).size(13.0).color(theme::muted()));
        field_box(ui, text, hint, false);
    });
}

fn field_box(ui: &mut Ui, text: &mut String, hint: &str, secret: bool) {
    egui::Frame::new()
        .fill(theme::surface())
        .corner_radius(8)
        .stroke(egui::Stroke::new(1.0, theme::border()))
        .inner_margin(egui::Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.add(
                TextEdit::singleline(text)
                    .hint_text(hint)
                    .password(secret)
                    .frame(egui::Frame::NONE)
                    .align(egui::Align2::LEFT_CENTER)
                    .desired_width(220.0),
            );
        });
}

/// An API key row: a status chip, the key field and a link to get one.
/// Folders of the viewer's own videos: what each holds, and adding more.
fn media_servers(ui: &mut Ui, draft: &Settings, snap: &Snapshot, actions: &mut Vec<Action>) {
    use torrent::mediaserver::ServerKind;

    let kind_id = egui::Id::NULL.with("ms-kind");
    let url_id = egui::Id::NULL.with("ms-url");
    let user_id = egui::Id::NULL.with("ms-user");
    let pass_id = egui::Id::NULL.with("ms-pass");

    let mut kind = ui.data_mut(|d| d.get_temp::<ServerKind>(kind_id).unwrap_or_default());
    let mut url = ui.data_mut(|d| d.get_temp::<String>(url_id).unwrap_or_default());
    let mut username = ui.data_mut(|d| d.get_temp::<String>(user_id).unwrap_or_default());
    let mut password = ui.data_mut(|d| d.get_temp::<String>(pass_id).unwrap_or_default());

    row(
        ui,
        "Media servers",
        "Connect a Jellyfin, Emby, or Plex server to browse and direct-play its library alongside your own files.",
        |ui| {
            if !draft.servers.is_empty()
                && theme::Btn::new(
                    &icons::with_label(Icon::RefreshCw, "Sync now"),
                    theme::Kind::Secondary,
                )
                .size(theme::Size::Small)
                .enabled(!snap.servers_busy)
                .show(ui)
                .clicked()
            {
                actions.push(Action::Send(Command::SyncMediaServers));
            }
        },
    );
    for server in &draft.servers {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(icons::with_label(Icon::ServerCog, &server.name))
                    .size(13.0)
                    .color(theme::text()),
            );
            ui.label(RichText::new(&server.url).size(12.0).color(theme::muted()));
            if step_button(ui, Icon::X, true).clicked() {
                actions.push(Action::Send(Command::RemoveMediaServer(server.id.clone())));
            }
        });
    }
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        egui::ComboBox::from_id_salt("ms-kind-combo")
            .selected_text(kind.name())
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut kind, ServerKind::Jellyfin, ServerKind::Jellyfin.name());
                ui.selectable_value(&mut kind, ServerKind::Emby, ServerKind::Emby.name());
                ui.selectable_value(&mut kind, ServerKind::Plex, ServerKind::Plex.name());
            });
        sized_field(ui, &mut url, "https://media.example.com", false, 210.0);
        let user_hint = if kind == ServerKind::Plex {
            "Server name (optional)"
        } else {
            "Username"
        };
        let pass_hint = if kind == ServerKind::Plex {
            "X-Plex-Token"
        } else {
            "Password"
        };
        sized_field(ui, &mut username, user_hint, false, 120.0);
        sized_field(ui, &mut password, pass_hint, true, 120.0);
        let ready = !snap.servers_busy
            && !url.trim().is_empty()
            && (kind == ServerKind::Plex || !username.trim().is_empty())
            && !password.trim().is_empty();
        if theme::Btn::new("Connect", theme::Kind::Primary)
            .size(theme::Size::Small)
            .enabled(ready)
            .show(ui)
            .clicked()
        {
            actions.push(Action::Send(Command::AddMediaServer {
                kind,
                url: url.trim().to_owned(),
                username: username.trim().to_owned(),
                password: std::mem::take(&mut password),
            }));
        }
        if kind == ServerKind::Plex {
            if let Some((code, auth_url)) = &snap.plex_pin {
                ui.label(
                    RichText::new(format!("PIN: {code}"))
                        .size(13.0)
                        .strong()
                        .color(ACCENT),
                );
                ui.hyperlink_to("Sign in at plex.tv", auth_url);
                if theme::Btn::new("Check", theme::Kind::Secondary)
                    .size(theme::Size::Small)
                    .enabled(!snap.servers_busy)
                    .show(ui)
                    .clicked()
                {
                    actions.push(Action::Send(Command::PollPlexAuth));
                }
            } else if theme::Btn::new("Sign in with Plex", theme::Kind::Secondary)
                .size(theme::Size::Small)
                .enabled(!snap.servers_busy)
                .show(ui)
                .clicked()
            {
                actions.push(Action::Send(Command::StartPlexAuth));
            }
        }
        if snap.servers_busy {
            ui.spinner();
        }
    });
    if let Some(msg) = &snap.servers_message {
        ui.add_space(4.0);
        let color = if msg.starts_with("Media server error") {
            theme::error()
        } else {
            theme::good()
        };
        ui.label(RichText::new(msg).size(12.5).color(color));
    }

    ui.data_mut(|d| {
        d.insert_temp(kind_id, kind);
        d.insert_temp(url_id, url);
        d.insert_temp(user_id, username);
        d.insert_temp(pass_id, password);
    });
    ui.add_space(10.0);
    row(
        ui,
        "WebDAV / network shares",
        "SMB or NFS shares mounted by your OS already work as local folders above. Add a WebDAV URL below to stream directly over HTTPS.",
        |_| {},
    );
    let wd_url_id = egui::Id::NULL.with("wd-url");
    let wd_user_id = egui::Id::NULL.with("wd-user");
    let wd_pass_id = egui::Id::NULL.with("wd-pass");
    let mut wd_url = ui.data_mut(|d| d.get_temp::<String>(wd_url_id).unwrap_or_default());
    let mut wd_user = ui.data_mut(|d| d.get_temp::<String>(wd_user_id).unwrap_or_default());
    let mut wd_pass = ui.data_mut(|d| d.get_temp::<String>(wd_pass_id).unwrap_or_default());
    for share in &draft.webdav_shares {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(icons::with_label(Icon::FolderOpen, &share.name))
                    .size(13.0)
                    .color(theme::text()),
            );
            ui.label(RichText::new(&share.url).size(12.0).color(theme::muted()));
            if step_button(ui, Icon::X, true).clicked() {
                actions.push(Action::Send(Command::RemoveWebDavShare(share.id.clone())));
            }
        });
    }
    ui.horizontal_wrapped(|ui| {
        sized_field(ui, &mut wd_url, "https://nas.local/media", false, 220.0);
        sized_field(ui, &mut wd_user, "Username (optional)", false, 130.0);
        sized_field(ui, &mut wd_pass, "Password", true, 120.0);
        if theme::Btn::new("Add WebDAV", theme::Kind::Secondary)
            .size(theme::Size::Small)
            .enabled(!snap.servers_busy && !wd_url.trim().is_empty())
            .show(ui)
            .clicked()
        {
            actions.push(Action::Send(Command::AddWebDavShare {
                name: String::new(),
                url: wd_url.trim().to_owned(),
                username: wd_user.trim().to_owned(),
                password: std::mem::take(&mut wd_pass),
            }));
            wd_url.clear();
        }
    });
    ui.data_mut(|d| {
        d.insert_temp(wd_url_id, wd_url);
        d.insert_temp(wd_user_id, wd_user);
        d.insert_temp(wd_pass_id, wd_pass);
    });
    ui.add_space(10.0);
}

fn schedule_and_seeding(ui: &mut Ui, draft: &mut Settings) {
    use torrent::library::{DownloadSchedule, SeedingPolicy};

    row(
        ui,
        "Download schedule",
        "Only download ahead in the background during these local hours (supports overnight windows like 23:00 -> 06:00).",
        |ui| {
            let mut scheduled = draft.download_schedule.is_some();
            if theme::switch(ui, &mut scheduled) {
                draft.download_schedule = scheduled.then_some(DownloadSchedule {
                    start_hour: 23,
                    end_hour: 6,
                });
            }
            if let Some(sched) = &mut draft.download_schedule {
                ui.label(RichText::new("From").size(13.0).color(theme::muted()));
                hour_combo(ui, "sched-start", &mut sched.start_hour);
                ui.label(RichText::new("to").size(13.0).color(theme::muted()));
                hour_combo(ui, "sched-end", &mut sched.end_hour);
            }
        },
    );
    divider(ui);
    row(
        ui,
        "Pause on metered connections",
        "Hold background downloads when the OS reports a metered Wi-Fi or cellular link.",
        |ui| {
            theme::switch(ui, &mut draft.pause_on_metered);
        },
    );
    divider(ui);
    stacked_row(
        ui,
        "Seeding policy",
        "Automatically pause seeding finished torrents after reaching a share ratio or time limit.",
        |ui| {
            ui.horizontal_wrapped(|ui| {
                if theme::pill(
                    ui,
                    "Off",
                    matches!(draft.seeding_policy, SeedingPolicy::Off),
                )
                .clicked()
                {
                    draft.seeding_policy = SeedingPolicy::Off;
                }
                if theme::pill(
                    ui,
                    "Until ratio",
                    matches!(draft.seeding_policy, SeedingPolicy::UntilRatio(_)),
                )
                .clicked()
                    && !matches!(draft.seeding_policy, SeedingPolicy::UntilRatio(_))
                {
                    draft.seeding_policy = SeedingPolicy::UntilRatio(1.0);
                }
                if theme::pill(
                    ui,
                    "For hours",
                    matches!(draft.seeding_policy, SeedingPolicy::ForHours(_)),
                )
                .clicked()
                    && !matches!(draft.seeding_policy, SeedingPolicy::ForHours(_))
                {
                    draft.seeding_policy = SeedingPolicy::ForHours(24);
                }
                match &mut draft.seeding_policy {
                    SeedingPolicy::Off => {}
                    SeedingPolicy::UntilRatio(ratio) => {
                        ui.add(
                            egui::DragValue::new(ratio)
                                .range(0.1..=10.0)
                                .speed(0.1)
                                .max_decimals(1)
                                .suffix("x"),
                        );
                    }
                    SeedingPolicy::ForHours(hours) => {
                        ui.add(
                            egui::DragValue::new(hours)
                                .range(1..=720)
                                .speed(1.0)
                                .suffix(" h"),
                        );
                    }
                }
            });
        },
    );
}

fn hour_combo(ui: &mut Ui, id_salt: &str, hour: &mut u8) {
    let label = format!("{:02}:00", *hour % 24);
    egui::ComboBox::from_id_salt(id_salt)
        .selected_text(label)
        .width(78.0)
        .show_ui(ui, |ui| {
            for h in 0_u8..24 {
                if ui
                    .selectable_label(*hour == h, format!("{h:02}:00"))
                    .clicked()
                {
                    *hour = h;
                }
            }
        });
}

fn vpn_guard(ui: &mut Ui, draft: &mut Settings, snap: &Snapshot, actions: &mut Vec<Action>) {
    row(
        ui,
        "Only download over",
        "Pause all torrent downloads automatically if this VPN interface goes down.",
        |ui| {
            let selected_label = draft
                .vpn_interface
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or("Any interface (off)");
            egui::ComboBox::from_id_salt("vpn-interface-select")
                .selected_text(selected_label)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(draft.vpn_interface.is_none(), "Any interface (off)")
                        .clicked()
                    {
                        draft.vpn_interface = None;
                    }
                    for iface in &snap.vpn_interfaces {
                        let tag = match (iface.is_vpn, iface.up) {
                            (true, true) => " (VPN, up)",
                            (true, false) => " (VPN, down)",
                            (false, true) => " (up)",
                            (false, false) => " (down)",
                        };
                        let label = format!("{}{tag}", iface.name);
                        let is_selected = draft.vpn_interface.as_deref() == Some(&iface.name);
                        if ui.selectable_label(is_selected, label).clicked() {
                            draft.vpn_interface = Some(iface.name.clone());
                        }
                    }
                });
            if theme::Btn::new(
                &icons::with_label(Icon::RefreshCw, "Refresh"),
                theme::Kind::Secondary,
            )
            .size(theme::Size::Small)
            .show(ui)
            .clicked()
            {
                actions.push(Action::RefreshNetworkInterfaces);
            }
        },
    );
    divider(ui);
    row(
        ui,
        "SOCKS5 proxy",
        "Optional socks5h:// proxy for torrent peers & trackers (no admin rights needed). Restart Sajilo after changing.",
        |ui| {
            ui.with_layout(Layout::top_down(Align::Max), |ui| {
                let has_auth = draft.socks5_proxy.contains('@');
                ui.add_sized(
                    [260.0, 28.0],
                    egui::TextEdit::singleline(&mut draft.socks5_proxy)
                        .hint_text("socks5h://127.0.0.1:1080")
                        .password(has_auth),
                );
                if let Err(err) = torrent::vpn::validate_socks5_url(&draft.socks5_proxy) {
                    ui.label(RichText::new(err).size(11.5).color(theme::error()));
                }
            });
        },
    );
    divider(ui);
    row(
        ui,
        "Public trackers",
        "Also ask well-known public trackers for peers, so streams start sooner. Private torrents are left alone. Restart Sajilo after changing.",
        |ui| {
            theme::switch(ui, &mut draft.public_trackers);
        },
    );
    divider(ui);
    vpn_ip_leak_row(ui, snap, actions);
}

fn vpn_ip_leak_row(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    use torrent::vpn::IpCheckStatus;
    row(
        ui,
        "Check for IP leak",
        "Opt-in check: asks api.ipify.org for your visible public IP (and your SOCKS5 proxy IP if set).",
        |ui| {
            ui.with_layout(Layout::top_down(Align::Max), |ui| {
                let busy = matches!(snap.ip_check, IpCheckStatus::Checking);
                if theme::Btn::new(
                    &icons::with_label(
                        Icon::Shield,
                        if busy {
                            "Checking..."
                        } else {
                            "Check for IP leak"
                        },
                    ),
                    theme::Kind::Secondary,
                )
                .size(theme::Size::Small)
                .enabled(!busy)
                .show(ui)
                .clicked()
                {
                    actions.push(Action::CheckIpLeak);
                }
                match &snap.ip_check {
                    IpCheckStatus::Idle | IpCheckStatus::Checking => {}
                    IpCheckStatus::Done(res) => {
                        let summary = match (&res.direct_ip, &res.proxy_ip) {
                            (Some(d), Some(p)) => format!("Direct IP: {d}  |  SOCKS5 IP: {p}"),
                            (Some(d), None) => format!("Visible public IP: {d}"),
                            (None, Some(p)) => format!("SOCKS5 proxy IP: {p}"),
                            (None, None) => "No IP returned".to_owned(),
                        };
                        ui.label(RichText::new(summary).size(12.0).color(theme::good()));
                    }
                    IpCheckStatus::Error(err) => {
                        ui.label(RichText::new(err).size(12.0).color(theme::error()));
                    }
                }
            });
        },
    );
}

fn folders(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    use torrent::local::{Folder, FolderKind};
    row(
        ui,
        "Your folders",
        "Videos on this computer, a drive or a mounted network share (SMB, NFS) show up in your library with posters, like everything else. Sajilo never changes or deletes them.",
        |ui| {
            let label = if snap.scanning {
                "Looking…"
            } else {
                "Scan now"
            };
            let scan = theme::Btn::new(label, theme::Kind::Secondary)
                .size(theme::Size::Small)
                .show(ui);
            if scan.clicked() && !snap.scanning {
                actions.push(Action::Send(Command::ScanFolders));
            }
        },
    );
    for folder in &snap.folders {
        let name = folder.path.file_name().map_or_else(
            || folder.path.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        let detail = if folder.connected {
            format!(
                "{} · {} videos in {} titles · {}",
                folder.kind.name(),
                folder.videos,
                folder.titles,
                folder.path.display()
            )
        } else {
            format!(
                "Not connected: its titles stay until it is back · {}",
                folder.path.display()
            )
        };
        row(ui, &name, &detail, |ui| {
            let remove = theme::Btn::new("Remove", theme::Kind::Quiet)
                .size(theme::Size::Small)
                .show(ui)
                .on_hover_text("Its videos leave the library; the files stay where they are");
            if remove.clicked() {
                actions.push(Action::Send(Command::RemoveFolder(folder.path.clone())));
            }
        });
    }
    let kind_id = egui::Id::NULL.with("new-folder-kind");
    let mut kind: FolderKind = ui.data(|d| d.get_temp(kind_id)).unwrap_or_default();
    ui.horizontal(|ui| {
        ui.label(RichText::new("Holds").size(12.5).color(theme::muted()));
        egui::ComboBox::from_id_salt("new-folder-kind")
            .selected_text(kind.name())
            .show_ui(ui, |ui| {
                for option in [FolderKind::Mixed, FolderKind::Series, FolderKind::Films] {
                    ui.selectable_value(&mut kind, option, option.name());
                }
            });
        let add = theme::Btn::new(
            &icons::with_label(Icon::FolderOpen, "Add a folder…"),
            theme::Kind::Secondary,
        )
        .size(theme::Size::Small)
        .show(ui);
        if add.clicked()
            && let Some(path) = rfd::FileDialog::new().pick_folder()
        {
            actions.push(Action::Send(Command::AddFolder(Folder { path, kind })));
        }
    });
    ui.data_mut(|d| d.insert_temp(kind_id, kind));
    ui.add_space(12.0);
}

/// The debrid service: which one, its token, and whether the token works.
fn trackers_ui(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    let cid_id = egui::Id::NULL.with("trakt-cid");
    let csec_id = egui::Id::NULL.with("trakt-csec");
    let scid_id = egui::Id::NULL.with("simkl-cid");
    let mut trakt_cid = ui.data_mut(|d| d.get_temp::<String>(cid_id).unwrap_or_default());
    let mut trakt_sec = ui.data_mut(|d| d.get_temp::<String>(csec_id).unwrap_or_default());
    let mut simkl_cid = ui.data_mut(|d| d.get_temp::<String>(scid_id).unwrap_or_default());

    row(
        ui,
        "Trackers (Trakt & Simkl)",
        "Two-way watch history, resume points, and watchlist sync. Never active in private sessions or kids profiles.",
        |ui| {
            if (snap.trackers.trakt_connected || snap.trackers.simkl_connected)
                && theme::Btn::new(
                    &icons::with_label(Icon::RefreshCw, "Sync now"),
                    theme::Kind::Secondary,
                )
                .size(theme::Size::Small)
                .enabled(!snap.trackers.busy)
                .show(ui)
                .clicked()
            {
                actions.push(Action::Send(Command::SyncTrackers));
            }
        },
    );

    // Trakt
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("Trakt:").size(13.0).strong());
        if snap.trackers.trakt_connected {
            chip(ui, "Connected", theme::good());
            if theme::Btn::new("Disconnect", theme::Kind::Secondary)
                .size(theme::Size::Small)
                .show(ui)
                .clicked()
            {
                actions.push(Action::Send(Command::DisconnectTrakt));
            }
        } else if let Some((code, url)) = &snap.trackers.trakt_code {
            ui.label(
                RichText::new(format!("Code: {code}"))
                    .size(13.5)
                    .strong()
                    .color(ACCENT),
            );
            ui.hyperlink_to("Open Trakt", url);
            if theme::Btn::new("I entered the code", theme::Kind::Primary)
                .size(theme::Size::Small)
                .enabled(!snap.trackers.busy)
                .show(ui)
                .clicked()
            {
                actions.push(Action::Send(Command::PollTraktAuth));
            }
        } else {
            sized_field(
                ui,
                &mut trakt_cid,
                "Trakt Client ID (optional)",
                false,
                180.0,
            );
            sized_field(ui, &mut trakt_sec, "Client Secret (optional)", true, 160.0);
            if theme::Btn::new("Connect Trakt", theme::Kind::Secondary)
                .size(theme::Size::Small)
                .enabled(!snap.trackers.busy)
                .show(ui)
                .clicked()
            {
                actions.push(Action::Send(Command::StartTraktAuth {
                    client_id: trakt_cid.clone(),
                    client_secret: trakt_sec.clone(),
                }));
            }
        }
    });
    if let Some((code, url)) = &snap.trackers.trakt_code {
        paint_qr_code(ui, &format!("{url}?code={code}"));
    }

    ui.add_space(6.0);
    // Simkl
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("Simkl:").size(13.0).strong());
        if snap.trackers.simkl_connected {
            chip(ui, "Connected", theme::good());
            if theme::Btn::new("Disconnect", theme::Kind::Secondary)
                .size(theme::Size::Small)
                .show(ui)
                .clicked()
            {
                actions.push(Action::Send(Command::DisconnectSimkl));
            }
        } else if let Some((code, url)) = &snap.trackers.simkl_code {
            ui.label(
                RichText::new(format!("PIN: {code}"))
                    .size(13.5)
                    .strong()
                    .color(ACCENT),
            );
            ui.hyperlink_to("Open Simkl", url);
            if theme::Btn::new("I entered the PIN", theme::Kind::Primary)
                .size(theme::Size::Small)
                .enabled(!snap.trackers.busy)
                .show(ui)
                .clicked()
            {
                actions.push(Action::Send(Command::PollSimklAuth));
            }
        } else {
            sized_field(
                ui,
                &mut simkl_cid,
                "Simkl Client ID (optional)",
                false,
                190.0,
            );
            if theme::Btn::new("Connect Simkl", theme::Kind::Secondary)
                .size(theme::Size::Small)
                .enabled(!snap.trackers.busy)
                .show(ui)
                .clicked()
            {
                actions.push(Action::Send(Command::StartSimklAuth {
                    client_id: simkl_cid.clone(),
                }));
            }
        }
    });

    if let Some(status) = &snap.trackers.status {
        ui.add_space(4.0);
        ui.label(RichText::new(status).size(12.0).color(theme::muted()));
    }

    ui.data_mut(|d| {
        d.insert_temp(cid_id, trakt_cid);
        d.insert_temp(csec_id, trakt_sec);
        d.insert_temp(scid_id, simkl_cid);
    });
    ui.add_space(10.0);
}

/// `AniList` and `MyAnimeList`: sign in, and finished anime episodes move the
/// viewer's lists forward.
fn anime_ui(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    let anime = &snap.anime;
    let ids = [
        egui::Id::NULL.with("anilist-cid"),
        egui::Id::NULL.with("anilist-paste"),
        egui::Id::NULL.with("mal-cid"),
        egui::Id::NULL.with("mal-paste"),
    ];
    let mut text: Vec<String> = ids
        .iter()
        .map(|id| ui.data_mut(|d| d.get_temp::<String>(*id).unwrap_or_default()))
        .collect();
    row(
        ui,
        "Anime lists (AniList & MyAnimeList)",
        "Finished anime episodes move your list forward. Never in private sessions or kids profiles.",
        |_| {},
    );
    let services = [
        (
            "AniList",
            anime.anilist_connected,
            anime.anilist_url.as_deref(),
            "Paste the token",
        ),
        (
            "MyAnimeList",
            anime.mal_connected,
            anime.mal_url.as_deref(),
            "Paste the address you were sent to",
        ),
    ];
    for (index, (name, connected, url, paste_hint)) in services.into_iter().enumerate() {
        let is_anilist = index == 0;
        let (cid, rest) = text.split_at_mut(2 * index + 1);
        let cid = &mut cid[2 * index];
        let paste = &mut rest[0];
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(format!("{name}:")).size(13.0).strong());
            if connected {
                chip(ui, "Connected", theme::good());
                if theme::Btn::new("Disconnect", theme::Kind::Secondary)
                    .size(theme::Size::Small)
                    .show(ui)
                    .clicked()
                {
                    actions.push(Action::Send(if is_anilist {
                        Command::DisconnectAniList
                    } else {
                        Command::DisconnectMal
                    }));
                }
            } else if let Some(url) = url {
                ui.hyperlink_to(format!("Open {name}"), url);
                sized_field(ui, paste, paste_hint, true, 220.0);
                if theme::Btn::new("Finish", theme::Kind::Primary)
                    .size(theme::Size::Small)
                    .enabled(!anime.busy && !paste.trim().is_empty())
                    .show(ui)
                    .clicked()
                {
                    let pasted = std::mem::take(paste);
                    actions.push(Action::Send(if is_anilist {
                        Command::FinishAniListAuth { pasted }
                    } else {
                        Command::FinishMalAuth { pasted }
                    }));
                }
            } else {
                sized_field(ui, cid, "Client ID (optional)", false, 170.0);
                if theme::Btn::new(&format!("Connect {name}"), theme::Kind::Secondary)
                    .size(theme::Size::Small)
                    .enabled(!anime.busy)
                    .show(ui)
                    .clicked()
                {
                    let client_id = cid.clone();
                    actions.push(Action::Send(if is_anilist {
                        Command::StartAniListAuth { client_id }
                    } else {
                        Command::StartMalAuth { client_id }
                    }));
                }
            }
        });
        ui.add_space(4.0);
    }
    if let Some(status) = &anime.status {
        ui.label(RichText::new(status).size(12.0).color(theme::muted()));
    }
    ui.data_mut(|d| {
        for (id, value) in ids.into_iter().zip(text) {
            d.insert_temp(id, value);
        }
    });
    ui.add_space(10.0);
}

/// Subtitles from speech (`E5`): the model, downloaded only on a click, and the
/// viewer's own translation service.
fn speech_ui(ui: &mut Ui, draft: &mut Settings, snap: &Snapshot, actions: &mut Vec<Action>) {
    use torrent::transcribe::TranslatorKind;
    let whisper = &snap.whisper;
    row(
        ui,
        "Subtitles from speech",
        "Make subtitles on this computer from what is said, or straight into English. \
         Needs a speech model, downloaded only when you click.",
        |_| {},
    );
    if !whisper.available {
        hint(ui, "This build doesn't include speech-to-text.");
        return;
    }
    for model in &whisper.models {
        ui.horizontal_wrapped(|ui| {
            if theme::pill(ui, model.label, draft.whisper_model == model.model).clicked() {
                draft.whisper_model = model.model;
            }
            let size = theme::format_bytes(model.size);
            match whisper.downloading {
                Some((m, done)) if m == model.model => {
                    ui.label(
                        RichText::new(format!("Downloading {:.0}% of {size}", done * 100.0))
                            .size(12.0)
                            .color(theme::muted()),
                    );
                }
                _ if model.downloaded => {
                    chip(ui, "Downloaded", theme::good());
                    if theme::Btn::new("Delete", theme::Kind::Secondary)
                        .size(theme::Size::Small)
                        .show(ui)
                        .clicked()
                    {
                        actions.push(Action::Send(Command::DeleteWhisperModel(model.model)));
                    }
                }
                _ => {
                    if theme::Btn::new(&format!("Download ({size})"), theme::Kind::Secondary)
                        .size(theme::Size::Small)
                        .enabled(whisper.downloading.is_none())
                        .show(ui)
                        .clicked()
                    {
                        actions.push(Action::Send(Command::DownloadWhisperModel(model.model)));
                    }
                }
            }
        });
        ui.add_space(4.0);
    }
    if let Some(status) = &whisper.status {
        hint(ui, status);
    }
    divider(ui);
    let t = &mut draft.translator;
    stacked_row(
        ui,
        "Translate subtitles",
        "Into other languages through a service you run or pay for: your own LibreTranslate \
         server (hosted ones need a paid key) or a local Ollama.",
        |ui| {
            for (kind, label) in [
                (TranslatorKind::Off, "Off"),
                (TranslatorKind::LibreTranslate, "LibreTranslate"),
                (TranslatorKind::Ollama, "Ollama"),
            ] {
                if theme::pill(ui, label, t.kind == kind).clicked() {
                    t.kind = kind;
                    if t.url.trim().is_empty() {
                        match kind {
                            TranslatorKind::LibreTranslate => "http://localhost:5000",
                            TranslatorKind::Ollama => "http://localhost:11434",
                            TranslatorKind::Off => "",
                        }
                        .clone_into(&mut t.url);
                    }
                }
            }
        },
    );
    if t.kind != TranslatorKind::Off {
        ui.horizontal_wrapped(|ui| {
            sized_field(ui, &mut t.url, "Address", false, 220.0);
            sized_field(ui, &mut t.target, "Language (e.g. es)", false, 120.0);
            match t.kind {
                TranslatorKind::LibreTranslate => {
                    sized_field(ui, &mut t.api_key, "API key (if needed)", true, 180.0);
                }
                TranslatorKind::Ollama => {
                    sized_field(ui, &mut t.model, "Model (e.g. llama3.1)", false, 160.0);
                }
                TranslatorKind::Off => {}
            }
        });
        ui.add_space(8.0);
    }
}

fn paint_qr_code(ui: &mut Ui, data: &str) {
    let Ok(code) = qrcode::QrCode::new(data.as_bytes()) else {
        return;
    };
    let width = code.width();
    let module = 3.0_f32;
    let pad = 6.0_f32;
    let total = (width as f32).mul_add(module, pad * 2.0);
    let (rect, _) = ui.allocate_exact_size(vec2(total, total), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, 6.0, Color32::WHITE);
    for y in 0..width {
        for x in 0..width {
            if code[(x, y)] == qrcode::Color::Dark {
                let min = pos2(
                    (x as f32).mul_add(module, rect.left() + pad),
                    (y as f32).mul_add(module, rect.top() + pad),
                );
                painter.rect_filled(
                    egui::Rect::from_min_size(min, vec2(module, module)),
                    0.0,
                    Color32::BLACK,
                );
            }
        }
    }
}

fn debrid(ui: &mut Ui, draft: &mut Settings, snap: &Snapshot) {
    use torrent::debrid::Service;
    row(
        ui,
        "Debrid",
        "With a Real-Debrid, AllDebrid, Premiumize or TorBox account, releases the service already has start at once and seek instantly. Sajilo asks it alongside the torrent, and whichever is ready first plays.",
        |ui| {
            let name = draft.debrid_service.map_or("Off", Service::name);
            egui::ComboBox::from_id_salt("debrid-service")
                .selected_text(name)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut draft.debrid_service, None, "Off");
                    for service in Service::ALL {
                        ui.selectable_value(
                            &mut draft.debrid_service,
                            Some(service),
                            service.name(),
                        );
                    }
                });
        },
    );
    let Some(service) = draft.debrid_service else {
        ui.add_space(12.0);
        return;
    };
    row(
        ui,
        &format!("{} token", service.name()),
        "Kept on this computer. Releases Sajilo adds to your account are taken back out after half a day.",
        |ui| {
            field(ui, &mut draft.debrid_token, "Paste your API token", true);
            ui.add_space(4.0);
            let (text, color) = match snap.debrid_status.as_deref() {
                _ if draft.debrid_token.trim().is_empty() => ("Not set", theme::muted()),
                Some(status) if status.starts_with("Signed in as") || status == "Signed in" => {
                    (status, theme::good())
                }
                Some(status) if status.starts_with("Checking") => (status, theme::muted()),
                Some(_) => ("Not working", theme::warn()),
                None => ("Saved", theme::muted()),
            };
            chip(ui, text, color);
        },
    );
    if let Some(status) = snap.debrid_status.as_deref()
        && !status.starts_with("Signed in as")
        && status != "Signed in"
        && !status.starts_with("Checking")
        && !draft.debrid_token.trim().is_empty()
    {
        ui.label(RichText::new(status).size(12.0).color(theme::warn()));
    }
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("Where is my token?")
                .size(12.0)
                .color(theme::muted()),
        );
        ui.hyperlink_to(
            RichText::new(format!("Open {}", service.name())).size(12.0),
            service.token_page(),
        );
    });
    if !draft.debrid_token.trim().is_empty() {
        // Keep `debrid_accounts[0]` synced with the primary account, and allow adding
        // backup accounts for automatic failover.
        if draft.debrid_accounts.is_empty() {
            draft.debrid_accounts.push(torrent::library::DebridAccount {
                service,
                token: draft.debrid_token.clone(),
            });
        } else {
            draft.debrid_accounts[0].service = service;
            draft.debrid_accounts[0]
                .token
                .clone_from(&draft.debrid_token);
        }
        let mut remove_idx = None;
        for (idx, account) in draft.debrid_accounts.iter_mut().enumerate().skip(1) {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("Backup #{idx}"))
                        .size(12.5)
                        .color(theme::muted()),
                );
                egui::ComboBox::from_id_salt(("debrid-backup-svc", idx))
                    .selected_text(account.service.name())
                    .show_ui(ui, |ui| {
                        for svc in Service::ALL {
                            ui.selectable_value(&mut account.service, svc, svc.name());
                        }
                    });
                sized_field(ui, &mut account.token, "Backup API token", true, 220.0);
                if step_button(ui, Icon::X, true).clicked() {
                    remove_idx = Some(idx);
                }
            });
        }
        if let Some(idx) = remove_idx {
            draft.debrid_accounts.remove(idx);
        }
        ui.add_space(6.0);
        if theme::Btn::new(
            &icons::with_label(Icon::Plus, "Add backup debrid account"),
            theme::Kind::Secondary,
        )
        .size(theme::Size::Small)
        .show(ui)
        .clicked()
        {
            draft
                .debrid_accounts
                .push(torrent::library::DebridAccount::default());
        }
    }
    ui.add_space(12.0);
}

fn mdblist_lists_ui(ui: &mut Ui, lists: &mut Vec<torrent::mdblist::MdblistList>) {
    let id_key = egui::Id::NULL.with("mdblist-new-id");
    let name_key = egui::Id::NULL.with("mdblist-new-name");
    let mut new_id = ui.data_mut(|d| d.get_temp::<String>(id_key).unwrap_or_default());
    let mut new_name = ui.data_mut(|d| d.get_temp::<String>(name_key).unwrap_or_default());

    let mut remove = None;
    for (idx, list) in lists.iter().enumerate() {
        ui.horizontal(|ui| {
            ui.label(RichText::new(&list.name).size(12.5).color(theme::text()));
            ui.label(
                RichText::new(format!("(#{})", list.id))
                    .size(12.0)
                    .color(theme::muted()),
            );
            if step_button(ui, Icon::X, true).clicked() {
                remove = Some(idx);
            }
        });
    }
    if let Some(idx) = remove {
        lists.remove(idx);
    }
    ui.horizontal_wrapped(|ui| {
        sized_field(ui, &mut new_id, "List ID (e.g. 12345)", false, 150.0);
        sized_field(ui, &mut new_name, "Row title on Home", false, 180.0);
        if theme::Btn::new("Add list", theme::Kind::Secondary)
            .size(theme::Size::Small)
            .enabled(!new_id.trim().is_empty())
            .show(ui)
            .clicked()
        {
            let id = new_id.trim().to_owned();
            let name = if new_name.trim().is_empty() {
                format!("MDBList #{id}")
            } else {
                new_name.trim().to_owned()
            };
            lists.push(torrent::mdblist::MdblistList { id, name });
            new_id.clear();
            new_name.clear();
        }
    });
    ui.data_mut(|d| {
        d.insert_temp(id_key, new_id);
        d.insert_temp(name_key, new_name);
    });
}

fn key_row(ui: &mut Ui, title: &str, description: &str, key: &mut String, url: &str) {
    // A key this build already carries (TMDB in release builds) works with
    // the box left empty.
    let built_in = title == "TMDB" && torrent::metadata::tmdb_key("").is_some();
    let empty = key.trim().is_empty();
    row(ui, title, description, |ui| {
        field(
            ui,
            key,
            if built_in {
                "Optional: your own key"
            } else {
                "Paste your API key"
            },
            true,
        );
        ui.add_space(4.0);
        let (text, color) = match (empty, built_in) {
            (true, true) => ("Built in", theme::good()),
            (true, false) => ("Not set", theme::muted()),
            (false, _) => ("Key added", theme::good()),
        };
        chip(ui, text, color);
    });
    if built_in {
        ui.add_space(12.0);
        return;
    }
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("No key yet?")
                .size(12.0)
                .color(theme::muted()),
        );
        ui.hyperlink_to(RichText::new("Get a free one").size(12.0), url);
    });
    ui.add_space(12.0);
}

fn backup_and_sync_ui(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    let secrets_id = ui.make_persistent_id("backup_include_secrets");
    let mut include_secrets = ui.data_mut(|d| d.get_temp::<bool>(secrets_id).unwrap_or(false));

    row(
        ui,
        "Backup & Restore",
        "Export library, add-ons, and settings to a .sajilo-backup file, or merge one in.",
        |ui| {
            ui.checkbox(&mut include_secrets, "Include tokens & API keys");
            if theme::Btn::new("Export…", theme::Kind::Secondary)
                .size(theme::Size::Small)
                .show(ui)
                .clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .set_file_name("library.sajilo-backup")
                    .add_filter("Sajilo Backup", &["sajilo-backup", "json"])
                    .save_file()
            {
                actions.push(Action::Send(Command::ExportBackup {
                    path,
                    include_secrets,
                }));
            }
            if theme::Btn::new("Import…", theme::Kind::Secondary)
                .size(theme::Size::Small)
                .show(ui)
                .clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("Sajilo Backup", &["sajilo-backup", "json"])
                    .pick_file()
            {
                actions.push(Action::Send(Command::ImportBackup(path)));
            }
        },
    );
    ui.data_mut(|d| d.insert_temp(secrets_id, include_secrets));

    divider(ui);
    cloud_sync_row(ui, actions);
    divider(ui);
    lan_sync_row(ui, snap, actions);

    if let Some(status) = &snap.sync_status {
        ui.add_space(6.0);
        ui.label(RichText::new(status).size(12.5).color(theme::muted()));
    }
}

fn cloud_sync_row(ui: &mut Ui, actions: &mut Vec<Action>) {
    let pass_id = ui.make_persistent_id("cloud_sync_passphrase");
    let tok_id = ui.make_persistent_id("cloud_sync_gist_token");
    let gid_id = ui.make_persistent_id("cloud_sync_gist_id");
    let (mut passphrase, mut gist_token, mut gist_id) = ui.data_mut(|d| {
        (
            d.get_temp::<String>(pass_id).unwrap_or_default(),
            d.get_temp::<String>(tok_id).unwrap_or_default(),
            d.get_temp::<String>(gid_id).unwrap_or_default(),
        )
    });

    stacked_row(
        ui,
        "Encrypted Cloud Sync (GitHub Gist)",
        "Encrypts your backup client-side with ChaCha20-Poly1305 and stores it in your own secret GitHub Gist.",
        |ui| {
            ui.vertical(|ui| {
                ui.horizontal_wrapped(|ui| {
                    sized_field(ui, &mut passphrase, "Encryption passphrase", true, 160.0);
                    sized_field(
                        ui,
                        &mut gist_token,
                        "GitHub token (gist scope)",
                        true,
                        175.0,
                    );
                    sized_field(ui, &mut gist_id, "Gist ID (blank to create)", false, 165.0);
                });
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if theme::Btn::new("Push", theme::Kind::Primary)
                        .size(theme::Size::Small)
                        .show(ui)
                        .clicked()
                    {
                        actions.push(Action::Send(Command::CloudSyncPush {
                            passphrase: passphrase.clone(),
                            gist_token: gist_token.clone(),
                            gist_id: (!gist_id.trim().is_empty()).then(|| gist_id.clone()),
                        }));
                    }
                    if theme::Btn::new("Pull", theme::Kind::Secondary)
                        .size(theme::Size::Small)
                        .show(ui)
                        .clicked()
                    {
                        actions.push(Action::Send(Command::CloudSyncPull {
                            passphrase: passphrase.clone(),
                            gist_token: gist_token.clone(),
                            gist_id: gist_id.clone(),
                        }));
                    }
                });
            });
        },
    );

    ui.data_mut(|d| {
        d.insert_temp(pass_id, passphrase);
        d.insert_temp(tok_id, gist_token);
        d.insert_temp(gid_id, gist_id);
    });
}

fn lan_sync_row(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    let addr_id = ui.make_persistent_id("lan_sync_addr");
    let pin_id = ui.make_persistent_id("lan_sync_pin");
    let (mut addr, mut pin) = ui.data_mut(|d| {
        (
            d.get_temp::<String>(addr_id).unwrap_or_default(),
            d.get_temp::<String>(pin_id).unwrap_or_default(),
        )
    });

    stacked_row(
        ui,
        "LAN Device Sync (Wi-Fi)",
        "Share progress, watchlist, and follows directly with another Sajilo device on your local network.",
        |ui| {
            ui.vertical(|ui| {
                ui.horizontal_wrapped(|ui| {
                    if let Some((active_pin, port)) = &snap.lan_sync {
                        ui.label(
                            RichText::new(format!("Port {port}  ·  PIN {active_pin}"))
                                .size(13.0)
                                .strong()
                                .color(ACCENT),
                        );
                        if theme::Btn::new("Stop sharing", theme::Kind::Secondary)
                            .size(theme::Size::Small)
                            .show(ui)
                            .clicked()
                        {
                            actions.push(Action::Send(Command::StopLanSync));
                        }
                    } else if theme::Btn::new("Share on Wi-Fi", theme::Kind::Secondary)
                        .size(theme::Size::Small)
                        .show(ui)
                        .clicked()
                    {
                        actions.push(Action::Send(Command::StartLanSync));
                    }
                });
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    sized_field(ui, &mut addr, "Device host:port", false, 150.0);
                    sized_field(ui, &mut pin, "6-digit PIN", false, 95.0);
                    if theme::Btn::new("Receive", theme::Kind::Primary)
                        .size(theme::Size::Small)
                        .show(ui)
                        .clicked()
                    {
                        actions.push(Action::Send(Command::PairLanSync {
                            addr: addr.clone(),
                            pin: pin.clone(),
                        }));
                    }
                });
            });
        },
    );

    ui.data_mut(|d| {
        d.insert_temp(addr_id, addr);
        d.insert_temp(pin_id, pin);
    });
}

fn chip(ui: &mut Ui, text: &str, color: Color32) {
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), FontId::proportional(12.0), color);
    let (rect, _) = ui.allocate_exact_size(galley.size() + vec2(24.0, 10.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, 12, color.gamma_multiply(0.14));
    ui.painter()
        .circle_filled(pos2(rect.left() + 10.0, rect.center().y), 3.0, color);
    ui.painter().galley(
        pos2(rect.left() + 17.0, rect.center().y - galley.size().y / 2.0),
        galley,
        color,
    );
}

#[cfg(test)]
mod tests {
    use super::{ResolutionEdit, edit_resolutions};

    fn list(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn resolutions_move_and_switch() {
        let mut chosen = list(&["1080p", "720p", "480p"]);
        edit_resolutions(&mut chosen, ResolutionEdit::Up(2));
        assert_eq!(chosen, list(&["1080p", "480p", "720p"]));
        edit_resolutions(&mut chosen, ResolutionEdit::Down(0));
        assert_eq!(chosen, list(&["480p", "1080p", "720p"]));
        // The ends stay put.
        edit_resolutions(&mut chosen, ResolutionEdit::Up(0));
        edit_resolutions(&mut chosen, ResolutionEdit::Down(2));
        assert_eq!(chosen, list(&["480p", "1080p", "720p"]));
        // Off, then on again at the bottom.
        edit_resolutions(&mut chosen, ResolutionEdit::Toggle("480p"));
        assert_eq!(chosen, list(&["1080p", "720p"]));
        edit_resolutions(&mut chosen, ResolutionEdit::Toggle("2160p"));
        assert_eq!(chosen, list(&["1080p", "720p", "2160p"]));
    }
}
