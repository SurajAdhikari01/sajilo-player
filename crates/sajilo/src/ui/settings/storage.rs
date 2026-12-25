//! Settings: disk space, download schedule and seeding, folders, and backup
//! and sync.

use super::{
    ACCENT, Action, Command, Icon, RichText, Settings, Snapshot, Ui, divider, egui, icons, row,
    sized_field, stacked_row, theme,
};
use crate::ui::i18n::{t, tf};

#[expect(
    clippy::cast_precision_loss,
    reason = "storage usage bar fraction only needs display precision"
)]
pub(super) fn storage_usage_bar(
    ui: &mut Ui,
    draft: &Settings,
    snap: &Snapshot,
    actions: &mut Vec<Action>,
) {
    let used_bytes: u64 =
        snap.titles.iter().map(|t| t.bytes_on_disk).sum::<u64>() + snap.whisper.models_bytes;
    let used_text = theme::format_bytes(used_bytes);
    let limit_bytes = u64::from(draft.cache_limit_gb) * 1_000_000_000;
    let mut parts = Vec::new();
    if limit_bytes > 0 {
        parts.push(tf(format!(
            "{used_text} used of {} GB limit",
            draft.cache_limit_gb
        )));
    } else {
        parts.push(tf(format!("{used_text} used (no limit)")));
    }
    if snap.bytes_freed > 0 {
        parts.push(tf(format!(
            "saved {} total",
            theme::format_bytes(snap.bytes_freed)
        )));
    }
    if let Some(free) = snap.free_space {
        parts.push(tf(format!("{} free on disk", theme::format_bytes(free))));
    }
    let subtitle = parts.join(" · ");
    row(ui, t("Space used"), &subtitle, |ui| {
        if theme::Btn::new(
            &icons::with_label(Icon::Trash2, t("Free up space now")),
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
pub(super) fn space_limit(ui: &mut Ui, draft: &mut Settings) {
    row(
        ui,
        t("Limit"),
        t(
            "When downloads pass this, the ones you used least recently are deleted. Saved offline titles are never touched; progress is always kept.",
        ),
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

pub(super) fn schedule_and_seeding(ui: &mut Ui, draft: &mut Settings) {
    use torrent::library::{DownloadSchedule, SeedingPolicy};

    row(
        ui,
        t("Download schedule"),
        t(
            "Only download ahead in the background during these local hours (supports overnight windows like 23:00 -> 06:00).",
        ),
        |ui| {
            let mut scheduled = draft.download_schedule.is_some();
            if theme::switch(ui, &mut scheduled) {
                draft.download_schedule = scheduled.then_some(DownloadSchedule {
                    start_hour: 23,
                    end_hour: 6,
                });
            }
            if let Some(sched) = &mut draft.download_schedule {
                ui.label(RichText::new(t("From")).size(13.0).color(theme::muted()));
                hour_combo(ui, "sched-start", &mut sched.start_hour);
                ui.label(RichText::new(t("to")).size(13.0).color(theme::muted()));
                hour_combo(ui, "sched-end", &mut sched.end_hour);
            }
        },
    );
    divider(ui);
    row(
        ui,
        t("Pause on metered connections"),
        t("Hold background downloads when the OS reports a metered Wi-Fi or cellular link."),
        |ui| {
            theme::switch(ui, &mut draft.pause_on_metered);
        },
    );
    divider(ui);
    stacked_row(
        ui,
        t("Seeding policy"),
        t(
            "Automatically pause seeding finished torrents after reaching a share ratio or time limit.",
        ),
        |ui| {
            ui.horizontal_wrapped(|ui| {
                if theme::pill(
                    ui,
                    t("Off"),
                    matches!(draft.seeding_policy, SeedingPolicy::Off),
                )
                .clicked()
                {
                    draft.seeding_policy = SeedingPolicy::Off;
                }
                if theme::pill(
                    ui,
                    t("Until ratio"),
                    matches!(draft.seeding_policy, SeedingPolicy::UntilRatio(_)),
                )
                .clicked()
                    && !matches!(draft.seeding_policy, SeedingPolicy::UntilRatio(_))
                {
                    draft.seeding_policy = SeedingPolicy::UntilRatio(1.0);
                }
                if theme::pill(
                    ui,
                    t("For hours"),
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

pub(super) fn hour_combo(ui: &mut Ui, id_salt: &str, hour: &mut u8) {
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

pub(super) fn folders(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    use torrent::local::{Folder, FolderKind};
    row(
        ui,
        t("Your folders"),
        t(
            "Videos on this computer, a drive or a mounted network share (SMB, NFS) show up in your library with posters, like everything else. Sajilo never changes or deletes them.",
        ),
        |ui| {
            let label = if snap.scanning {
                t("Looking…")
            } else {
                t("Scan now")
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
            tf(format!(
                "{} · {} videos in {} titles · {}",
                folder.kind.name(),
                folder.videos,
                folder.titles,
                folder.path.display()
            ))
        } else {
            tf(format!(
                "Not connected: its titles stay until it is back · {}",
                folder.path.display()
            ))
        };
        row(ui, &name, &detail, |ui| {
            let remove = theme::Btn::new(t("Remove"), theme::Kind::Quiet)
                .size(theme::Size::Small)
                .show(ui)
                .on_hover_text(t(
                    "Its videos leave the library; the files stay where they are",
                ));
            if remove.clicked() {
                actions.push(Action::Send(Command::RemoveFolder(folder.path.clone())));
            }
        });
    }
    let kind_id = egui::Id::NULL.with("new-folder-kind");
    let mut kind: FolderKind = ui.data(|d| d.get_temp(kind_id)).unwrap_or_default();
    ui.horizontal(|ui| {
        ui.label(RichText::new(t("Holds")).size(12.5).color(theme::muted()));
        egui::ComboBox::from_id_salt("new-folder-kind")
            .selected_text(kind.name())
            .show_ui(ui, |ui| {
                for option in [FolderKind::Mixed, FolderKind::Series, FolderKind::Films] {
                    ui.selectable_value(&mut kind, option, option.name());
                }
            });
        let add = theme::Btn::new(
            &icons::with_label(Icon::FolderOpen, t("Add a folder…")),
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

pub(super) fn backup_and_sync_ui(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    let secrets_id = ui.make_persistent_id("backup_include_secrets");
    let mut include_secrets = ui.data_mut(|d| d.get_temp::<bool>(secrets_id).unwrap_or(false));

    row(
        ui,
        t("Backup & Restore"),
        t(
            "Save your library, add-ons and settings to a file, or merge one in. Add-on links are kept as they are, and some hold a debrid key: keep the file private.",
        ),
        |ui| {
            ui.checkbox(&mut include_secrets, t("Include tokens & API keys"));
            if theme::Btn::new(t("Export…"), theme::Kind::Secondary)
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
            if theme::Btn::new(t("Import…"), theme::Kind::Secondary)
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

pub(super) fn cloud_sync_row(ui: &mut Ui, actions: &mut Vec<Action>) {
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
        t("Encrypted Cloud Sync (GitHub Gist)"),
        t(
            "Encrypts your backup client-side with ChaCha20-Poly1305 and stores it in your own secret GitHub Gist.",
        ),
        |ui| {
            ui.vertical(|ui| {
                ui.horizontal_wrapped(|ui| {
                    sized_field(ui, &mut passphrase, t("Encryption passphrase"), true, 160.0);
                    sized_field(
                        ui,
                        &mut gist_token,
                        t("GitHub token (gist scope)"),
                        true,
                        175.0,
                    );
                    sized_field(
                        ui,
                        &mut gist_id,
                        t("Gist ID (blank to create)"),
                        false,
                        165.0,
                    );
                });
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if theme::Btn::new(t("Push"), theme::Kind::Primary)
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
                    if theme::Btn::new(t("Pull"), theme::Kind::Secondary)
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

pub(super) fn lan_sync_row(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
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
        t("LAN Device Sync (Wi-Fi)"),
        t(
            "Share progress, watchlist, and follows directly with another Sajilo device on your local network.",
        ),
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
                        if theme::Btn::new(t("Stop sharing"), theme::Kind::Secondary)
                            .size(theme::Size::Small)
                            .show(ui)
                            .clicked()
                        {
                            actions.push(Action::Send(Command::StopLanSync));
                        }
                    } else if theme::Btn::new(t("Share on Wi-Fi"), theme::Kind::Secondary)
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
                    if theme::Btn::new(t("Receive"), theme::Kind::Primary)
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
