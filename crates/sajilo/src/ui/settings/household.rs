//! Settings: profiles, home sharing on phones, who may join, and the
//! blocked list.

use super::*;
use crate::ui::i18n::{t, tf};

pub(super) fn household_profiles(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    ui.add_space(6.0);
    ui.label(RichText::new(t("Household profiles")).size(15.0).strong());
    ui.label(
        RichText::new(t("Separate Continue Watching, Watchlist, and watched history while sharing downloads and sources."))
            .size(12.5)
            .color(theme::muted()),
    );
    ui.add_space(8.0);
    ui.horizontal_wrapped(|ui| {
        for p in &snap.household_profiles {
            let active = p.id == snap.active_profile.id;
            let label = if p.kids_safe {
                tf(format!("{} (Kids)", p.name))
            } else {
                p.name.clone()
            };
            if theme::pill(ui, &label, active).clicked() && !active {
                actions.push(Action::Send(Command::SwitchProfile(p.id.clone())));
            }
            if p.id != "default"
                && ui
                    .small_button(icons::icon(Icon::Trash2))
                    .on_hover_text(t("Delete profile"))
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
                .hint_text(t("New profile name (e.g. Kids)"))
                .desired_width(200.0),
        );
        ui.checkbox(
            &mut kids,
            t("Kids mode (only titles rated for children; no NSFW Live TV)"),
        );
        if theme::Btn::new(
            &icons::with_label(Icon::Plus, t("Add profile")),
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
pub(super) fn home_sharing(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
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
        t("Address"),
        t(
            "Open it in any browser on your Wi-Fi. Phones can also scan the code under the phone button at the bottom left.",
        ),
        |ui| {
            ui.vertical(|ui| {
                if let Some(url) = home.ip_url.as_deref() {
                    ui.horizontal(|ui| {
                        if ui
                            .small_button(icons::icon(Icon::Copy))
                            .on_hover_text(t("Copy"))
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
                t("Phones need ffmpeg to play most videos. Install it with: brew install ffmpeg")
            } else {
                t("Phones need ffmpeg to play most videos. Install it and restart Sajilo.")
            })
            .size(12.5)
            .color(theme::warn()),
        );
    }
    divider(ui);
    row(
        ui,
        t("Name"),
        "What devices show, and the address: “Living room” becomes living-room.local.",
        |ui| {
            let id = ui.make_persistent_id("home-sharing-name");
            let mut name = ui.data_mut(|d| {
                d.get_temp::<String>(id)
                    .unwrap_or_else(|| home.name.clone())
            });
            let field = ui.add(
                TextEdit::singleline(&mut name)
                    .hint_text(t("Sajilo"))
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
        t("Guests"),
        t(
            "Anyone on your Wi-Fi can watch without a profile. What they watch isn't saved to anyone's history.",
        ),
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
        t("Ask before new devices join"),
        "On: a device this computer hasn't seen asks first, and you allow it from a popup. Devices allowed before, and phones that scan the code on this screen, come straight in. Off: anyone on your Wi-Fi may join. Blocked devices stay out either way.",
        |ui| {
            let mut asking = ask;
            if theme::switch(ui, &mut asking) {
                send(actions, true, home.guest, home.name.clone(), asking);
            }
            if allowed > 0
                && theme::secondary_button(ui, t("Forget allowed"))
                    .on_hover_text(t("Every allowed device must ask again"))
                    .clicked()
            {
                actions.push(Action::Send(Command::ForgetDevices));
            }
        },
    );
    for knock in &home.knocks {
        ui.horizontal(|ui| {
            if let Some(allow) = super::super::knock_row(ui, knock) {
                actions.push(Action::Send(Command::AnswerDevice {
                    id: knock.id.clone(),
                    allow,
                }));
            }
        });
    }
    for (blocked, title, empty) in [
        (false, t("Allowed devices"), None),
        (
            true,
            t("Blocked devices"),
            Some(t(
                "None. A device you turn away lands here and never asks again until you unblock it.",
            )),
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
            if let Some(verdict) = super::super::known_device_row(ui, device) {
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
            t("Asks for its PIN.")
        } else {
            t("No PIN, so anyone on your Wi-Fi can use it. Set one from the profile menu.")
        };
        let finds = if profile.sharing.browse && profile.sharing.access.is_everything() {
            " Can find new movies and series, and this computer gets them."
        } else {
            " Watches only what's here."
        };
        let note = if profile.sharing.hidden {
            t("Only on this computer.").to_owned()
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
                    .checkbox(&mut browse, t("Finds new"))
                    .on_hover_text(t("Can search for movies and series on their device, and this computer gets them"))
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
            0 => t("No devices signed in yet").to_owned(),
            1 => "1 device signed in".to_owned(),
            n => tf(format!("{n} devices signed in")),
        })
        .size(14.0)
        .strong(),
    );
    ui.add_space(4.0);
    for device in &home.devices {
        ui.horizontal(|ui| {
            super::super::device_row(ui, device);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if theme::secondary_button(ui, t("Sign out")).clicked() {
                    actions.push(Action::Send(Command::SignOutDevice(device.id.clone())));
                }
            });
        });
        ui.add_space(2.0);
    }
}

/// A button saying what someone may see, opening a list to change it.
/// Returns the new choice when it changes.
pub(super) fn access_picker(
    ui: &mut Ui,
    salt: &str,
    current: &torrent::home::TitleAccess,
    titles: &[torrent::controller::TitleView],
) -> Option<torrent::home::TitleAccess> {
    use torrent::home::TitleAccess;
    let label = match current {
        TitleAccess::Everything => t("Sees everything").to_owned(),
        TitleAccess::Only(ids) if ids.len() == 1 => t("Sees 1 title").to_owned(),
        TitleAccess::Only(ids) => tf(format!("Sees {} titles", ids.len())),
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
                .checkbox(
                    &mut everything,
                    t("Everything, including what's added later"),
                )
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
                            ui.label(
                                RichText::new(t("The library is empty.")).color(theme::muted()),
                            );
                        }
                    });
            }
        });
    changed
}

/// Releases that stalled or were blocked from the stream picker, newest first,
/// each with an Unblock button.
pub(super) fn blocklist(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    ui.add_space(14.0);
    if snap.blocklist.is_empty() {
        ui.label(
            RichText::new(t(
                "Nothing blocked. Streams that stall are blocked here so Auto-Play skips them; \
                 right-click a stream in the picker to block it yourself.",
            ))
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
            super::super::stream_picker::episode_label,
        );
        row(
            ui,
            &blocked.name,
            &format!("{title} · {scope} · {}", blocked.reason),
            |ui| {
                if theme::secondary_button(ui, t("Unblock")).clicked() {
                    actions.push(Action::Send(Command::Unblock {
                        title: blocked.title_id.clone(),
                        key: blocked.key.clone(),
                    }));
                }
            },
        );
    }
}
