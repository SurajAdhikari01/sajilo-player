//! Banners, notices and toasts.

use super::{
    ACCENT, Action, Align2, Color32, Command, Duration, Frame, Icon, Instant, RichText, SajiloApp,
    Snapshot, ViewportCommand, ease, egui, error_fix, icons, theme, vec2,
};
use crate::ui::i18n::{t, tf};
use torrent::controller::Undo;

fn said() -> egui::Id {
    egui::Id::NULL.with("notices::said")
}

/// Shows `message` for a few seconds, for a page that has no other way to say
/// how something went.
pub fn say(ctx: &egui::Context, message: &str) {
    ctx.data_mut(|d| d.insert_temp(said(), message.to_owned()));
    ctx.request_repaint();
}

impl SajiloApp {
    /// Checks for a new version once on start, offers it in a card at the bottom
    /// left, and closes the app once it is installed so the new version can start.
    pub(super) fn update_banner(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        use crate::updater::{State, Updater, VERSION};
        if !self.updater.auto_checked && snap.ready {
            self.updater.auto_checked = true;
            if snap.settings.check_updates && Updater::auto_check_allowed() {
                self.updater.check(ctx);
            }
        }
        let state = self.updater.state();
        if state == State::Ready {
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        let shown = match &state {
            State::Available(_) => !self.updater.dismissed,
            State::Installing(_) => true,
            State::Failed { page_url, .. } => page_url.is_some() && !self.updater.dismissed,
            _ => false,
        };
        if !shown {
            return;
        }
        let mut install = None;
        egui::Area::new(egui::Id::NULL.with("sajilo-update"))
            .anchor(Align2::LEFT_BOTTOM, [20.0, -20.0])
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                Frame::new()
                    .fill(theme::surface())
                    .corner_radius(theme::RADIUS_XL)
                    .inner_margin(18)
                    .stroke((1.0, theme::wash(18)))
                    .shadow(egui::Shadow {
                        offset: [0, 8],
                        blur: 28,
                        spread: 0,
                        color: Color32::from_black_alpha(120),
                    })
                    .show(ui, |ui| {
                        ui.set_width(340.0);
                        ui.horizontal(|ui| {
                            ui.label(icons::sized(Icon::Sparkles, 20.0).color(ACCENT));
                            ui.vertical(|ui| match &state {
                                State::Available(release) => {
                                    ui.label(
                                        RichText::new(tf(format!("Sajilo {} is available", release.version)))
                                            .size(15.5)
                                            .strong(),
                                    );
                                    let note = release.manual.map_or_else(
                                        || tf(format!("You have {VERSION}. Updating takes a minute and restarts the app.")),
                                        |how| format!("You have {VERSION}. {how}"),
                                    );
                                    ui.add(egui::Label::new(RichText::new(note).size(12.5).color(theme::muted())).wrap());
                                    ui.add_space(10.0);
                                    ui.horizontal(|ui| {
                                        if release.manual.is_some() {
                                            if theme::Btn::new(t("Open release page"), theme::Kind::Primary)
                                                .size(theme::Size::Small)
                                                .show(ui)
                                                .clicked()
                                            {
                                                ui.ctx().open_url(egui::OpenUrl::new_tab(&release.page_url));
                                            }
                                        } else if theme::Btn::new(t("Update & restart"), theme::Kind::Primary)
                                            .size(theme::Size::Small)
                                            .show(ui)
                                            .clicked()
                                        {
                                            install = Some(release.clone());
                                        }
                                        let later = theme::Btn::new(t("Later"), theme::Kind::Quiet)
                                            .size(theme::Size::Small)
                                            .show(ui);
                                        if later.clicked() {
                                            self.updater.dismissed = true;
                                        }
                                        ui.hyperlink_to(RichText::new(t("What's new")).size(13.0), &release.page_url);
                                    });
                                }
                                State::Installing(release) => {
                                    ui.horizontal(|ui| {
                                        ui.spinner();
                                        ui.label(
                                            RichText::new(tf(format!("Installing Sajilo {}…", release.version)))
                                                .size(15.0)
                                                .strong(),
                                        );
                                    });
                                    ui.label(
                                        RichText::new(t("Sajilo will restart when it's ready."))
                                            .size(12.5)
                                            .color(theme::muted()),
                                    );
                                }
                                State::Failed { message, page_url } => {
                                    ui.label(RichText::new(t("Update failed")).size(15.0).strong());
                                    ui.add(
                                        egui::Label::new(RichText::new(message).size(12.5).color(theme::muted()))
                                            .wrap(),
                                    );
                                    ui.add_space(8.0);
                                    ui.horizontal(|ui| {
                                        if let Some(url) = page_url {
                                            ui.hyperlink_to(t("Download it yourself"), url);
                                        }
                                        if theme::Btn::new(t("Close"), theme::Kind::Quiet).size(theme::Size::Small).show(ui).clicked() {
                                            self.updater.dismissed = true;
                                        }
                                    });
                                }
                                _ => {}
                            });
                        });
                    });
            });
        if let Some(release) = install {
            self.updater.install(ctx, release);
        }
    }

    /// What the controller did for the viewer (failing over from a stalled
    /// stream), with Undo; it goes away after a while.
    pub(super) fn vpn_banner(&self, ctx: &egui::Context, snap: &Snapshot) {
        if !snap.vpn_paused {
            return;
        }
        let top_y = if self.fullscreen { 20.0 } else { 68.0 };
        egui::Area::new(egui::Id::NULL.with("sajilo-vpn-banner"))
            .anchor(Align2::CENTER_TOP, [0.0, top_y])
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                Frame::new()
                    .fill(theme::surface())
                    .corner_radius(theme::RADIUS_LG)
                    .inner_margin(egui::Margin::symmetric(14, 9))
                    .stroke((1.0, theme::error().linear_multiply(0.55)))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            ui.label(icons::sized(Icon::Shield, 15.0).color(theme::error()));
                            ui.label(
                                RichText::new(t("VPN is off: downloads paused"))
                                    .size(13.0)
                                    .color(theme::text()),
                            );
                        });
                    });
            });
    }

    pub(super) fn notice(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        let Some(notice) = &snap.notice else {
            return;
        };
        if self.notice_dismissed == Some(notice.id) {
            return;
        }
        if self.notice_seen.is_none_or(|(id, _)| id != notice.id) {
            self.notice_seen = Some((notice.id, Instant::now()));
        }
        if self
            .notice_seen
            .is_some_and(|(_, at)| at.elapsed() >= Duration::from_secs(20))
        {
            return;
        }
        let mut command = None;
        let top_y = if self.fullscreen { 20.0 } else { 68.0 };
        let age = self
            .notice_seen
            .map_or(0.0, |(_, at)| at.elapsed().as_secs_f32());
        let slide = ease((age / 0.2).clamp(0.0, 1.0));
        let remaining = (1.0 - age / 20.0).clamp(0.0, 1.0);
        let offset_x = (1.0 - slide).mul_add(28.0, -20.0);
        egui::Area::new(egui::Id::NULL.with("sajilo-notice"))
            .anchor(Align2::RIGHT_TOP, [offset_x, top_y])
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                ui.multiply_opacity(slide);
                let resp = Frame::new()
                    .fill(theme::surface_highest())
                    .corner_radius(theme::RADIUS_LG)
                    .inner_margin(vec2(14.0, 11.0))
                    .stroke((1.0, theme::border().lerp_to_gamma(theme::warn(), 0.28)))
                    .shadow(egui::Shadow {
                        offset: [0, 6],
                        blur: 18,
                        spread: 0,
                        color: Color32::from_black_alpha(110),
                    })
                    .show(ui, |ui| {
                        ui.set_max_width(400.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 10.0;
                            let (badge, _) =
                                ui.allocate_exact_size(vec2(28.0, 28.0), egui::Sense::hover());
                            ui.painter().rect_filled(
                                badge,
                                theme::RADIUS_SM,
                                theme::warn().gamma_multiply(0.16),
                            );
                            ui.painter().text(
                                badge.center(),
                                Align2::CENTER_CENTER,
                                icons::icon(Icon::RefreshCw),
                                egui::FontId::proportional(14.0),
                                theme::warn(),
                            );
                            ui.add(
                                egui::Label::new(
                                    RichText::new(tf(notice.text.clone()))
                                        .size(13.0)
                                        .color(theme::text()),
                                )
                                .wrap(),
                            );
                            if let Some(undo) = &notice.undo
                                && theme::pill(
                                    ui,
                                    &icons::with_label(Icon::Undo2, t("Undo")),
                                    false,
                                )
                                .clicked()
                            {
                                self.notice_dismissed = Some(notice.id);
                                command = Some(match undo {
                                    Undo::Block(title, key) => Command::Unblock {
                                        title: title.clone(),
                                        key: key.clone(),
                                    },
                                    Undo::Last => Command::UndoLast,
                                });
                            }
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(icons::icon(Icon::X))
                                            .size(13.0)
                                            .color(theme::muted()),
                                    )
                                    .frame(false),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                self.notice_dismissed = Some(notice.id);
                                command = Some(Command::DismissNotice);
                            }
                        });
                    })
                    .response;
                let bar_w = (resp.rect.width() - 24.0).max(0.0) * remaining;
                if bar_w > 1.0 {
                    let bar = egui::Rect::from_min_size(
                        egui::pos2(resp.rect.left() + 12.0, resp.rect.bottom() - 2.0),
                        vec2(bar_w, 2.0),
                    );
                    ui.painter()
                        .rect_filled(bar, 1.0, theme::warn().gamma_multiply(0.7));
                }
            });
        if let Some(command) = command {
            self.send(command);
        }
    }

    pub(super) fn toasts(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        if snap.last_error != self.last_error_seen {
            self.last_error_seen.clone_from(&snap.last_error);
            if let Some(error) = &snap.last_error {
                self.toast = Some((error.clone(), Instant::now()));
            }
        }
        if let Some(said) = ctx.data_mut(|d| d.remove_temp::<String>(said())) {
            self.toast = Some((said, Instant::now()));
        }
        let mpv_warning = (snap.ready
            && !snap.player_ready
            && snap.last_error.is_none()
            && !self.mpv_warning_dismissed)
            .then_some(t(
                "The video player didn't start: run `brew install mpv`, then restart Sajilo.",
            ));
        let toast = self
            .toast
            .as_ref()
            .filter(|(_, at)| at.elapsed() < Duration::from_secs(8))
            .map(|(t, _)| t.as_str());
        let Some(message) = toast.or(mpv_warning) else {
            return;
        };
        let mut dismiss = false;
        let mut fix_clicked = None;
        let top_y = if self.fullscreen {
            if snap.notice.is_some() { 78.0 } else { 20.0 }
        } else if snap.notice.is_some() {
            126.0
        } else {
            68.0
        };
        let age = self
            .toast
            .as_ref()
            .map_or(1.0, |(_, at)| at.elapsed().as_secs_f32());
        let slide = ease((age / 0.2).clamp(0.0, 1.0));
        let remaining = (1.0 - age / 8.0).clamp(0.0, 1.0);
        let offset_x = (1.0 - slide).mul_add(28.0, -20.0);
        let is_error = snap.last_error.as_deref() == Some(message) || mpv_warning == Some(message);
        let accent = if is_error { theme::error() } else { ACCENT };
        let icon = if is_error {
            Icon::CircleAlert
        } else {
            Icon::Info
        };
        egui::Area::new(egui::Id::NULL.with("sajilo-toast"))
            .anchor(Align2::RIGHT_TOP, [offset_x, top_y])
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                ui.multiply_opacity(slide);
                let resp = Frame::new()
                    .fill(theme::surface_highest())
                    .corner_radius(theme::RADIUS_LG)
                    .inner_margin(vec2(14.0, 11.0))
                    .stroke((1.0, theme::border().lerp_to_gamma(accent, 0.30)))
                    .shadow(egui::Shadow {
                        offset: [0, 6],
                        blur: 18,
                        spread: 0,
                        color: Color32::from_black_alpha(110),
                    })
                    .show(ui, |ui| {
                        ui.set_max_width(380.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 10.0;
                            let (badge, _) =
                                ui.allocate_exact_size(vec2(28.0, 28.0), egui::Sense::hover());
                            ui.painter().rect_filled(
                                badge,
                                theme::RADIUS_SM,
                                accent.gamma_multiply(0.16),
                            );
                            ui.painter().text(
                                badge.center(),
                                Align2::CENTER_CENTER,
                                icons::icon(icon),
                                egui::FontId::proportional(14.0),
                                accent,
                            );
                            ui.add(
                                egui::Label::new(
                                    RichText::new(message).size(13.0).color(theme::text()),
                                )
                                .wrap(),
                            );
                            if is_error && let Some((label, fix)) = error_fix::for_message(message)
                            {
                                ui.add_space(4.0);
                                if theme::Btn::new(label, theme::Kind::Secondary)
                                    .size(theme::Size::Chip)
                                    .show(ui)
                                    .clicked()
                                {
                                    fix_clicked = Some(fix);
                                }
                            }
                            ui.add_space(4.0);
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(icons::icon(Icon::X))
                                            .size(13.0)
                                            .color(theme::muted()),
                                    )
                                    .frame(false),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                dismiss = true;
                            }
                        });
                    })
                    .response;
                if toast.is_some() {
                    let bar_w = (resp.rect.width() - 24.0).max(0.0) * remaining;
                    if bar_w > 1.0 {
                        let bar = egui::Rect::from_min_size(
                            egui::pos2(resp.rect.left() + 12.0, resp.rect.bottom() - 2.0),
                            vec2(bar_w, 2.0),
                        );
                        ui.painter()
                            .rect_filled(bar, 1.0, accent.gamma_multiply(0.7));
                    }
                }
            });
        if dismiss || fix_clicked.is_some() {
            if toast.is_none() && mpv_warning.is_some() {
                self.mpv_warning_dismissed = true;
            }
            self.toast = None;
        }
        match fix_clicked {
            Some(error_fix::Fix::Settings(query)) => {
                self.apply(ctx, snap, Action::OpenSettings(query.to_owned()));
            }
            Some(error_fix::Fix::Go(screen)) => self.apply(ctx, snap, Action::Go(screen)),
            None => {}
        }
    }
}
