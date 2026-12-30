//! Settings: the viewer's other devices, kept the same as this one.

use super::services::paint_qr_code;
use super::{
    ACCENT, Action, Align, Command, Icon, Id, Layout, LinkedDevice, RichText, Snapshot, Ui,
    divider, egui, entry_row, field, icons, row, theme, vec2,
};
use crate::ui::i18n::{t, tf};

pub(super) fn linked_devices(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    let linked = &snap.linked;
    entry_row(ui, Id::LinkedDevices, |ui| {
        if linked.code.is_some() {
            if theme::secondary_button(ui, t("Cancel")).clicked() {
                actions.push(Action::Send(Command::HideLinkCode));
            }
        } else if theme::primary_button(ui, t("Link a device")).clicked() {
            actions.push(Action::Send(Command::ShowLinkCode { sign_ins: false }));
        }
    });
    if let Some(url) = &linked.code {
        code(ui, url, linked.pin.as_deref(), actions);
    } else {
        type_pin(ui, linked.looking, actions);
    }
    if let Some(message) = &linked.message {
        ui.label(RichText::new(t(message)).size(12.5).color(theme::muted()));
        ui.add_space(6.0);
    }
    for device in &linked.devices {
        divider(ui);
        self::device(ui, device, actions);
    }
}

/// A PIN shown on another device, typed here.
fn type_pin(ui: &mut Ui, looking: bool, actions: &mut Vec<Action>) {
    let id = egui::Id::unique("link_pin_typed");
    let mut pin = ui.data_mut(|d| d.get_temp::<String>(id).unwrap_or_default());
    row(
        ui,
        t("Type a PIN"),
        t("The six digits another device shows"),
        |ui| {
            let ready = pin.chars().filter(char::is_ascii_digit).count() == 6 && !looking;
            let entered = ui.input(|i| i.key_pressed(egui::Key::Enter));
            let clicked = ui
                .add_enabled_ui(ready, |ui| theme::secondary_button(ui, t("Link")).clicked())
                .inner;
            field(ui, &mut pin, "000 000", false);
            if ready && (clicked || entered) {
                actions.push(Action::Send(Command::LinkWithPin(std::mem::take(&mut pin))));
            }
        },
    );
    ui.data_mut(|d| d.insert_temp(id, pin));
}

/// Six digits in two halves, easier to read across a room.
fn spaced(pin: &str) -> String {
    pin.split_at_checked(3)
        .map_or_else(|| pin.to_owned(), |(a, b)| format!("{a} {b}"))
}

fn code(ui: &mut Ui, url: &str, pin: Option<&str>, actions: &mut Vec<Action>) {
    // The link says whether sign-ins go along; changing that makes a new one.
    let mut sign_ins = url.contains("&s=1&");
    ui.horizontal(|ui| {
        paint_qr_code(ui, url);
        ui.add_space(14.0);
        ui.vertical(|ui| {
            ui.set_max_width(320.0);
            ui.label(
                RichText::new(t("Type this PIN on the other device, or scan the code"))
                    .size(14.0)
                    .strong()
                    .color(theme::text()),
            );
            if let Some(pin) = pin {
                ui.label(
                    RichText::new(spaced(pin))
                        .size(34.0)
                        .strong()
                        .color(theme::text()),
                );
            }
            ui.label(
                RichText::new(t(
                    "There: Sajilo, Settings, Linked devices. Both must be on the same Wi-Fi.",
                ))
                .size(12.5)
                .color(theme::muted()),
            );
            ui.add_space(8.0);
            if ui
                .checkbox(&mut sign_ins, t("Share my accounts and API keys too"))
                .changed()
            {
                actions.push(Action::Send(Command::ShowLinkCode { sign_ins }));
            }
            ui.add_space(8.0);
            if theme::Btn::new(
                &icons::with_label(Icon::Copy, t("Copy link")),
                theme::Kind::Secondary,
            )
            .size(theme::Size::Small)
            .show(ui)
            .clicked()
            {
                ui.ctx().copy_text(url.to_owned());
            }
        });
    });
    ui.add_space(10.0);
}

fn device(ui: &mut Ui, device: &LinkedDevice, actions: &mut Vec<Action>) {
    let status = match &device.playing {
        Some(playing) => tf(format!("Watching {}", what(playing))),
        None if device.here => t("Connected").to_owned(),
        None => tf(format!(
            "Last seen {}",
            crate::ui::devices::ago(device.met_at)
        )),
    };
    row(ui, &device.name, &status, |ui| {
        if theme::secondary_button(ui, t("Unlink")).clicked() {
            actions.push(Action::Send(Command::Unlink(device.id.clone())));
        }
        if torrent::linked::CARRY_ON
            && let Some(playing) = &device.playing
            && theme::primary_button(ui, t("Continue here")).clicked()
        {
            carry_on(device, playing, actions);
        }
    });
}

/// The title and episode in one line.
fn what(playing: &torrent::linked::Playing) -> String {
    if playing.episode.is_empty() {
        playing.name.clone()
    } else {
        format!("{} · {}", playing.name, playing.episode)
    }
}

fn carry_on(device: &LinkedDevice, playing: &torrent::linked::Playing, actions: &mut Vec<Action>) {
    actions.push(Action::Send(Command::TakeOver(device.id.clone())));
    actions.push(Action::ResumeTitle(playing.title_id.clone()));
}

/// On Home: what plays on another device, to go on with it here.
pub fn playing_elsewhere(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    for device in &snap.linked.devices {
        let Some(playing) = &device.playing else {
            continue;
        };
        egui::Frame::new()
            .fill(theme::surface())
            .corner_radius(theme::RADIUS_LG)
            .inner_margin(vec2(16.0, 12.0))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(icons::icon(Icon::Smartphone))
                            .size(18.0)
                            .color(ACCENT),
                    );
                    ui.add_space(8.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(
                            RichText::new(what(playing))
                                .size(14.0)
                                .strong()
                                .color(theme::text()),
                        );
                        ui.label(
                            RichText::new(tf(format!(
                                "{} is at {}",
                                device.name,
                                theme::format_time(playing.position)
                            )))
                            .size(12.5)
                            .color(theme::muted()),
                        );
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if theme::primary_button(ui, t("Continue here")).clicked() {
                            carry_on(device, playing, actions);
                        }
                    });
                });
            });
        ui.add_space(14.0);
    }
}
