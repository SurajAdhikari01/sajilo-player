//! Settings: Stremio add-ons and the Stremio import.

use super::{
    ACCENT, Action, AddonView, AddonsView, Align, Command, Icon, Layout, RichText, Snapshot, Ui,
    chip, egui, hint, icons, sized_field, step_button, theme,
};
use crate::ui::i18n::{t, tf};

/// Stremio add-ons: install by manifest URL, then switch on and off, configure,
/// test, update or remove each one.
pub(super) fn addons(ui: &mut Ui, view: &AddonsView, actions: &mut Vec<Action>) {
    ui.add_space(14.0);
    ui.add(
        egui::Label::new(
            RichText::new(
                t("Add-ons that speak the Stremio add-on protocol add catalogs, details, streams and subtitles. Sajilo doesn't include any; paste the manifest URL of one you trust, or open a link a friend shared."),
            )
            .size(12.5)
            .color(theme::muted()),
        )
        .wrap(),
    );
    ui.add_space(10.0);
    let id = ui.scope_id().with("addon-install");
    // `was_installing` is `view.installing` as of the last frame. A finished install's
    // message stays in the view, so the box may only empty on the frame it finishes.
    let (mut url, mut allow_local, was_installing) = ui
        .data_mut(|d| d.get_temp::<(String, bool, bool)>(id))
        .unwrap_or_default();
    ui.horizontal(|ui| {
        let width = (ui.available_width() - 130.0).max(240.0);
        sized_field(ui, &mut url, t("The add-on's link"), false, width);
        let ready = !view.installing && !url.trim().is_empty();
        if theme::Btn::new(
            &icons::with_label(Icon::Download, t("Install")),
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
        t("It runs on this computer or my local network"),
    )
    .on_hover_text(t(
        "Off by default, so a pasted URL can't reach private services.",
    ));
    if view.installing {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(
                RichText::new(t("Reading the add-on…"))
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
        if *ok && was_installing {
            url.clear();
        }
    }
    ui.data_mut(|d| d.insert_temp(id, (url, allow_local, view.installing)));
    super::super::addon_link::share_block(ui, view);
    ui.add_space(10.0);
    for addon in &view.installed {
        egui::Frame::new()
            .fill(theme::wash(5))
            .corner_radius(theme::RADIUS_LG)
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
pub(in crate::ui) fn stremio_import_block(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    let email_id = egui::Id::NULL.with("stremio-import-email");
    let pass_id = egui::Id::NULL.with("stremio-import-pass");
    let file_err_id = egui::Id::NULL.with("stremio-import-file-err");
    let mut email = ui.data_mut(|d| d.get_temp::<String>(email_id).unwrap_or_default());
    let mut password = ui.data_mut(|d| d.get_temp::<String>(pass_id).unwrap_or_default());
    let mut file_err = ui.data_mut(|d| d.get_temp::<Option<String>>(file_err_id).flatten());

    ui.label(
        RichText::new(t("Coming from Stremio? Bring your addons and library."))
            .size(14.5)
            .strong()
            .color(theme::text()),
    );
    ui.add_space(2.0);
    hint(
        ui,
        t(
            "Your email and password are used once to fetch your add-ons and watch history, then discarded immediately.",
        ),
    );
    ui.add_space(8.0);
    ui.horizontal_wrapped(|ui| {
        sized_field(ui, &mut email, t("Stremio email"), false, 210.0);
        sized_field(ui, &mut password, t("Password"), true, 180.0);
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
            &icons::with_label(Icon::Upload, t("Import exported addons (.json)")),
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
                    file_err = Some(tf(format!("Could not read file: {err}")));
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

pub(super) fn addon_card(ui: &mut Ui, addon: &AddonView, busy: bool, actions: &mut Vec<Action>) {
    ui.horizontal(|ui| {
        ui.label(icons::sized(Icon::Puzzle, 22.0).color(ACCENT));
        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(&addon.name).size(15.0).strong());
                ui.label(RichText::new(format!("v{}", addon.version)).size(12.0).color(theme::muted()));
            });
            ui.label(RichText::new(&addon.host).size(11.5).color(theme::muted()))
                .on_hover_text(t("The full URL is kept private: it can hold the add-on's settings."));
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if step_button(ui, Icon::Trash2, !busy)
                .on_hover_text(t("Uninstall"))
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
            if theme::Btn::new(&icons::with_label(Icon::RefreshCw, t("Update")), theme::Kind::Secondary).enabled(!busy).show(ui).clicked()
            {
                actions.push(Action::Send(Command::UpdateAddon(addon.id.clone())));
            }
            if theme::Btn::new(&icons::with_label(Icon::PlugZap, t("Test")), theme::Kind::Secondary).enabled(!busy).show(ui).clicked()
            {
                actions.push(Action::Send(Command::TestAddon(addon.id.clone())));
            }
            if let Some(url) = &addon.configure_url
                && ui
                    .button(icons::with_label(Icon::Settings2, t("Configure")))
                    .on_hover_text(t("Opens the add-on's settings page in your browser. After saving there, install the new URL it gives you."))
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
                t("Needs configuring first: use Configure, then install the URL it gives you."),
            ))
            .size(12.0)
            .color(theme::warn()),
        );
    }
    if busy {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(
                RichText::new(t("Working…"))
                    .size(12.5)
                    .color(theme::muted()),
            );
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
