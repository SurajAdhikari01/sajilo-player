//! Dialogs: add a link or file, pick a file to play, find subtitles,
//! remove a title.

use super::*;
use crate::ui::i18n::{t, tf};
use eframe::egui::pos2;
use torrent::library::TitleKind;

impl SajiloApp {
    pub(super) fn add_dialog(&mut self, ctx: &egui::Context) {
        if !self.add_open {
            return;
        }
        let mut close = false;
        let mut submit = None;
        let frame = Frame::new()
            .fill(theme::surface())
            .corner_radius(theme::RADIUS_XL)
            .stroke(egui::Stroke::new(1.0, theme::wash(14)))
            .inner_margin(28.0)
            .shadow(egui::Shadow {
                offset: [0, 18],
                blur: 48,
                spread: 0,
                color: Color32::from_black_alpha(140),
            });
        let modal = egui::Modal::new(egui::Id::NULL.with("sajilo-add"))
            .frame(frame)
            .backdrop_color(Color32::from_black_alpha(170))
            .show(ctx, |ui| {
                ui.set_width(500.0);
                // Header: icon, title and subtitle, close button.
                ui.horizontal(|ui| {
                    let (badge, _) = ui.allocate_exact_size(vec2(44.0, 44.0), egui::Sense::hover());
                    ui.painter()
                        .rect_filled(badge, theme::RADIUS_MD, ACCENT.gamma_multiply(0.16));
                    ui.painter().text(
                        badge.center(),
                        Align2::CENTER_CENTER,
                        icons::icon(Icon::Link),
                        egui::FontId::proportional(20.0),
                        ACCENT,
                    );
                    ui.add_space(4.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(RichText::new(t("Add a title")).size(19.0).strong());
                        ui.label(
                            RichText::new(t(
                                "From a magnet link, a torrent URL or a .torrent file",
                            ))
                            .size(13.0)
                            .color(theme::muted()),
                        );
                    });
                    ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                        if ui
                            .add(
                                egui::Button::new(
                                    icons::sized(Icon::X, 16.0).color(theme::muted()),
                                )
                                .frame(false),
                            )
                            .on_hover_text(t("Close (Esc)"))
                            .pipe_name("Close")
                            .clicked()
                        {
                            close = true;
                        }
                    });
                });
                ui.add_space(22.0);

                // Link field with an icon, highlighted while focused.
                let link = self.link.trim().to_owned();
                let looks_valid = link.is_empty()
                    || link.starts_with("magnet:")
                    || link.starts_with("http://")
                    || link.starts_with("https://")
                    || link.to_ascii_lowercase().ends_with(".torrent");
                let field_id = egui::Id::NULL.with("sajilo-add-field");
                let focused = ui.memory(|m| m.has_focus(field_id));
                let border = if !looks_valid {
                    theme::error()
                } else if focused {
                    ACCENT.gamma_multiply(0.8)
                } else {
                    theme::wash(18)
                };
                let mut entered = false;
                Frame::new()
                    .fill(theme::sunken())
                    .corner_radius(theme::RADIUS_MD)
                    .stroke(egui::Stroke::new(1.0, border))
                    .inner_margin(egui::Margin::symmetric(14, 0))
                    .show(ui, |ui| {
                        ui.allocate_ui_with_layout(
                            vec2(ui.available_width(), 48.0),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.label(icons::sized(Icon::Link2, 16.0).color(theme::muted()));
                                let field = ui.add(
                                    TextEdit::singleline(&mut self.link)
                                        .id(field_id)
                                        .hint_text(t("magnet:?xt=urn:btih:…"))
                                        .frame(Frame::NONE)
                                        .font(egui::FontId::proportional(15.0))
                                        .desired_width(f32::INFINITY)
                                        // The field fills the row's height; keep the
                                        // text in its middle, level with the icon.
                                        .min_size(vec2(0.0, 48.0))
                                        .align(egui::Align2::LEFT_CENTER)
                                        .margin(vec2(6.0, 0.0)),
                                );
                                field.request_focus();
                                entered =
                                    field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                            },
                        );
                    });
                ui.add_space(6.0);
                let hint = if looks_valid {
                    RichText::new(shortcut_paste_hint())
                        .size(12.0)
                        .color(theme::muted())
                } else {
                    RichText::new(t("That doesn't look like a magnet link or a torrent URL."))
                        .size(12.0)
                        .color(theme::error())
                };
                ui.label(hint);
                ui.add_space(18.0);

                // "or" divider.
                ui.horizontal(|ui| {
                    let rule = |ui: &mut egui::Ui| {
                        let (rect, _) = ui.allocate_exact_size(
                            vec2((ui.available_width() - 30.0).max(0.0) / 2.0, 12.0),
                            egui::Sense::hover(),
                        );
                        ui.painter().hline(
                            rect.x_range(),
                            rect.center().y,
                            egui::Stroke::new(1.0, theme::wash(16)),
                        );
                    };
                    rule(ui);
                    ui.label(RichText::new(t("or")).size(12.0).color(theme::muted()));
                    rule(ui);
                });
                ui.add_space(14.0);

                // File drop zone: click to choose, or drop anywhere on the window.
                let (zone, response) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 92.0), egui::Sense::click());
                let hovering_file = ctx.input(|i| !i.raw.hovered_files.is_empty());
                let hot = ui.ctx().animate_bool_with_time(
                    response.id,
                    response.hovered() || hovering_file,
                    theme::HOVER_SECS,
                );
                ui.painter().rect_filled(
                    zone,
                    theme::RADIUS_LG,
                    ACCENT.gamma_multiply(0.08f32.mul_add(hot, 0.04)),
                );
                let stroke = egui::Stroke::new(1.2, theme::wash(30).lerp_to_gamma(ACCENT, hot));
                let corners = zone.shrink(1.0);
                let outline = [
                    corners.left_top(),
                    corners.right_top(),
                    corners.right_bottom(),
                    corners.left_bottom(),
                    corners.left_top(),
                ];
                {
                    ui.painter()
                        .extend(egui::Shape::dashed_line(&outline, stroke, 6.0, 5.0));
                }
                ui.painter().text(
                    zone.center() - vec2(0.0, 14.0),
                    Align2::CENTER_CENTER,
                    icons::icon(Icon::FileUp),
                    egui::FontId::proportional(22.0),
                    theme::muted().lerp_to_gamma(ACCENT, hot),
                );
                ui.painter().text(
                    zone.center() + vec2(0.0, 16.0),
                    Align2::CENTER_CENTER,
                    t("Choose a .torrent file, or drop one here"),
                    egui::FontId::proportional(13.0),
                    theme::text(),
                );
                if response
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                    && let Some(path) = rfd::FileDialog::new()
                        .add_filter("Torrent", &["torrent"])
                        .pick_file()
                {
                    submit = Some(path.to_string_lossy().into_owned());
                }
                ui.add_space(22.0);

                // Footer: tip on the left, actions on the right.
                ui.horizontal(|ui| {
                    ui.label(icons::sized(Icon::Info, 13.0).color(theme::muted()));
                    ui.label(
                        RichText::new(t("Season packs work best (S01E02 names)"))
                            .size(12.0)
                            .color(theme::muted()),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let can_add = !link.is_empty() && looks_valid;
                        let add = theme::Btn::new(t("Add title"), theme::Kind::Primary)
                            .enabled(can_add)
                            .min_width(108.0)
                            .show(ui);
                        if add.clicked() || (entered && can_add) {
                            submit = Some(std::mem::take(&mut self.link));
                        }
                        let cancel = theme::Btn::new(t("Cancel"), theme::Kind::Quiet)
                            .min_width(72.0)
                            .show(ui);
                        if cancel.clicked() {
                            close = true;
                        }
                    });
                });
            });
        if let Some(link) = submit {
            self.add_link(&link);
        }
        if close || modal.should_close() {
            self.add_open = false;
        }
    }

    /// Lets the viewer pick which videos of a multi-video torrent to add.
    pub(super) fn file_picker(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        let Some(choice) = snap.choosing.first() else {
            self.picking = None;
            return;
        };
        if self
            .picking
            .as_ref()
            .is_none_or(|(source, ..)| source != &choice.source)
        {
            self.picking = Some((
                choice.source.clone(),
                choice.preselected.iter().copied().collect(),
                String::new(),
            ));
        }
        let Some((_, picked, filter)) = self.picking.as_mut() else {
            return;
        };
        let mut open = true;
        let mut decision = None;
        Window::new(t("Choose videos"))
            .id(egui::Id::NULL.with("sajilo-file-picker"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_TOP, [0.0, 90.0])
            .fixed_size([620.0, 0.0])
            .show(ctx, |ui| {
                ui.label(RichText::new(&choice.name).size(16.0).strong());
                let total: u64 = choice.files.iter().map(|f| f.len).sum();
                ui.label(
                    RichText::new(tf(format!(
                        "{} videos · {}. Only the ones you tick are added and downloaded.",
                        choice.files.len(),
                        theme::format_bytes(total)
                    )))
                    .color(theme::muted()),
                );
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.add(
                        TextEdit::singleline(filter)
                            .hint_text(t("Filter by name or episode…"))
                            .align(Align2::LEFT_CENTER)
                            .desired_width(300.0)
                            .margin(vec2(8.0, 6.0)),
                    );
                    let needle = filter.to_lowercase();
                    let visible: Vec<usize> = choice
                        .files
                        .iter()
                        .filter(|f| {
                            needle.is_empty()
                                || f.path.to_lowercase().contains(&needle)
                                || f.episode
                                    .as_ref()
                                    .is_some_and(|e| e.to_lowercase().contains(&needle))
                        })
                        .map(|f| f.file_id)
                        .collect();
                    if theme::Btn::new(t("Select all"), theme::Kind::Quiet)
                        .size(theme::Size::Small)
                        .show(ui)
                        .clicked()
                    {
                        picked.extend(visible.iter().copied());
                    }
                    if theme::Btn::new(t("Select none"), theme::Kind::Quiet)
                        .size(theme::Size::Small)
                        .show(ui)
                        .clicked()
                    {
                        for id in &visible {
                            picked.remove(id);
                        }
                    }
                });
                ui.add_space(6.0);
                let needle = filter.to_lowercase();
                ScrollArea::vertical()
                    .max_height(380.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        for file in &choice.files {
                            let name = file.path.rsplit('/').next().unwrap_or(&file.path);
                            let matches = needle.is_empty()
                                || file.path.to_lowercase().contains(&needle)
                                || file
                                    .episode
                                    .as_ref()
                                    .is_some_and(|e| e.to_lowercase().contains(&needle));
                            if !matches {
                                continue;
                            }
                            ui.horizontal(|ui| {
                                let mut on = picked.contains(&file.file_id);
                                let mut text = RichText::new(name);
                                if !on {
                                    text = text.color(theme::muted());
                                }
                                if ui
                                    .checkbox(&mut on, text)
                                    .on_hover_text(&file.path)
                                    .changed()
                                {
                                    if on {
                                        picked.insert(file.file_id);
                                    } else {
                                        picked.remove(&file.file_id);
                                    }
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(
                                        RichText::new(theme::format_bytes(file.len))
                                            .color(theme::muted()),
                                    );
                                    if let Some(episode) = &file.episode {
                                        ui.label(RichText::new(episode).strong().color(ACCENT));
                                    }
                                });
                            });
                        }
                    });
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    let size: u64 = choice
                        .files
                        .iter()
                        .filter(|f| picked.contains(&f.file_id))
                        .map(|f| f.len)
                        .sum();
                    let label = match picked.len() {
                        0 => t("Pick at least one").to_owned(),
                        1 => tf(format!("Add 1 video · {}", theme::format_bytes(size))),
                        n => tf(format!("Add {n} videos · {}", theme::format_bytes(size))),
                    };
                    if ui
                        .add_enabled_ui(!picked.is_empty(), |ui| theme::primary_button(ui, &label))
                        .inner
                        .clicked()
                    {
                        decision = Some(true);
                    }
                    if theme::secondary_button(ui, t("Cancel")).clicked() {
                        decision = Some(false);
                    }
                });
            });
        if !open || ctx.input(|i| i.key_pressed(Key::Escape)) {
            decision = Some(false);
        }
        let source = choice.source.clone();
        match decision {
            Some(true) => {
                let files = picked.iter().copied().collect();
                self.picking = None;
                self.send(Command::ConfirmAdd { source, files });
            }
            Some(false) => {
                self.picking = None;
                self.send(Command::CancelAdd(source));
            }
            None => {}
        }
    }

    /// Floating panel to search OpenSubtitles while the video keeps playing.
    pub(super) fn subtitle_window(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        let Some(query) = self.subtitle_query.as_mut() else {
            return;
        };
        let mut open = true;
        let mut asked = SubtitleAsk::Nothing;
        Window::new(icons::with_label(Icon::Captions, t("Find subtitles")))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::RIGHT_TOP, [-24.0, 90.0])
            .show(ctx, |ui| {
                let has_key = !snap.settings.opensubtitles_api_key.trim().is_empty();
                asked = subtitle_panel(ui, query, &snap.subtitle_search, has_key);
            });
        match asked {
            SubtitleAsk::Nothing => {}
            SubtitleAsk::Send(command) => self.send(*command),
            SubtitleAsk::OwnFile => {
                if let (Some(mpv), Some(path)) = (
                    self.mpv,
                    rfd::FileDialog::new()
                        .add_filter(t("Subtitles"), &["srt", "vtt", "ass", "ssa", "sub"])
                        .pick_file(),
                ) {
                    mpv.command("sub-add", &[&path.to_string_lossy(), "select"]);
                }
            }
        }
        if !open {
            self.subtitle_query = None;
        }
    }

    pub(super) fn remove_dialog(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        let Some(id) = self.confirm_remove.clone() else {
            return;
        };
        let title = snap
            .shows
            .iter()
            .find(|s| s.id == id)
            .map_or("this title", |s| s.title.as_str());
        let mut choice = None;
        Window::new(t("Remove from library?"))
            .resizable(false)
            .collapsible(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label(tf(format!("Remove “{title}”?")));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if theme::Btn::new(t("Remove and delete files"), theme::Kind::Danger)
                        .show(ui)
                        .clicked()
                    {
                        choice = Some(Some(true));
                    }
                    if theme::Btn::new("Remove, keep files", theme::Kind::Secondary)
                        .show(ui)
                        .clicked()
                    {
                        choice = Some(Some(false));
                    }
                    if theme::Btn::new(t("Cancel"), theme::Kind::Quiet)
                        .show(ui)
                        .clicked()
                    {
                        choice = Some(None);
                    }
                });
            });
        match choice {
            Some(Some(delete_files)) => {
                self.send(Command::RemoveShow {
                    show: id,
                    delete_files,
                });
                self.confirm_remove = None;
                self.screen = Screen::Home;
            }
            Some(None) => self.confirm_remove = None,
            None => {}
        }
    }
}

/// What the viewer asked of the subtitle window.
pub(super) enum SubtitleAsk {
    Nothing,
    Send(Box<Command>),
    /// Pick a subtitle file from this computer.
    OwnFile,
}

/// The inside of "Find subtitles": what to look for, what was found, and the
/// viewer's own file.
pub(super) fn subtitle_panel(
    ui: &mut egui::Ui,
    query: &mut torrent::subtitles::SubtitleQuery,
    search: &torrent::controller::SubtitleSearchView,
    has_key: bool,
) -> SubtitleAsk {
    const WIDTH: f32 = 500.0;
    const FIELD_HEIGHT: f32 = 36.0;
    let mut asked = SubtitleAsk::Nothing;
    egui::Frame::new().inner_margin(10.0).show(ui, |ui| {
        ui.set_width(WIDTH);
        let mut entered = false;
        ui.allocate_ui_with_layout(
            vec2(WIDTH, FIELD_HEIGHT),
            Layout::right_to_left(Align::Center),
            |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if theme::Btn::new(
                    &icons::with_label(Icon::Search, t("Search")),
                    theme::Kind::Primary,
                )
                .enabled(!search.loading)
                .show(ui)
                .clicked()
                {
                    entered = true;
                }
                let mut field = |ui: &mut egui::Ui, text: &mut String, hint: &str, width: f32| {
                    let response = ui.add_sized(
                        vec2(width, FIELD_HEIGHT),
                        TextEdit::singleline(text)
                            .hint_text(hint)
                            .align(Align2::LEFT_CENTER),
                    );
                    entered |= response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    response
                };
                field(ui, &mut query.languages, "en, es", 84.0)
                    .on_hover_text(t("Languages, as codes: en, es"));
                let rest = ui.available_width();
                field(ui, &mut query.text, t("Title or release name"), rest);
            },
        );
        ui.add_space(6.0);
        // A movie has no seasons to ask about.
        if query.kind != Some(TitleKind::Movie) {
            episode_choice(ui, query);
        }
        if entered && !search.loading {
            asked = SubtitleAsk::Send(Box::new(Command::SearchSubtitles(query.clone())));
        }
        ui.add_space(6.0);
        if let Some(error) = &search.error {
            ui.colored_label(theme::error(), error);
            if !has_key {
                ui.hyperlink_to(
                    t("Get a free key at opensubtitles.com"),
                    "https://www.opensubtitles.com/en/consumers",
                );
            }
        }
        if search.loading {
            ui.vertical_centered(|ui| {
                ui.add_space(12.0);
                ui.spinner();
                ui.add_space(12.0);
            });
        }
        ScrollArea::vertical()
            .max_height(380.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                for hit in &search.results {
                    if subtitle_hit(ui, hit, search) {
                        asked = SubtitleAsk::Send(Box::new(Command::DownloadSubtitle(hit.clone())));
                    }
                }
            });
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if theme::Btn::new(
                &icons::with_label(Icon::FolderOpen, t("Use my own file…")),
                theme::Kind::Secondary,
            )
            .show(ui)
            .clicked()
            {
                asked = SubtitleAsk::OwnFile;
            }
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(t("The video keeps playing meanwhile."))
                    .size(12.0)
                    .color(theme::muted()),
            );
        });
    });
    asked
}

/// Whether to look for one episode, and which.
fn episode_choice(ui: &mut egui::Ui, query: &mut torrent::subtitles::SubtitleQuery) {
    ui.horizontal(|ui| {
        let mut has_episode = query.season.is_some();
        if ui.checkbox(&mut has_episode, t("One episode")).changed() {
            query.season = has_episode.then_some(1);
            query.episode = has_episode.then_some(1);
        }
        if let (Some(season), Some(episode)) = (query.season.as_mut(), query.episode.as_mut()) {
            ui.add(egui::DragValue::new(season).range(1..=99).prefix("Season "));
            ui.add(
                egui::DragValue::new(episode)
                    .range(1..=999)
                    .prefix("Episode "),
            );
        }
    });
}

/// One subtitle found: its language, release and source, and "Use" at the right
/// edge. True when the viewer picked it.
fn subtitle_hit(
    ui: &mut egui::Ui,
    hit: &torrent::subtitles::SubtitleHit,
    search: &torrent::controller::SubtitleSearchView,
) -> bool {
    const HEIGHT: f32 = 52.0;
    /// Room for the language on the left.
    const TAG: f32 = 44.0;
    let (row, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), egui::Sense::hover());
    if !ui.is_rect_visible(row) {
        return false;
    }
    if response.contains_pointer() {
        ui.painter()
            .rect_filled(row, theme::RADIUS_SM, theme::wash(8));
    }
    let tag = egui::Rect::from_center_size(
        pos2(row.left() + 8.0 + TAG / 2.0 - 4.0, row.center().y),
        vec2(34.0, 22.0),
    );
    ui.painter()
        .rect_filled(tag, theme::RADIUS_XS, theme::wash(16));
    ui.painter().text(
        tag.center(),
        Align2::CENTER_CENTER,
        hit.language.to_uppercase(),
        egui::FontId::proportional(11.5),
        theme::text(),
    );

    // The button first, from the right (clear of the scroll bar), so the name
    // knows how much room is left.
    let mut picked = false;
    let inner = egui::Rect::from_min_max(
        pos2(row.left() + 8.0 + TAG, row.top()),
        pos2(row.right() - 14.0, row.bottom()),
    );
    let mut side = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(Layout::right_to_left(Align::Center)),
    );
    if search.added == Some(hit.file_id) {
        side.label(
            egui::RichText::new(icons::with_label(Icon::Check, t("Added"))).color(theme::good()),
        );
    } else {
        picked = theme::Btn::new("Use", theme::Kind::Secondary)
            .size(theme::Size::Small)
            .enabled(!search.loading)
            .show(&mut side)
            .clicked();
    }
    let room = (side.min_rect().left() - inner.left() - 12.0).max(0.0);

    let name = if hit.release.is_empty() {
        &hit.file_name
    } else {
        &hit.release
    };
    let mut details = if hit.url.is_some() {
        tf(format!("from {}", hit.source))
    } else {
        tf(format!("{} downloads · OpenSubtitles", hit.downloads))
    };
    if hit.hearing_impaired {
        details.push_str(" · hearing impaired");
    }
    let line = |text: &str, size: f32, color: egui::Color32| {
        let mut job = egui::text::LayoutJob::single_section(
            text.to_owned(),
            egui::TextFormat::simple(egui::FontId::proportional(size), color),
        );
        job.wrap = egui::text::TextWrapping::truncate_at_width(room);
        ui.painter().layout_job(job)
    };
    let name = line(name, 13.5, theme::text());
    let details = line(&details, 11.5, theme::muted());
    let top = row.center().y - (name.size().y + 3.0 + details.size().y) / 2.0;
    let under = top + name.size().y + 3.0;
    ui.painter()
        .galley(pos2(inner.left(), top), name, theme::text());
    ui.painter()
        .galley(pos2(inner.left(), under), details, theme::muted());
    picked
}
