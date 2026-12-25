//! Phones on home sharing: the sidebar card, join requests and device
//! rows, shared with Settings and Watch together.

use super::{
    ACCENT, Align2, Color32, Command, Frame, Icon, RichText, Snapshot, egui, icons, player_view,
    theme, vec2,
};
use crate::ui::i18n::{t, tf};

/// The link a phone scans from the player: home sharing's (which opens this
/// video), else the single-video web player's.
pub(super) fn phone_link(snap: &Snapshot) -> Option<&str> {
    snap.home
        .continue_url
        .as_deref()
        .or(snap.cast.watch_url.as_deref())
}

/// The phone popup: on or off, devices asking to join, the code, the
/// addresses, and who's on now. True when "Manage" was clicked.
pub(super) fn home_sharing_card(
    ui: &mut egui::Ui,
    snap: &Snapshot,
    sends: &mut Vec<Command>,
) -> bool {
    let home = &snap.home;
    let mut manage = false;
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(t("Watch on phones and TVs"))
                .size(16.0)
                .strong()
                .color(theme::text()),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let mut on = home.enabled;
            if theme::switch(ui, &mut on) {
                if on {
                    sends.push(Command::OpenPhoneLibrary);
                } else {
                    sends.push(Command::SetHomeSharing {
                        enabled: false,
                        guest: home.guest,
                        name: home.name.clone(),
                        ask_new_devices: home.ask_new_devices,
                    });
                }
            }
        });
    });
    if !home.enabled {
        ui.add_space(6.0);
        ui.label(
            RichText::new(
                t("Turn on to watch this library in any browser on your Wi-Fi: phones, tablets, TVs and other computers. Each person signs in with their profile, or as a guest."),
            )
            .size(12.5)
            .color(theme::muted()),
        );
        ui.add_space(6.0);
        return false;
    }
    for knock in &home.knocks {
        ui.add_space(6.0);
        if let Some(allow) = knock_row(ui, knock) {
            sends.push(Command::AnswerDevice {
                id: knock.id.clone(),
                allow,
            });
        }
    }
    ui.vertical_centered(|ui| {
        ui.add_space(10.0);
        let waiting_id = egui::Id::NULL.with("home-sharing-starting");
        let Some(pair) = home.pair_url.as_deref().filter(|_| home.running) else {
            let now = ui.input(|i| i.time);
            let since = ui.data_mut(|d| *d.get_temp_mut_or_insert_with(waiting_id, || now));
            if now - since < 12.0 && snap.cast.error.is_none() {
                ui.spinner();
                ui.label(
                    RichText::new(t("Starting…"))
                        .size(12.5)
                        .color(theme::muted()),
                );
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(500));
            } else {
                // Never spin for ever: say what went wrong and offer another go.
                let why = snap.cast.error.as_deref().unwrap_or_else(|| {
                    t("Another app may be using the network port, or the firewall blocked it.")
                });
                ui.label(
                    RichText::new(t("Couldn't start sharing"))
                        .size(13.5)
                        .strong()
                        .color(theme::text()),
                );
                ui.label(RichText::new(why).size(12.0).color(theme::muted()));
                ui.add_space(6.0);
                if theme::primary_button(ui, t("Try again")).clicked() {
                    ui.data_mut(|d| d.insert_temp(waiting_id, now));
                    sends.push(Command::OpenPhoneLibrary);
                }
            }
            return;
        };
        ui.data_mut(|d| d.remove::<f64>(waiting_id));
        player_view::qr_code(ui, pair, 300.0);
        ui.add_space(10.0);
        ui.label(
            RichText::new(tf(format!(
                "Scan with a phone's camera to watch as {}.",
                snap.active_profile.name
            )))
            .size(12.5)
            .color(theme::muted()),
        );
        ui.add_space(10.0);
    });
    if !home.running {
        return manage;
    }
    ui.label(
        RichText::new(t("Or open this on any device on your Wi-Fi"))
            .size(12.0)
            .color(theme::muted()),
    );
    ui.add_space(2.0);
    if let Some(url) = home.ip_url.as_deref() {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(url)
                    .size(13.5)
                    .monospace()
                    .color(theme::text()),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .small_button(icons::icon(Icon::Copy))
                    .on_hover_text(t("Copy"))
                    .clicked()
                {
                    ui.ctx().copy_text(url.to_owned());
                }
            });
        });
    }
    if home.ffmpeg_missing {
        ui.add_space(8.0);
        ui.label(
            RichText::new(if cfg!(target_os = "macos") {
                t("Phones need ffmpeg to play most videos. Install it with: brew install ffmpeg")
            } else {
                t("Phones need ffmpeg to play most videos. Install it and restart Sajilo.")
            })
            .size(12.0)
            .color(theme::warn()),
        );
    }
    ui.add_space(10.0);
    let on_now: Vec<_> = home.devices.iter().filter(|d| d.connected).collect();
    ui.label(
        RichText::new(if on_now.is_empty() {
            t("No devices on now").to_owned()
        } else {
            tf(format!("On now · {}", on_now.len()))
        })
        .size(12.0)
        .strong()
        .color(theme::muted()),
    );
    for device in on_now.iter().take(6) {
        device_row(ui, device);
    }
    for party in &home.parties {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(icons::icon(Icon::Users))
                    .size(15.0)
                    .color(ACCENT),
            );
            ui.vertical(|ui| {
                ui.label(
                    RichText::new(tf(format!("Watching together · {}", party.label)))
                        .size(12.5)
                        .color(theme::text()),
                );
                ui.label(
                    RichText::new(
                        party
                            .members
                            .iter()
                            .map(|m| m.name.as_str())
                            .collect::<Vec<_>>()
                            .join(", "),
                    )
                    .size(11.5)
                    .color(theme::muted()),
                );
            });
        });
    }
    ui.add_space(6.0);
    let others = home.devices.len() - on_now.len();
    ui.horizontal(|ui| {
        if others > 0 {
            ui.label(
                RichText::new(tf(format!("{others} more signed in")))
                    .size(12.0)
                    .color(theme::muted()),
            );
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if theme::secondary_button(ui, t("Manage")).clicked() {
                manage = true;
            }
        });
    });
    manage
}

/// A device asking to join, with Allow and Block.
pub fn knock_row(ui: &mut egui::Ui, knock: &torrent::controller::KnockView) -> Option<bool> {
    let mut answer = None;
    Frame::new()
        .fill(ACCENT.gamma_multiply(0.12))
        .corner_radius(theme::RADIUS_MD)
        .inner_margin(vec2(10.0, 8.0))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(icons::icon(Icon::Smartphone))
                        .size(16.0)
                        .color(ACCENT),
                );
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new(tf(format!("{} wants to join", knock.device)))
                            .size(13.0)
                            .strong()
                            .color(theme::text()),
                    );
                    ui.label(
                        RichText::new(format!("{} · {}", knock.address, ago(knock.at)))
                            .size(11.5)
                            .color(theme::muted()),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if theme::primary_button(ui, t("Allow")).clicked() {
                        answer = Some(true);
                    }
                    if theme::secondary_button(ui, t("Block")).clicked() {
                        answer = Some(false);
                    }
                });
            });
        });
    answer
}

/// How the join popup was answered.
pub(super) enum KnockAnswer {
    Allow,
    Block,
    Later,
}

/// A device asks to join: a card at the top of the window, over whatever is
/// on screen, video included.
pub(super) fn knock_card(
    ctx: &egui::Context,
    knock: &torrent::controller::KnockView,
    more: usize,
) -> Option<KnockAnswer> {
    let mut answer = None;
    egui::Area::new(egui::Id::NULL.with("knock-card"))
        .anchor(Align2::CENTER_TOP, vec2(0.0, 28.0))
        .order(egui::Order::Tooltip)
        .show(ctx, |ui| {
            Frame::new()
                .fill(theme::surface())
                .stroke(egui::Stroke::new(1.0, ACCENT.gamma_multiply(0.55)))
                .corner_radius(theme::RADIUS_LG)
                .inner_margin(vec2(20.0, 16.0))
                .shadow(egui::epaint::Shadow {
                    offset: [0, 10],
                    blur: 32,
                    spread: 0,
                    color: Color32::from_black_alpha(140),
                })
                .show(ui, |ui| {
                    ui.set_width(400.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 14.0;
                        Frame::new()
                            .fill(ACCENT.gamma_multiply(0.16))
                            .corner_radius(theme::RADIUS_LG)
                            .inner_margin(vec2(11.0, 9.0))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(icons::icon(Icon::Smartphone))
                                        .size(22.0)
                                        .color(ACCENT),
                                );
                            });
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 3.0;
                            ui.label(
                                RichText::new(tf(format!("{} wants to join", knock.device)))
                                    .size(16.0)
                                    .strong()
                                    .color(theme::text()),
                            );
                            ui.label(
                                RichText::new(tf(format!(
                                    "{} · asked {}",
                                    knock.address,
                                    ago(knock.at)
                                )))
                                .size(12.5)
                                .color(theme::muted()),
                            );
                        });
                    });
                    ui.add_space(10.0);
                    ui.label(
                        RichText::new(
                            t("Allow it to pick a profile and watch from this computer. Block keeps it out for good; you can unblock it in Settings, Home sharing."),
                        )
                        .size(12.5)
                        .color(theme::muted()),
                    );
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        if theme::primary_button(ui, t("Allow")).clicked() {
                            answer = Some(KnockAnswer::Allow);
                        }
                        if theme::secondary_button(ui, t("Block")).clicked() {
                            answer = Some(KnockAnswer::Block);
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if theme::secondary_button(ui, t("Later"))
                                .on_hover_text(t("It waits in Settings, Home sharing"))
                                .clicked()
                            {
                                answer = Some(KnockAnswer::Later);
                            }
                            if more > 0 {
                                ui.label(
                                    RichText::new(tf(format!("{more} more waiting")))
                                        .size(12.0)
                                        .color(theme::muted()),
                                );
                            }
                        });
                    });
                });
        });
    answer
}

/// An allowed or blocked device, with what can be done to it.
pub fn known_device_row(
    ui: &mut egui::Ui,
    device: &torrent::controller::KnownDeviceView,
) -> Option<torrent::home::gate::Verdict> {
    use torrent::home::gate::Verdict;
    let mut verdict = None;
    ui.horizontal(|ui| {
        let tint = if device.blocked {
            theme::muted()
        } else {
            ACCENT
        };
        ui.label(
            RichText::new(icons::icon(Icon::Smartphone))
                .size(15.0)
                .color(tint),
        );
        ui.vertical(|ui| {
            ui.label(
                RichText::new(&device.device)
                    .size(13.0)
                    .color(theme::text()),
            );
            let what = if device.blocked {
                t("Blocked")
            } else {
                t("Allowed")
            };
            ui.label(
                RichText::new(format!("{} · {what} {}", device.address, ago(device.at)))
                    .size(11.5)
                    .color(theme::muted()),
            );
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if theme::secondary_button(ui, t("Forget"))
                .on_hover_text(t("It must ask again next time"))
                .clicked()
            {
                verdict = Some(Verdict::Forget);
            }
            let (text, then) = if device.blocked {
                (t("Unblock"), Verdict::Allow)
            } else {
                (t("Block"), Verdict::Block)
            };
            if theme::secondary_button(ui, text).clicked() {
                verdict = Some(then);
            }
        });
    });
    verdict
}

/// One signed-in device: who, on what, doing what.
pub fn device_row(ui: &mut egui::Ui, device: &torrent::controller::DeviceView) {
    ui.horizontal(|ui| {
        let (dot, _) = ui.allocate_exact_size(vec2(26.0, 26.0), egui::Sense::hover());
        let fill = match (device.guest, device.avatar) {
            (true, _) | (_, None) => theme::border(),
            (false, Some(i)) => {
                super::theme::PROFILE_COLORS[usize::from(i) % super::theme::PROFILE_COLORS.len()]
            }
        };
        ui.painter().rect_filled(dot, 7.0, fill);
        ui.painter().text(
            dot.center(),
            Align2::CENTER_CENTER,
            device
                .name
                .chars()
                .next()
                .unwrap_or('?')
                .to_uppercase()
                .to_string(),
            egui::FontId::proportional(13.0),
            egui::Color32::WHITE,
        );
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.label(
                RichText::new(format!("{} · {}", device.name, device.device))
                    .size(13.0)
                    .color(theme::text()),
            );
            let doing = match &device.watching {
                Some(what) if device.duration_secs > 0.0 => format!(
                    "{} {what} · {} of {}",
                    if device.paused {
                        t("Paused")
                    } else {
                        t("Watching")
                    },
                    theme::format_time(device.position_secs),
                    theme::format_time(device.duration_secs),
                ),
                Some(what) => tf(format!("Watching {what}")),
                None if device.connected => t("Looking through the library").to_owned(),
                None => tf(format!("Last seen {}", ago(device.last_seen))),
            };
            ui.label(RichText::new(doing).size(11.5).color(theme::muted()));
        });
    });
}

/// "5 minutes ago", for a Unix time.
pub(super) fn ago(at: u64) -> String {
    let secs = torrent::library::now_secs().saturating_sub(at);
    match secs {
        0..60 => "just now".to_owned(),
        60..3600 => tf(format!("{} min ago", secs / 60)),
        3600..86_400 => tf(format!("{} h ago", secs / 3600)),
        _ => tf(format!("{} days ago", secs / 86_400)),
    }
}
