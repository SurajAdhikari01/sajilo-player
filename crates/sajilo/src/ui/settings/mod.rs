//! The Settings page: grouped cards of rows, each a title and a short explanation
//! on the left with its control on the right. Changes apply as soon as they are made.

use crate::ui::i18n::{t, tf};
use eframe::egui::{
    self, Align, Color32, FontId, Layout, RichText, Sense, TextEdit, Ui, pos2, vec2,
};
use torrent::controller::{AddonView, AddonsView, Command, LinkedDevice, ServerStatus, Snapshot};

use super::Action;
use super::access::Named as _;
use super::settings_index::{self as index, Id, Place, Tab};
use torrent::indexer::{Indexer, Kind};
use torrent::library::Settings;
use torrent::planner::QualityProfile;
use torrent::torznab_server::ServerSettings;

use super::icons::{self, Icon};
use super::theme::{self, ACCENT, MARGIN};

mod storage;
use storage::{backup_and_sync_ui, folders, schedule_and_seeding, space_limit, storage_usage_bar};
mod household;
mod linked;
use household::{blocklist, home_sharing, household_profiles};
use linked::linked_devices;
pub use linked::playing_elsewhere;
mod indexers;
use indexers::{hint, indexers, server, sized_field};
mod addons;
use addons::addons;
pub(super) use addons::stremio_import_block;
mod quality;
use quality::profiles;
mod services;
use services::{
    anime_ui, debrid, key_row, live_tv, mdblist_lists_ui, media_servers, speech_ui, trackers_ui,
    vpn_guard,
};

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
            ui.add_space(32.0);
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
        .corner_radius(theme::RADIUS_MD)
        .inner_margin(egui::Margin::symmetric(14, 6))
        .show(ui, |ui| {
            ui.set_height(theme::CONTROL_H - 14.0);
            ui.spacing_mut().interact_size.y = 0.0;
            ui.horizontal_centered(|ui| {
                ui.label(icons::sized(Icon::Search, 15.0).color(theme::muted()));
                let clear_w = if query.is_empty() { 0.0 } else { 30.0 };
                let response = ui.add(
                    TextEdit::singleline(query)
                        .id(id)
                        .frame(egui::Frame::NONE)
                        .align(egui::Align2::LEFT_CENTER)
                        .hint_text(t("Search settings"))
                        .font(FontId::proportional(14.5))
                        .desired_width(ui.available_width() - clear_w),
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
                        .on_hover_text(t("Clear"))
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
        if let Some(idx) = theme::segmented_tabs(
            ui,
            tab_id,
            &labels,
            selected,
            false,
            true,
            0.0,
            theme::CONTROL_H,
        ) && let Some(picked) = Tab::ALL.get(idx)
        {
            tab = *picked;
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            reset_tab(ui, tab, page.draft);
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
}

/// The rows few people need, folded into one card under a tab.
fn advanced_fold(
    ui: &mut Ui,
    width: f32,
    tab: Tab,
    advanced: &[&index::Entry],
    page: &mut Page<'_>,
) {
    let open_id = ui.make_persistent_id(("settings-advanced", tab.label()));
    let mut open = ui.data_mut(|d| d.get_temp::<bool>(open_id).unwrap_or(false));
    card(ui, width, |ui| {
        if advanced_header(ui, advanced, open) {
            open = !open;
            ui.data_mut(|d| d.insert_temp(open_id, open));
        }
        if open {
            for entry in advanced {
                divider(ui);
                draw(ui, entry.id, page);
            }
        }
    });
}

/// The fold's own row, laid out like a setting: its name, what is inside, and
/// a chevron on the right. True when it was clicked.
fn advanced_header(ui: &mut Ui, advanced: &[&index::Entry], open: bool) -> bool {
    const HEIGHT: f32 = 60.0;
    // One row that takes the click, painted rather than built from labels
    // (selectable labels would catch the click first).
    let (row, header) = ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), Sense::click());
    let header = crate::ui::access::button(header, t("Advanced"));
    let header = header.on_hover_cursor(egui::CursorIcon::PointingHand);
    let painter = ui.painter();
    let names: Vec<&str> = advanced.iter().map(|e| t(e.title)).collect();
    let mut job = egui::text::LayoutJob::single_section(
        names.join(" · "),
        egui::TextFormat::simple(FontId::proportional(12.5), theme::muted()),
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width((row.width() - 48.0).max(0.0));
    let inside = painter.layout_job(job);
    painter.text(
        pos2(row.left(), row.center().y - 1.0),
        egui::Align2::LEFT_BOTTOM,
        t("Advanced"),
        FontId::proportional(14.5),
        theme::text(),
    );
    painter.galley(
        pos2(row.left(), row.center().y + 4.0),
        inside,
        theme::muted(),
    );
    painter.text(
        pos2(row.right(), row.center().y),
        egui::Align2::RIGHT_CENTER,
        icons::icon(if open {
            Icon::ChevronUp
        } else {
            Icon::ChevronDown
        }),
        FontId::proportional(18.0),
        if header.hovered() {
            theme::text()
        } else {
            theme::muted()
        },
    );
    header.clicked()
}

/// How long "Undo" stays after a tab is reset, in seconds.
const UNDO_FOR: f64 = 10.0;

/// "Reset" beside the tabs once something in this one was changed, then "Undo"
/// for a few seconds. Laid out from the right.
fn reset_tab(ui: &mut Ui, tab: Tab, draft: &mut Settings) {
    let id = egui::Id::NULL.with("settings-reset-undo");
    let now = ui.input(|i| i.time);
    let undo = ui
        .data(|d| d.get_temp::<(String, f64, Settings)>(id))
        .filter(|(label, at, _)| label == tab.label() && now - at < UNDO_FOR);
    let note = |ui: &mut Ui, text: &str| {
        ui.label(RichText::new(text).size(12.5).color(theme::muted()));
    };
    if let Some((_, at, before)) = &undo {
        if theme::Btn::new(
            &icons::with_label(Icon::Undo2, t("Undo")),
            theme::Kind::Secondary,
        )
        .size(theme::Size::Control)
        .show(ui)
        .clicked()
        {
            index::copy_tab(tab, before, draft);
            ui.data_mut(|d| d.remove::<(String, f64, Settings)>(id));
        }
        note(ui, t("Back to defaults"));
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs_f64(
                (UNDO_FOR - (now - at)).max(0.1),
            ));
        return;
    }
    let mut probe = draft.clone();
    if !index::copy_tab(tab, &Settings::default(), &mut probe) || probe == *draft {
        note(ui, t("Saved automatically"));
        return;
    }
    if theme::Btn::new(
        &icons::with_label(Icon::RotateCcw, t("Reset")),
        theme::Kind::Secondary,
    )
    .size(theme::Size::Control)
    .show(ui)
    .on_hover_text(tf(format!(
        "Puts the {} choices back as they were when Sajilo was installed. Your sources, accounts and download folder stay.",
        tab.label()
    )))
    .clicked()
    {
        let before = draft.clone();
        *draft = probe;
        ui.data_mut(|d| d.insert_temp(id, (tab.label().to_owned(), now, before)));
    }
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
            RichText::new(t("Where Sajilo finds things to watch"))
                .size(13.0)
                .color(theme::muted()),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let button = theme::Btn::new(
                &icons::with_label(Icon::Plus, t("Add a source")),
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
    let response = crate::ui::access::button(response, source.name);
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
    painter.rect_filled(disc, theme::RADIUS_MD, tint.gamma_multiply(0.14));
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
        status.map_or_else(|| (t("Not set up"), theme::muted()), |s| (s, theme::good()));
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
            RichText::new(tf(format!("No setting matches “{}”.", query.trim())))
                .size(14.0)
                .color(theme::text()),
        );
        if let Some(title) = index::did_you_mean(query) {
            ui.add_space(6.0);
            if theme::pill(ui, &tf(format!("Did you mean {title}?")), false).clicked() {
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
                    chip(ui, t("Advanced"), theme::muted());
                }
                match entry.place {
                    Place::Settings => draw(ui, entry.id, page),
                    Place::Player(path) => row(ui, entry.title, entry.description, |ui| {
                        ui.label(
                            RichText::new(tf(format!("In the player: {path}")))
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
        .corner_radius(theme::RADIUS_LG)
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
                labeled_field(ui, t("Subtitles"), &mut draft.subtitle_languages, "en,eng");
                ui.add_space(16.0);
                labeled_field(ui, t("Audio"), &mut draft.audio_languages, "original");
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
            stepper(ui, &mut episodes, 0, 10, None);
            draft.still_there_after = u32::try_from(episodes).unwrap_or(3);
        }),
        Id::WheelVolume => entry_row(ui, id, |ui| {
            theme::switch(ui, &mut draft.wheel_volume);
        }),
        Id::AmbientLight => entry_row(ui, id, |ui| {
            theme::switch(ui, &mut draft.ambient_light);
        }),
        Id::FullscreenScreen => entry_row(ui, id, |ui| {
            use torrent::library::FullscreenScreen;
            for (choice, label) in [
                (FullscreenScreen::Main, t("Main screen")),
                (FullscreenScreen::Current, t("This screen")),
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
        Id::MediaServers => media_servers(ui, snap, actions),
        Id::Addons => {
            addons(ui, &snap.addons, actions);
            stremio_import_block(ui, snap, actions);
        }
        Id::LiveTv => live_tv(ui, draft, snap, actions),
        Id::Debrid => debrid(ui, draft, snap),
        Id::Trackers => trackers_ui(ui, snap, actions),
        Id::Discord => entry_row(ui, id, |ui| {
            if torrent::discord::app_id().is_some() {
                theme::switch(ui, &mut draft.discord);
            } else {
                ui.label(
                    RichText::new(t("Not in this build"))
                        .size(13.0)
                        .color(theme::muted()),
                );
            }
        }),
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
                &icons::with_label(Icon::FolderOpen, t("Change…")),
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
            let folder = RichText::new(crate::logging::short_path(&draft.download_dir))
                .size(13.0)
                .color(theme::muted());
            // What is left beside the text: a long path ends in "…".
            ui.add(egui::Label::new(folder).truncate())
                .on_hover_text(draft.download_dir.display().to_string());
        }),
        Id::DownloadsAtOnce => entry_row(ui, id, |ui| {
            stepper(ui, &mut draft.downloads_at_once, 0, 10, Some("All"));
        }),
        Id::KeepFree => entry_row(ui, id, |ui| {
            for (label, gb) in [
                ("50 GB", 50_u32),
                ("20 GB", 20),
                ("10 GB", 10),
                ("5 GB", 5),
                (t("Off"), 0),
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
        Id::Language => entry_row(ui, id, |ui| {
            let chosen = if draft.language.is_empty() {
                "en"
            } else {
                draft.language.as_str()
            };
            let picked = crate::ui::i18n::languages()
                .filter(|(code, name)| theme::pill(ui, name, *code == chosen).clicked())
                .last();
            if let Some((code, _)) = picked {
                code.clone_into(&mut draft.language);
            }
        }),
        Id::BigScreen => entry_row(ui, id, |ui| {
            theme::switch(ui, &mut draft.big_screen);
        }),
        Id::ReduceMotion => entry_row(ui, id, |ui| {
            theme::switch(ui, &mut draft.reduce_motion);
        }),
        Id::Notifications => {
            let was_on =
                draft.notify_reminders || draft.notify_ready_download || draft.notify_new_episode;
            entry_row(ui, id, |ui| {
                ui.checkbox(&mut draft.notify_reminders, t("Reminders"));
                ui.checkbox(&mut draft.notify_ready_download, t("Finished downloads"));
                ui.checkbox(&mut draft.notify_new_episode, t("New episodes"));
            });
            let on =
                draft.notify_reminders || draft.notify_ready_download || draft.notify_new_episode;
            if on && cfg!(target_os = "macos") {
                ui.horizontal(|ui| {
                    // A developer's check; release builds ask for permission
                    // when notifications are first turned on (below).
                    if cfg!(debug_assertions)
                        && theme::pill(ui, t("Send a test notification"), false).clicked()
                    {
                        actions.push(Action::Send(Command::TestNotification));
                    }
                    ui.label(
                        RichText::new(t(
                            "Not seeing them? Allow Sajilo in System Settings → Notifications.",
                        ))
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
        Id::LinkedDevices => linked_devices(ui, snap, actions),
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
        t("Diagnostics & logs"),
        t("Crash reports and runtime logs are saved locally in your data folder."),
        |ui| {
            if theme::Btn::new(
                &icons::with_label(Icon::FolderOpen, t("Open log folder")),
                theme::Kind::Secondary,
            )
            .size(theme::Size::Small)
            .show(ui)
            .clicked()
            {
                crate::logging::open_log_folder();
            }
            if theme::Btn::new(
                &icons::with_label(Icon::ExternalLink, t("Report crash on GitHub")),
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
        t("Credits"),
        t(
            "Film and TV data from TMDB, TVmaze and Wikipedia. This product uses the TMDB API but is not endorsed or certified by TMDB. Playback by mpv (GPL).",
        ),
        |ui| {
            ui.hyperlink_to(
                t("Licenses"),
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
        t("Size"),
        t("Text size, from half to twice the normal size."),
        |ui| {
            percent(ui, &mut style.size, 50..=200);
        },
    );
    divider(ui);
    row(
        ui,
        t("Position"),
        t("100% sits at the bottom of the picture; lower raises the text."),
        |ui| {
            percent(ui, &mut style.position, 50..=100);
        },
    );
    divider(ui);
    row(
        ui,
        t("Backdrop"),
        t("A dark box behind the text, for busy or bright scenes. 0% draws only an outline."),
        |ui| {
            percent(ui, &mut style.background, 0..=100);
        },
    );
    divider(ui);
    row(ui, t("Colour"), t("The colour of the text."), |ui| {
        if let Some(c) = theme::color_swatches(ui, style.color, &torrent::player::SUBTITLE_COLORS) {
            style.color = c;
        }
    });
    divider(ui);
    row(
        ui,
        t("Outline"),
        t("The edge around each letter, and its colour. 0 draws none."),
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
        t("Keep styled subtitles' look"),
        "Show .ass subtitles (common for anime) with their own fonts, colours and signs instead of Sajilo's plain style.",
        |ui| {
            theme::switch(ui, &mut style.native_ass);
        },
    );
    ui.add_space(4.0);
    ui.label(
        RichText::new(t("To give one title its own look, open the subtitle menu while it plays and tick “Only for this title”."))
            .size(12.0)
            .color(theme::muted()),
    );
}

/// The running version, the last check's result and a button to check now.
fn update_row(ui: &mut Ui, updater: &mut crate::updater::Updater) {
    use crate::updater::{State, VERSION};
    let state = updater.state();
    let status = match &state {
        State::Idle => String::new(),
        State::Checking => t("Checking…").to_owned(),
        State::UpToDate => t("You're up to date.").to_owned(),
        State::Available(r) => tf(format!("v{} available.", r.version)),
        State::Installing(r) => tf(format!("Downloading & installing v{}…", r.version)),
        State::Ready => t("Restart to apply.").to_owned(),
        State::Failed { message, .. } => message.clone(),
    };
    let description = if status.is_empty() {
        format!("Sajilo {VERSION}")
    } else {
        format!("Sajilo {VERSION} · {status}")
    };
    row(ui, t("Version"), &description, |ui| match &state {
        State::Available(release) => {
            if let Some(how) = release.manual {
                ui.hyperlink_to(t("Open releases page"), &release.page_url)
                    .on_hover_text(how);
            } else if ui
                .button(icons::with_label(Icon::Download, t("Update & Restart")))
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
                ui.hyperlink_to(t("Open releases page"), url);
                if ui
                    .button(icons::with_label(Icon::RefreshCw, t("Check for Updates")))
                    .clicked()
                {
                    updater.check(ui.ctx());
                }
            });
        }
        _ => {
            if ui
                .button(icons::with_label(Icon::RefreshCw, t("Check for Updates")))
                .clicked()
            {
                updater.check(ui.ctx());
            }
        }
    });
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
        .corner_radius(theme::RADIUS_LG)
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
    let title = crate::ui::i18n::t(title);
    let description = crate::ui::i18n::t(description);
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
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                crate::ui::access::in_row(ui, title, control);
            });
        },
    );
}

/// Title and explanation, then the controls on their own full-width line: for
/// rows with more controls than fit beside the text.
fn stacked_row(ui: &mut Ui, title: &str, description: &str, controls: impl FnOnce(&mut Ui)) {
    let title = crate::ui::i18n::t(title);
    let description = crate::ui::i18n::t(description);
    ui.add_space(12.0);
    ui.label(
        RichText::new(title)
            .size(14.0)
            .strong()
            .color(theme::text()),
    );
    ui.add(egui::Label::new(RichText::new(description).size(12.5).color(theme::muted())).wrap());
    ui.add_space(10.0);
    ui.horizontal_wrapped(|ui| crate::ui::access::in_row(ui, title, controls));
    ui.add_space(12.0);
}

fn divider(ui: &Ui) {
    let rect = ui.max_rect();
    let y = ui.cursor().top();
    ui.painter()
        .hline(rect.x_range(), y, egui::Stroke::new(1.0, theme::border()));
}

/// − value + with the value in the middle.
pub(super) fn stepper(ui: &mut Ui, value: &mut usize, min: usize, max: usize, zero: Option<&str>) {
    let enabled = ui.is_enabled();
    egui::Frame::new()
        .fill(theme::wash(8))
        .corner_radius(theme::RADIUS_MD)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let size = vec2(152.0, 34.0);
            ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
                if step_button(ui, Icon::Minus, *value > min).clicked() {
                    *value = value.saturating_sub(1).max(min);
                }
                let (rect, _) = ui.allocate_exact_size(vec2(84.0, 34.0), Sense::hover());
                let text = match (*value, zero) {
                    (0, Some(zero)) => crate::ui::i18n::t(zero).to_owned(),
                    // A plain count: the row says of what.
                    (n, Some(_)) => n.to_string(),
                    (1, None) => "1 episode".to_owned(),
                    (n, None) => tf(format!("{n} episodes")),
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
    let response = crate::ui::access::button(
        response,
        if matches!(icon, Icon::Minus) {
            t("Less")
        } else {
            t("More")
        },
    );
    let active = enabled && ui.is_enabled();
    if active && response.hovered() {
        ui.painter()
            .rect_filled(rect, theme::RADIUS_MD, theme::wash(14));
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
    let size = vec2(label.size().x + 10.0 + 246.0, 48.0);
    ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        ui.label(RichText::new(label.text()).size(13.0).color(theme::muted()));
        field_box(ui, text, hint, false);
    });
}

fn field_box(ui: &mut Ui, text: &mut String, hint: &str, secret: bool) {
    egui::Frame::new()
        .fill(theme::surface())
        .corner_radius(theme::RADIUS_SM)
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
    use super::quality::{ResolutionEdit, edit_resolutions};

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
