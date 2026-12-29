//! The sidebar, top bar and status bar around every page.

use super::*;
use crate::ui::i18n::{t, tf};

/// Height of the sidebar's bottom row: the profile, phone and settings.
const SIDEBAR_FOOT: f32 = 72.0;

impl SajiloApp {
    /// `button` leaves the logo's place to the button that closes the menu.
    pub(super) fn sidebar(
        &mut self,
        ui: &mut egui::Ui,
        snap: &Snapshot,
        show_mini_dock: bool,
        mini_dock: &mut Option<Rect>,
        button: bool,
    ) {
        ui.vertical(|ui| {
            // In line with the button that closes the menu, where there is one.
            let (above, below) = if button { (0.0, 20.0) } else { (4.0, 16.0) };
            ui.add_space(above);
            // Brand row
            ui.horizontal(|ui| {
                let logo = self.logo.get_or_insert_with(|| {
                    ui.ctx().load_texture(
                        "sajilo-logo",
                        egui::ColorImage::from_rgba_unmultiplied(
                            [96, 96],
                            &crate::app_icon::rgba(96, 0.0),
                        ),
                        egui::TextureOptions::LINEAR,
                    )
                });
                let sense = if button {
                    egui::Sense::hover()
                } else {
                    egui::Sense::click()
                };
                let (tile, tile_response) = ui.allocate_exact_size(vec2(28.0, 28.0), sense);
                if !button {
                    egui::Image::new((logo.id(), tile.size())).paint_at(ui, tile);
                }
                ui.add_space(6.0);
                let word = ui.add(
                    egui::Label::new(
                        RichText::new(t("Sajilo"))
                            .size(20.0)
                            .strong()
                            .color(theme::text()),
                    )
                    .sense(egui::Sense::click()),
                );
                if tile_response
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                    || word
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                {
                    self.go(Screen::Home);
                }
            });

            ui.add_space(below);

            // Sidebar Search Input (/)
            let search_id = ui.make_persistent_id("title-search");
            let typing = ui.ctx().memory(|m| m.focused().is_some());
            if !typing && ui.input(|i| i.key_pressed(Key::Slash) && !i.modifiers.shift) {
                ui.ctx().memory_mut(|m| m.request_focus(search_id));
            }
            let focused = ui.ctx().memory(|m| m.has_focus(search_id));
            let stroke = if focused {
                egui::Stroke::new(1.0, ACCENT)
            } else {
                egui::Stroke::new(1.0, theme::border())
            };
            egui::Frame::new()
                .fill(theme::surface())
                .stroke(stroke)
                .corner_radius(theme::RADIUS_SM)
                .inner_margin(vec2(10.0, 4.0))
                .show(ui, |ui| {
                    ui.set_height(26.0);
                    ui.horizontal_centered(|ui| {
                        ui.label(RichText::new(icons::icon(Icon::Search)).size(13.5).color(
                            if focused {
                                theme::text()
                            } else {
                                theme::muted()
                            },
                        ));
                        let search = ui.add(
                            TextEdit::singleline(&mut self.title_search.query)
                                .id(search_id)
                                .frame(Frame::NONE)
                                .align(Align2::LEFT_CENTER)
                                .hint_text(
                                    RichText::new(t("Search")).size(13.0).color(theme::muted()),
                                )
                                .font(egui::FontId::proportional(13.0))
                                .desired_width((ui.available_width() - 26.0).max(60.0)),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if self.title_search.query.is_empty() {
                                egui::Frame::new()
                                    .fill(theme::surface_highest())
                                    .corner_radius(theme::RADIUS_XS)
                                    .inner_margin(vec2(5.0, 2.0))
                                    .show(ui, |ui| {
                                        ui.label(
                                            RichText::new("/")
                                                .size(10.5)
                                                .monospace()
                                                .color(theme::muted()),
                                        );
                                    });
                            } else if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(icons::icon(Icon::X))
                                            .size(12.0)
                                            .color(theme::muted()),
                                    )
                                    .frame(false),
                                )
                                .on_hover_text(t("Clear search (Esc)"))
                                .pipe_name("Clear search (Esc)")
                                .clicked()
                            {
                                self.title_search.query.clear();
                            }
                        });
                        if search.changed() {
                            self.title_search.typed();
                            if !self.title_search.query.trim().is_empty() {
                                self.visit(Screen::Search);
                            }
                        }
                        let entered =
                            search.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        if entered && !self.title_search.query.trim().is_empty() {
                            self.visit(Screen::Search);
                        }
                        if let Some(query) = self.title_search.due(entered) {
                            self.send(Command::SearchTitles(query));
                        } else if self.title_search.waiting() {
                            ui.ctx()
                                .request_repaint_after(std::time::Duration::from_millis(100));
                        }
                        if search.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                            self.title_search.query.clear();
                            search.surrender_focus();
                        }
                    });
                });

            ui.add_space(16.0);
            self.sidebar_links(ui, snap, show_mini_dock);

            // Bottom area: optional Mini-Player Dock + Profile Switcher + Settings
            ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let active_profile = snap.active_profile.clone();
                    if profiles::top_button(ui, &active_profile, snap.private_session).clicked() {
                        self.profiles.open();
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        // ⌘, (Ctrl , elsewhere) opens Settings, as in most apps.
                        let shortcut =
                            ui.input(|i| i.modifiers.command && i.key_pressed(Key::Comma));
                        if self.settings_button(ui).clicked() || shortcut {
                            self.go(Screen::Settings);
                        }
                        ui.add_space(4.0);
                        self.phone_button(ui, snap);
                    });
                });
                ui.add_space(8.0);
                ui.separator();
                if show_mini_dock {
                    ui.add_space(8.0);
                    let w = ui.available_width();
                    let h = w * 9.0 / 16.0;
                    let (rect, _) = ui.allocate_exact_size(vec2(w, h), egui::Sense::hover());
                    *mini_dock = Some(rect);
                }
            });
        });
    }

    /// The links in the sidebar. In a low window they sit closer, and scroll
    /// once even that isn't enough; the row at the bottom keeps its place.
    fn sidebar_links(&mut self, ui: &mut egui::Ui, snap: &Snapshot, show_mini_dock: bool) {
        const LINKS: f32 = 12.0;
        /// The rows themselves, the line and the heading between them.
        const ROWS: f32 = 34.0 * LINKS + 60.0;
        let dock = if show_mini_dock {
            ui.available_width().mul_add(9.0 / 16.0, 8.0)
        } else {
            0.0
        };
        let height = (ui.available_height() - SIDEBAR_FOOT - dock).max(80.0);
        egui::ScrollArea::vertical()
            .id_salt("sidebar-links")
            .max_height(height)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                let usual = ui.spacing().item_spacing.y;
                ui.spacing_mut().item_spacing.y =
                    ((height - ROWS) / (LINKS + 4.0)).clamp(0.0, usual);
                self.sidebar_link_rows(ui, snap);
            });
    }

    fn sidebar_link_rows(&mut self, ui: &mut egui::Ui, snap: &Snapshot) {
        for (icon, label, screen) in [
            (Icon::House, t("Home"), Screen::Home),
            (Icon::Tv, t("Series"), Screen::Series),
            (Icon::Film, t("Movies"), Screen::Movies),
            (Icon::Radio, t("Live TV"), Screen::Tv),
            (Icon::Library, t("Library"), Screen::Library),
            (Icon::Download, t("Downloads"), Screen::Downloads),
        ] {
            let active = self.screen == screen
                || (screen == Screen::Home && matches!(self.screen, Screen::Title(_)));
            if sidebar_nav_item(ui, icon, label, None, active).clicked() {
                self.go(screen);
            }
        }

        ui.add_space(14.0);
        ui.separator();
        ui.add_space(10.0);

        ui.label(
            RichText::new(t("COLLECTIONS"))
                .size(11.0)
                .strong()
                .color(theme::muted()),
        );
        ui.add_space(6.0);
        let watchlist_count = snap.titles.iter().filter(|t| t.watchlist).count();
        let fav_count = snap.titles.iter().filter(|t| t.favorite).count();
        let follow_count = snap.titles.iter().filter(|t| t.follow).count();
        let upcoming_count = snap.upcoming.iter().filter(|u| !u.watched).count();
        for (icon, label, count, screen) in [
            (
                Icon::Star,
                t("Watchlist"),
                watchlist_count,
                Screen::Watchlist,
            ),
            (Icon::Heart, t("Favorites"), fav_count, Screen::Favorites),
            (Icon::Bell, t("Following"), follow_count, Screen::Following),
            (
                Icon::Calendar,
                t("Calendar"),
                upcoming_count,
                Screen::Calendar,
            ),
            (
                Icon::Users,
                t("Watch together"),
                snap.home.connected(),
                Screen::Together,
            ),
            (Icon::ChartColumn, t("Stats"), 0, Screen::Review),
        ] {
            let active = self.screen == screen;
            if sidebar_nav_item(ui, icon, label, (count > 0).then_some(count), active).clicked() {
                self.go(screen);
            }
        }
    }

    /// Sun/moon button at the top right: flips between the dark and light looks.
    pub(super) fn appearance_toggle(&mut self, ui: &mut egui::Ui, snap: &Snapshot) {
        let light = snap.settings.light_theme;
        let (icon, tip) = if light {
            (Icon::Moon, t("Switch to dark"))
        } else {
            (Icon::Sun, t("Switch to light"))
        };
        let clicked = ui
            .add(
                egui::Button::new(
                    RichText::new(icons::icon(icon))
                        .size(16.0)
                        .color(theme::text()),
                )
                .fill(theme::surface())
                .stroke(egui::Stroke::new(1.0, theme::border()))
                .corner_radius(theme::RADIUS_SM)
                .min_size(vec2(32.0, 32.0)),
            )
            .on_hover_text(tip)
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked();
        if clicked {
            self.toggle_appearance(snap);
        }
    }

    /// Turns big-screen mode on or off; the size follows on the next frame.
    pub(super) fn toggle_big_screen(&mut self, snap: &Snapshot) {
        let mut settings = Settings::clone(&snap.settings);
        settings.big_screen = !settings.big_screen;
        self.send(Command::UpdateSettings(settings));
    }

    /// Saves the other look; the theme follows on the next frame.
    pub(super) fn toggle_appearance(&mut self, snap: &Snapshot) {
        let mut settings = Settings::clone(&snap.settings);
        settings.light_theme = !settings.light_theme;
        if let Some(draft) = &mut self.settings_draft {
            draft.light_theme = settings.light_theme;
        }
        self.send(Command::UpdateSettings(settings));
    }

    pub(super) fn toolbar(&mut self, ui: &mut egui::Ui, snap: &Snapshot, player_page: bool) {
        ui.horizontal_centered(|ui| {
            ui.add_space(16.0);
            let there = |s: &Screen| Self::still_there(snap, s);
            let can_back = self.history.can_go_back(&self.screen, there);
            let can_fwd = self.history.can_go_forward(&self.screen, there);
            ui.spacing_mut().item_spacing.x = 4.0;
            // The player page hides the sidebar: this brings it back over the page.
            if player_page {
                let menu = nav_response(ui, Icon::Menu, true, t("Menu"));
                self.app_menu_at = menu.rect;
                if menu.clicked() {
                    self.app_menu = !self.app_menu;
                }
            }
            if nav_button(ui, Icon::ChevronLeft, can_back, t("Back")) {
                self.go_back();
            }
            if nav_button(ui, Icon::ChevronRight, can_fwd, t("Forward")) {
                self.go_forward();
            }
            // And a quick way home.
            if player_page && nav_button(ui, Icon::House, true, t("Home")) {
                self.go(Screen::Home);
            }
            ui.spacing_mut().item_spacing.x = 8.0;
            // Pages with their own big heading don't repeat it up here.
            let own_heading = matches!(
                self.screen,
                Screen::Library
                    | Screen::Watchlist
                    | Screen::Favorites
                    | Screen::Following
                    | Screen::Calendar
                    | Screen::Search
            );
            if !own_heading {
                ui.add_space(6.0);
                let (bar, _) = ui.allocate_exact_size(vec2(1.0, 18.0), egui::Sense::hover());
                ui.painter().rect_filled(bar, 0, theme::border());
                ui.add_space(6.0);
            }
            match &self.screen {
                Screen::Detail(_) => {
                    if let Some(t) = snap.detail.title.as_ref() {
                        let (kind_label, kind_screen) = match t.kind {
                            torrent::library::TitleKind::Series => {
                                (crate::ui::i18n::t("Series"), Screen::Series)
                            }
                            torrent::library::TitleKind::Movie => {
                                (crate::ui::i18n::t("Movies"), Screen::Movies)
                            }
                        };
                        if Self::breadcrumb_link(ui, kind_label).clicked() {
                            self.go(kind_screen);
                        }
                        ui.label(RichText::new("/").size(15.0).color(theme::muted()));
                        ui.label(
                            RichText::new(&t.name)
                                .size(16.0)
                                .strong()
                                .color(theme::text()),
                        );
                    } else {
                        ui.label(
                            RichText::new(t("Title"))
                                .size(18.0)
                                .strong()
                                .color(theme::text()),
                        );
                    }
                }
                Screen::Title(id) => {
                    let temp_show =
                        snap.shows
                            .iter()
                            .find(|s| &s.id == id)
                            .cloned()
                            .or_else(|| {
                                self.launching
                                    .as_ref()
                                    .map(|l| launching_show_view(l, snap))
                            });
                    if let Some(s) = temp_show.as_ref() {
                        let (kind_label, kind_screen) = if s.is_series {
                            (t("Series"), Screen::Series)
                        } else {
                            (t("Movies"), Screen::Movies)
                        };
                        if Self::breadcrumb_link(ui, kind_label).clicked() {
                            self.go(kind_screen);
                        }
                        ui.label(RichText::new("/").size(15.0).color(theme::muted()));
                        let playing_ep = s.episodes.iter().find(|e| e.playing);
                        let title_target = s.title_id.clone();
                        let title_card = title_target.as_deref().and_then(|tid| {
                            snap.titles
                                .iter()
                                .find(|t| t.id == tid)
                                .map(library::card_of)
                        });
                        if s.is_series
                            && let Some(ep) = playing_ep
                        {
                            if let Some(tid) = title_target {
                                if Self::breadcrumb_link(ui, &s.title).clicked() {
                                    if let Some(card) = title_card {
                                        self.send(Command::OpenTitle(Box::new(card)));
                                    }
                                    self.go(Screen::Detail(tid));
                                }
                            } else {
                                ui.label(RichText::new(&s.title).size(15.0).color(theme::muted()));
                            }
                            ui.label(RichText::new("/").size(15.0).color(theme::muted()));
                            let ep_name = ep.title.as_deref().unwrap_or(&ep.file_name);
                            ui.label(
                                RichText::new(format!("{} · {ep_name}", ep.label))
                                    .size(16.0)
                                    .strong()
                                    .color(theme::text()),
                            );
                        } else {
                            ui.label(
                                RichText::new(&s.title)
                                    .size(16.0)
                                    .strong()
                                    .color(theme::text()),
                            );
                        }
                    } else {
                        ui.label(
                            RichText::new(t("Playing"))
                                .size(18.0)
                                .strong()
                                .color(theme::text()),
                        );
                    }
                }
                other => {
                    let label = match other {
                        Screen::Home => t("Home"),
                        Screen::Series => t("Series"),
                        Screen::Movies => t("Movies"),
                        Screen::Downloads => t("Downloads"),
                        Screen::Watchlist => t("Watchlist"),
                        Screen::Favorites => t("Favorites"),
                        Screen::Following => t("Following"),
                        Screen::Calendar => t("Calendar"),
                        Screen::Tv => t("Live TV"),
                        Screen::Library => t("Library"),
                        Screen::Search => t("Search"),
                        Screen::Settings => t("Settings"),
                        Screen::Genre(_) => t("Genre"),
                        Screen::Together => t("Watch together"),
                        Screen::Review => t("Stats"),
                        Screen::Detail(_) | Screen::Title(_) => "",
                    };
                    if !own_heading {
                        ui.label(
                            RichText::new(label)
                                .size(16.0)
                                .family(theme::semibold())
                                .color(theme::text()),
                        );
                    }
                }
            }
            // The page's own numbers, leaving the right-hand buttons their room.
            theme::bar_stats(ui, 380.0);
            if self.screen == Screen::Tv && !snap.tv.channels.is_empty() {
                ui.add_space(10.0);
                let total = snap.tv.channels.len();
                let shown: usize = ui
                    .data_mut(|d| d.get_temp(egui::Id::NULL.with("tv-filtered-count")))
                    .unwrap_or(total);
                let count_text = if shown == total {
                    tf(format!("{total} channels"))
                } else {
                    tf(format!("{shown} of {total} channels"))
                };
                ui.label(RichText::new(count_text).size(13.0).color(theme::muted()));
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(MARGIN);
                if !player_page {
                    self.appearance_toggle(ui, snap);
                }
                if player_page
                    && let Screen::Title(id) = &self.screen
                    && let Some(show) =
                        snap.shows
                            .iter()
                            .find(|s| &s.id == id)
                            .cloned()
                            .or_else(|| {
                                self.launching
                                    .as_ref()
                                    .map(|l| launching_show_view(l, snap))
                            })
                {
                    let open_id = egui::Id::NULL.with(("watch-drawer-open", &show.id));
                    let tab_id = egui::Id::NULL.with(("watch-drawer-tab", &show.id));
                    let open: bool = ui
                        .data_mut(|d| d.get_temp(open_id))
                        .unwrap_or(show.is_series);
                    let tab: watch_view::DrawerTab =
                        ui.data_mut(|d| d.get_temp(tab_id)).unwrap_or_default();
                    let top_bar_btn = |label: String, active: bool| {
                        egui::Button::new(RichText::new(label).size(13.0).color(if active {
                            theme::text()
                        } else {
                            theme::muted()
                        }))
                        .fill(if active {
                            theme::surface_highest()
                        } else {
                            theme::surface()
                        })
                        .stroke(egui::Stroke::new(
                            1.0,
                            if active {
                                theme::text().gamma_multiply(0.18)
                            } else {
                                theme::border()
                            },
                        ))
                        .corner_radius(theme::RADIUS_SM)
                        .min_size(vec2(0.0, 30.0))
                    };
                    if show.is_series {
                        let ep_active = open && tab == watch_view::DrawerTab::Episodes;
                        let btn = top_bar_btn(
                            icons::with_label(Icon::PanelRight, t("Episodes")),
                            ep_active,
                        );
                        if ui
                            .add(btn)
                            .on_hover_text(t("Toggle episode drawer"))
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            ui.data_mut(|d| {
                                if ep_active {
                                    d.insert_temp(open_id, false);
                                } else {
                                    d.insert_temp(open_id, true);
                                    d.insert_temp(tab_id, watch_view::DrawerTab::Episodes);
                                }
                            });
                        }
                        ui.add_space(8.0);
                    }
                    if let Some(q) = show.quality.as_deref() {
                        let streams_active = open && tab == watch_view::DrawerTab::Streams;
                        let q_btn = top_bar_btn(q.to_owned(), streams_active);
                        let resp = ui
                            .add(q_btn)
                            .on_hover_text(t("Click to switch stream or quality"))
                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                        if resp.clicked() && show.title_id.is_some() {
                            ui.data_mut(|d| {
                                if streams_active {
                                    if show.is_series {
                                        d.insert_temp(tab_id, watch_view::DrawerTab::Episodes);
                                    } else {
                                        d.insert_temp(open_id, false);
                                    }
                                } else {
                                    d.insert_temp(open_id, true);
                                    d.insert_temp(tab_id, watch_view::DrawerTab::Streams);
                                }
                            });
                        }
                    }
                    return;
                }
                if theme::Btn::new(
                    &icons::with_label(Icon::Plus, t("Add Media")),
                    theme::Kind::Primary,
                )
                .size(theme::Size::Small)
                .show(ui)
                .on_hover_text(t("Add a magnet link, torrent URL or .torrent file"))
                .clicked()
                {
                    self.add_open = true;
                }
                ui.add_space(8.0);
                let offline_on = snap.settings.offline_mode;
                if theme::pill(
                    ui,
                    &icons::with_label(Icon::HardDrive, t("Offline")),
                    offline_on,
                )
                .on_hover_text(t(
                    "Travel / Offline Mode: show only titles ready on this device.",
                ))
                .clicked()
                {
                    self.send(Command::SetOfflineMode(!offline_on));
                }
            });
        });
    }

    pub(super) fn breadcrumb_link(ui: &mut egui::Ui, text: &str) -> egui::Response {
        let id = ui.scope_id().with(("breadcrumb", text));
        let prev_hover: bool = ui.data(|d| d.get_temp(id)).unwrap_or(false);
        let resp = ui
            .add(
                egui::Label::new(RichText::new(text).size(15.0).color(if prev_hover {
                    theme::text()
                } else {
                    theme::muted()
                }))
                .sense(egui::Sense::click()),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        ui.data_mut(|d| d.insert_temp(id, resp.hovered()));
        resp
    }

    pub(super) fn status_bar(
        ui: &mut egui::Ui,
        snap: &Snapshot,
        player_show: Option<&torrent::controller::ShowView>,
        player_shown: bool,
        actions: &mut Vec<Action>,
    ) {
        ui.horizontal_centered(|ui| {
            ui.add_space(20.0);
            // The player itself is the remote while it stands aside for the TV.
            let remote_shown = snap.cast.covers_player && player_shown;
            if snap.cast.active_device.is_some() && !remote_shown {
                cast_bar(ui, &snap.cast, actions);
                return;
            }
            if let Some(ls) = snap.loading_state.as_ref().filter(|s| {
                use torrent::controller::LoadingPhase;
                match s.phase {
                    LoadingPhase::Ready => player_show.is_none(),
                    // Nothing streams any more; the page says what went wrong.
                    LoadingPhase::Failed(_) => false,
                    _ => true,
                }
            }) {
                let left = tf(format!(
                    "Streaming · {} peers · {:.1} MiB/s",
                    ls.peers, ls.speed_mibps
                ));
                ui.label(RichText::new(left).size(12.0).color(theme::muted()));

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add_space(20.0);
                    let right = tf(format!(
                        "Buffer: {:.0}% · {:.0}s",
                        ls.buffer_pct, ls.elapsed_secs
                    ));
                    ui.label(RichText::new(right).size(12.0).color(theme::muted()));
                });
                return;
            }
            if let Some(show) = player_show {
                let ep = show.episodes.iter().find(|e| e.playing);
                let ready = ep.is_some_and(|e| e.size > 0 && e.downloaded >= e.size);
                let left = if ready {
                    t("Direct Play · Local Cache").to_owned()
                } else {
                    tf(format!(
                        "Streaming · {} peers · {:.1} MiB/s",
                        show.peers, show.down_mibps
                    ))
                };
                ui.label(RichText::new(left).size(12.0).color(theme::muted()));

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add_space(20.0);
                    let pct = ep.map_or(100.0, |e| {
                        if e.size == 0 {
                            100.0
                        } else {
                            #[expect(clippy::cast_precision_loss, reason = "percentage display")]
                            let p = (e.downloaded as f64 / e.size as f64 * 100.0).clamp(0.0, 100.0);
                            p
                        }
                    });
                    let right = tf(format!("Buffer: {pct:.0}% · {} seeders", show.seeders));
                    ui.label(RichText::new(right).size(12.0).color(theme::muted()));
                });
                return;
            }
            let total_bytes: u64 = snap.titles.iter().map(|t| t.bytes_on_disk).sum();
            let left = tf(format!(
                "Library: {} titles · {} cached locally",
                snap.titles.len(),
                theme::format_bytes(total_bytes)
            ));
            ui.label(RichText::new(left).size(12.0).color(theme::muted()));

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(20.0);
                credit(ui);
                if snap.settings.offline_mode || snap.auto_offline {
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new(t("Offline · playing what is on this computer"))
                            .size(12.0)
                            .color(theme::muted()),
                    );
                }
            });
        });
    }

    /// The phone button: a QR code that opens the whole library on any phone
    /// on this Wi-Fi.
    pub(super) fn phone_button(&mut self, ui: &mut egui::Ui, snap: &Snapshot) {
        let (rect, response) = ui.allocate_exact_size(vec2(34.0, 34.0), egui::Sense::click());
        let hover =
            ui.ctx()
                .animate_bool_with_time(response.id, response.hovered(), theme::HOVER_SECS);
        ui.painter().rect_filled(
            rect,
            theme::RADIUS_SM,
            theme::surface().lerp_to_gamma(theme::border(), hover),
        );
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            icons::icon(Icon::Smartphone),
            egui::FontId::proportional(17.0),
            theme::text(),
        );
        let home = &snap.home;
        let on_now = home.connected();
        let knocking = home.knocks.len();
        if on_now > 0 || knocking > 0 {
            // How many devices are on now, as a badge in the corner.
            let badge =
                egui::Rect::from_center_size(rect.right_top() + vec2(-3.0, 3.0), vec2(15.0, 15.0));
            ui.painter()
                .circle_filled(badge.center(), 7.5, theme::ACCENT);
            ui.painter().text(
                badge.center(),
                Align2::CENTER_CENTER,
                if knocking > 0 {
                    "!".to_owned()
                } else {
                    on_now.min(9).to_string()
                },
                egui::FontId::proportional(10.0),
                egui::Color32::WHITE,
            );
        }
        let hover_text = match (home.watching(), on_now) {
            _ if knocking > 0 => t("A device is asking to join").to_owned(),
            _ if !home.enabled => t("Watch on phones and TVs (off)").to_owned(),
            (0, 0) => t("Watch on phones and TVs").to_owned(),
            (0, n) => tf(format!("{n} on now")),
            (w, n) => tf(format!("{w} watching · {n} on now")),
        };
        let response = response
            .on_hover_text(hover_text)
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if response.clicked() && home.enabled {
            self.send(Command::OpenPhoneLibrary);
        }
        let mut open_settings = false;
        let mut sends = Vec::new();
        egui::Popup::menu(&response)
            .align(egui::RectAlign::TOP_START)
            .gap(8.0)
            .width(340.0)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                ui.set_width(340.0);
                open_settings = home_sharing_card(ui, snap, &mut sends);
            });
        for command in sends {
            self.send(command);
        }
        if open_settings {
            self.go(Screen::Together);
        }
    }

    /// A round gear button, lit while the Settings page is open.
    pub(super) fn settings_button(&self, ui: &mut egui::Ui) -> egui::Response {
        let (rect, response) = ui.allocate_exact_size(vec2(34.0, 34.0), egui::Sense::click());
        let active = self.screen == Screen::Settings;
        let hover =
            ui.ctx()
                .animate_bool_with_time(response.id, response.hovered(), theme::HOVER_SECS);
        let fill = if active {
            ACCENT.gamma_multiply(0.22)
        } else {
            theme::surface().lerp_to_gamma(theme::border(), hover)
        };
        ui.painter().rect_filled(rect, theme::RADIUS_SM, fill);
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            icons::icon(Icon::Settings),
            egui::FontId::proportional(17.0),
            if active { ACCENT } else { theme::text() },
        );
        response
            .on_hover_text(t("Settings"))
            .on_hover_cursor(egui::CursorIcon::PointingHand)
    }

    pub(super) fn empty_state(&mut self, ui: &mut egui::Ui, snap: &Snapshot) {
        ui.add_space((ui.available_height() * 0.25).max(40.0));
        ui.vertical_centered(|ui| {
            if !snap.ready {
                ui.spinner();
                ui.label(RichText::new(t("Starting…")).color(theme::muted()));
                return;
            }
            ui.label(icons::sized(Icon::Clapperboard, 64.0).color(ACCENT));
            ui.add_space(8.0);
            ui.label(
                RichText::new(t("Your library is empty"))
                    .size(28.0)
                    .strong(),
            );
            ui.label(
                RichText::new(t(
                    "Add a magnet link or a .torrent file, or drop one onto this window.",
                ))
                .size(15.0)
                .color(theme::muted()),
            );
            ui.add_space(16.0);
            if !snap.adding.is_empty() {
                let width = ui.available_width().min(420.0);
                // Links only: with no library there is no title to open or stop.
                super::home::adding(ui, snap, width, &mut Vec::new());
                ui.add_space(16.0);
            }
            ui.horizontal(|ui| {
                ui.add_space((ui.available_width() - 330.0).max(0.0) / 2.0);
                if theme::primary_button(ui, &icons::with_label(Icon::Plus, t("Add a title")))
                    .clicked()
                {
                    self.add_open = true;
                }
                if theme::secondary_button(ui, t("Search titles")).clicked() {
                    self.go(Screen::Search);
                }
            });
            ui.add_space(24.0);
            super::free_films::heading(ui);
            ui.add_space(8.0);
            let film = ui
                .horizontal(|ui| {
                    ui.add_space((ui.available_width() - 390.0).max(0.0) / 2.0);
                    super::free_films::buttons(ui)
                })
                .inner;
            if let Some(play) = film {
                let ctx = ui.ctx().clone();
                self.apply(&ctx, snap, play);
            }
        });
    }
}

/// A top-bar link: muted text, with a soft pill behind the page you are on.
pub(super) fn sidebar_nav_item(
    ui: &mut egui::Ui,
    icon: Icon,
    label: &str,
    count: Option<usize>,
    active: bool,
) -> egui::Response {
    let label = crate::ui::i18n::t(label);
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(vec2(width, 34.0), egui::Sense::click());
    let response = crate::ui::access::button(response, label);
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let hover = ui
        .ctx()
        .animate_bool_with_time(response.id, response.hovered(), theme::HOVER_SECS);
    if active {
        ui.painter()
            .rect_filled(rect, theme::RADIUS_SM, theme::surface_highest());
    } else if hover > 0.0 {
        ui.painter().rect_filled(
            rect,
            theme::RADIUS_SM,
            theme::surface().gamma_multiply(hover),
        );
    }
    let color = if active {
        theme::text()
    } else {
        theme::text_soft().lerp_to_gamma(theme::text(), hover)
    };
    let icon_color = if active && label == "Watchlist" {
        theme::warn()
    } else {
        color
    };
    ui.painter().text(
        egui::pos2(rect.left() + 10.0, rect.center().y),
        Align2::LEFT_CENTER,
        icons::icon(icon),
        egui::FontId::proportional(15.0),
        icon_color,
    );
    ui.painter().text(
        egui::pos2(rect.left() + 34.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(13.5),
        color,
    );
    if let Some(count) = count {
        ui.painter().text(
            egui::pos2(rect.right() - 10.0, rect.center().y),
            Align2::RIGHT_CENTER,
            count.to_string(),
            egui::FontId::monospace(11.5),
            theme::muted(),
        );
    }
    response
}

/// A back, forward or home button in the toolbar: a 32 px square that lights
/// up under the pointer, its icon faint while there is nowhere to go. Returns
/// whether it was clicked while enabled.
pub(super) fn nav_button(ui: &mut egui::Ui, icon: Icon, enabled: bool, tip: &str) -> bool {
    nav_response(ui, icon, enabled, tip).clicked() && enabled
}

/// The same button, for who needs to know where it is.
pub(super) fn nav_response(
    ui: &mut egui::Ui,
    icon: Icon,
    enabled: bool,
    tip: &str,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(32.0, 32.0), egui::Sense::click());
    let response = if enabled {
        response
            .on_hover_text(tip)
            .on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    };
    let hover = ui.ctx().animate_bool_with_time(
        response.id,
        enabled && response.hovered(),
        theme::HOVER_SECS,
    );
    if hover > 0.0 {
        ui.painter().rect_filled(
            rect,
            theme::RADIUS_SM,
            theme::wash(14).gamma_multiply(hover),
        );
    }
    let ink = if enabled {
        theme::text()
    } else {
        theme::muted().gamma_multiply(0.5)
    };
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        icons::icon(icon),
        egui::FontId::proportional(17.0),
        ink,
    );
    access::button(response, tip)
}

/// What a TV plays while the viewer does something else here, with its remote.
fn cast_bar(ui: &mut egui::Ui, cast: &torrent::controller::CastView, actions: &mut Vec<Action>) {
    use super::player_view::{PlayerAction, cast_jump, cast_toggle};
    use torrent::controller::CastControlAction;
    let device = cast
        .active_device
        .as_ref()
        .map_or("TV", |d| d.friendly_name.as_str());
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        ui.add_space(20.0);
        ui.spacing_mut().item_spacing.x = 4.0;
        let mut button = |icon: Icon, tip: &str, action: PlayerAction| {
            let text = RichText::new(icons::icon(icon))
                .size(15.0)
                .color(theme::text());
            let response = ui
                .add(
                    egui::Button::new(text)
                        .frame(false)
                        .min_size(egui::vec2(28.0, 18.0)),
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(tip);
            if super::access::button(response, tip).clicked() {
                actions.push(Action::Video(action));
            }
        };
        let control = PlayerAction::CastControl;
        button(
            Icon::Square,
            t("Stop casting"),
            control(CastControlAction::Stop),
        );
        button(
            Icon::Undo2,
            t("Watch it here instead"),
            PlayerAction::StopCast,
        );
        if cast.has_next {
            button(
                Icon::SkipForward,
                t("Next episode on TV"),
                control(CastControlAction::Next),
            );
        }
        button(
            Icon::RotateCw,
            t("Forward 10 seconds"),
            control(cast_jump(cast, 10.0)),
        );
        let (icon, tip) = if cast.paused {
            (Icon::Play, t("Play on TV"))
        } else {
            (Icon::Pause, t("Pause on TV"))
        };
        button(icon, tip, control(cast_toggle(cast)));
        button(
            Icon::RotateCcw,
            t("Back 10 seconds"),
            control(cast_jump(cast, -10.0)),
        );
        if let Some(volume) = cast.volume {
            let (icon, tip) = if volume.muted {
                (Icon::VolumeX, t("Turn the TV's sound on"))
            } else {
                (Icon::Volume2, t("Mute the TV"))
            };
            button(icon, tip, control(CastControlAction::Mute(!volume.muted)));
        }
        ui.add_space(8.0);
        let time = format!(
            "{} / {}",
            theme::format_time(cast.position_secs),
            theme::format_time(cast.duration_secs)
        );
        ui.label(RichText::new(time).size(12.0).color(theme::muted()));
        ui.add_space(12.0);
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            let detail = cast.detail.as_ref();
            let detail = detail.map(|d| format!("  {d}")).unwrap_or_default();
            let text = format!("{device}: {}{detail}", cast.title);
            let label = egui::Label::new(
                RichText::new(icons::with_label(Icon::Cast, &text))
                    .size(12.5)
                    .color(super::ACCENT),
            )
            .truncate();
            if !cast.covers_player {
                ui.add(label);
                return;
            }
            let tip = t("Open the remote");
            let response = ui
                .add(label.sense(egui::Sense::click()))
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(tip);
            if super::access::button(response, tip).clicked() {
                actions.push(Action::Video(PlayerAction::Expand));
            }
        });
    });
}

/// The version and who made Sajilo, opening its page on GitHub.
fn credit(ui: &mut egui::Ui) {
    let text = format!(
        "Sajilo {} · Developed by {}",
        crate::updater::VERSION,
        super::splash::DEVELOPER
    );
    let galley = ui.painter().layout_no_wrap(
        icons::with_label(Icon::ExternalLink, &text),
        egui::FontId::proportional(12.0),
        egui::Color32::PLACEHOLDER,
    );
    let (rect, response) = ui.allocate_exact_size(galley.size(), egui::Sense::click());
    let response = crate::ui::access::button(response, &text);
    let response = response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(t("Open Sajilo on GitHub"));
    let color = if response.hovered() {
        theme::text()
    } else {
        theme::muted()
    };
    ui.painter().galley(rect.min, galley, color);
    if response.clicked() {
        ui.ctx()
            .open_url(egui::OpenUrl::new_tab(super::PROJECT_URL));
    }
}
