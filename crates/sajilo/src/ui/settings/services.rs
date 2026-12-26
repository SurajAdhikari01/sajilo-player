//! Settings: Live TV, media servers, VPN guard, trackers, anime, speech,
//! debrid and `MDBList`.

use super::{
    ACCENT, Action, Align, Color32, Command, Icon, Layout, RichText, Sense, Settings, Snapshot, Ui,
    chip, divider, egui, field, hint, icons, pos2, row, sized_field, stacked_row, step_button,
    theme, vec2,
};
use crate::ui::i18n::{t, tf};

pub(super) fn live_tv(
    ui: &mut Ui,
    draft: &mut Settings,
    snap: &Snapshot,
    actions: &mut Vec<Action>,
) {
    use torrent::iptv::IptvSource;

    let has_iptv_org = draft
        .iptv_sources
        .iter()
        .any(|s| matches!(s, IptvSource::IptvOrg));
    row(
        ui,
        t("Public directory"),
        t(
            "Free, publicly listed IPTV channels from iptv-org (only channels with working feeds appear).",
        ),
        |ui| {
            if has_iptv_org {
                if ui
                    .button(icons::with_label(Icon::Trash2, t("Remove iptv-org")))
                    .clicked()
                {
                    draft
                        .iptv_sources
                        .retain(|s| !matches!(s, IptvSource::IptvOrg));
                }
            } else if theme::primary_button(
                ui,
                &icons::with_label(Icon::Plus, t("Add iptv-org public directory")),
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
        t("Custom M3U / M3U8"),
        t("Add any M3U playlist URL or local .m3u file."),
        |ui| {
            ui.add(
                egui::TextEdit::singleline(&mut loc)
                    .hint_text(t("https://... or /path/to/list.m3u"))
                    .desired_width(240.0),
            );
            if theme::Btn::new("Browse…", theme::Kind::Secondary)
                .size(theme::Size::Small)
                .show(ui)
                .clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter(t("Playlists"), &["m3u", "m3u8"])
                    .pick_file()
            {
                loc = path.display().to_string();
            }
            let trimmed = loc.trim().to_owned();
            if theme::Btn::new(t("Add"), theme::Kind::Secondary)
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
        row(ui, source.label(), t("M3U playlist"), |ui| {
            if ui
                .button(icons::with_label(Icon::Trash2, t("Remove")))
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
        t("TV guide"),
        t(
            "What is on, and what follows. Playlists often bring their own; an XMLTV address or file here is used first.",
        ),
        |ui| {
            // Sent when it is left, not at every letter: each change is fetched.
            let id = egui::Id::NULL.with("iptv-guide-address");
            let mut address = ui
                .data(|d| d.get_temp::<String>(id))
                .unwrap_or_else(|| draft.iptv_guide.clone());
            let field = ui.add(
                egui::TextEdit::singleline(&mut address)
                    .hint_text(t("https://example.com/guide.xml.gz"))
                    .desired_width(300.0),
            );
            if field.has_focus() {
                ui.data_mut(|d| d.insert_temp(id, address));
            } else {
                ui.data_mut(|d| d.remove::<String>(id));
                if field.lost_focus() {
                    address.trim().clone_into(&mut draft.iptv_guide);
                }
            }
        },
    );
    divider(ui);
    row(
        ui,
        t("Include NSFW channels"),
        t("Show adult channels from iptv-org (off by default)."),
        |ui| {
            theme::switch(ui, &mut draft.iptv_show_nsfw);
        },
    );
    divider(ui);
    row(
        ui,
        t("Catalog"),
        &format!(
            "{} channels loaded, {} with a guide{}",
            snap.tv.channels.len(),
            snap.guide.channels.len(),
            if snap.tv.loading {
                " (refreshing…)"
            } else {
                ""
            }
        ),
        |ui| {
            if theme::Btn::new(
                &icons::with_label(Icon::RefreshCw, t("Refresh now")),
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

/// An API key row: a status chip, the key field and a link to get one.
/// Folders of the viewer's own videos: what each holds, and adding more.
pub(super) fn media_servers(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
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
        t("Media servers"),
        t(
            "Connect a Jellyfin, Emby, or Plex server to browse and direct-play its library alongside your own files.",
        ),
        |ui| {
            if !(snap.settings.servers.is_empty() && snap.settings.webdav_shares.is_empty())
                && theme::Btn::new(
                    &icons::with_label(Icon::RefreshCw, t("Sync now")),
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
    for server in &snap.settings.servers {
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
            t("Server name (optional)")
        } else {
            t("Username")
        };
        let pass_hint = if kind == ServerKind::Plex {
            "X-Plex-Token"
        } else {
            t("Password")
        };
        sized_field(ui, &mut username, user_hint, false, 120.0);
        sized_field(ui, &mut password, pass_hint, true, 120.0);
        let ready = !snap.servers_busy
            && !url.trim().is_empty()
            && (kind == ServerKind::Plex || !username.trim().is_empty())
            // Jellyfin and Emby accounts may have no password.
            && (kind != ServerKind::Plex || !password.trim().is_empty());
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
                ui.hyperlink_to(t("Sign in at plex.tv"), auth_url);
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
    for share in &snap.settings.webdav_shares {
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
        sized_field(ui, &mut wd_user, t("Username (optional)"), false, 130.0);
        sized_field(ui, &mut wd_pass, t("Password"), true, 120.0);
        if theme::Btn::new(t("Add WebDAV"), theme::Kind::Secondary)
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

pub(super) fn vpn_guard(
    ui: &mut Ui,
    draft: &mut Settings,
    snap: &Snapshot,
    actions: &mut Vec<Action>,
) {
    row(
        ui,
        t("Only download over"),
        t("Pause all torrent downloads automatically if this VPN interface goes down."),
        |ui| {
            let selected_label = draft
                .vpn_interface
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| t("Any interface (off)"));
            egui::ComboBox::from_id_salt("vpn-interface-select")
                .selected_text(selected_label)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(draft.vpn_interface.is_none(), t("Any interface (off)"))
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
                &icons::with_label(Icon::RefreshCw, t("Refresh")),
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
        t("SOCKS5 proxy"),
        "Optional socks5h:// proxy for torrent peers & trackers (no admin rights needed). Restart Sajilo after changing.",
        |ui| {
            ui.with_layout(Layout::top_down(Align::Max), |ui| {
                let has_auth = draft.socks5_proxy.contains('@');
                ui.add_sized(
                    [260.0, 28.0],
                    egui::TextEdit::singleline(&mut draft.socks5_proxy)
                        .hint_text(t("socks5h://127.0.0.1:1080"))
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
        t("Public trackers"),
        t(
            "Also ask well-known public trackers for peers, so streams start sooner. Private torrents are left alone. Restart Sajilo after changing.",
        ),
        |ui| {
            theme::switch(ui, &mut draft.public_trackers);
        },
    );
    divider(ui);
    vpn_ip_leak_row(ui, snap, actions);
}

pub(super) fn vpn_ip_leak_row(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    use torrent::vpn::IpCheckStatus;
    row(
        ui,
        t("Check for IP leak"),
        "Opt-in check: asks api.ipify.org for your visible public IP (and your SOCKS5 proxy IP if set).",
        |ui| {
            ui.with_layout(Layout::top_down(Align::Max), |ui| {
                let busy = matches!(snap.ip_check, IpCheckStatus::Checking);
                if theme::Btn::new(
                    &icons::with_label(
                        Icon::Shield,
                        if busy {
                            t("Checking...")
                        } else {
                            t("Check for IP leak")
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
                            (None, None) => {
                                t("No address came back. Try again in a moment.").to_owned()
                            }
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

/// The debrid service: which one, its token, and whether the token works.
pub(super) fn trackers_ui(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    let cid_id = egui::Id::NULL.with("trakt-cid");
    let csec_id = egui::Id::NULL.with("trakt-csec");
    let scid_id = egui::Id::NULL.with("simkl-cid");
    let mut trakt_cid = ui.data_mut(|d| d.get_temp::<String>(cid_id).unwrap_or_default());
    let mut trakt_sec = ui.data_mut(|d| d.get_temp::<String>(csec_id).unwrap_or_default());
    let mut simkl_cid = ui.data_mut(|d| d.get_temp::<String>(scid_id).unwrap_or_default());

    row(
        ui,
        t("Trackers (Trakt & Simkl)"),
        t(
            "What you watch, where you left off and your Watchlist, kept the same here and there. Syncs by itself, for the profile that connects it; never in private sessions or kids profiles.",
        ),
        |ui| {
            if (snap.trackers.trakt_connected || snap.trackers.simkl_connected)
                && theme::Btn::new(
                    &icons::with_label(Icon::RefreshCw, t("Sync now")),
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
        ui.label(RichText::new(t("Trakt:")).size(13.0).strong());
        if snap.trackers.trakt_connected {
            chip(ui, t("Connected"), theme::good());
            if theme::Btn::new(t("Disconnect"), theme::Kind::Secondary)
                .size(theme::Size::Small)
                .show(ui)
                .clicked()
            {
                actions.push(Action::Send(Command::DisconnectTrakt));
            }
        } else if let Some((code, url)) = &snap.trackers.trakt_code {
            ui.label(
                RichText::new(tf(format!("Code: {code}")))
                    .size(13.5)
                    .strong()
                    .color(ACCENT),
            );
            ui.hyperlink_to(t("Open Trakt"), url);
            if theme::Btn::new(t("Check now"), theme::Kind::Primary)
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
            if theme::Btn::new(t("Connect Trakt"), theme::Kind::Secondary)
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
        ui.label(RichText::new(t("Simkl:")).size(13.0).strong());
        if snap.trackers.simkl_connected {
            chip(ui, t("Connected"), theme::good());
            if theme::Btn::new(t("Disconnect"), theme::Kind::Secondary)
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
            ui.hyperlink_to(t("Open Simkl"), url);
            if theme::Btn::new(t("Check now"), theme::Kind::Primary)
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
            if theme::Btn::new(t("Connect Simkl"), theme::Kind::Secondary)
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
pub(super) fn anime_ui(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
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
        t("Anime lists (AniList & MyAnimeList)"),
        t(
            "Finished anime episodes move your list forward. Never in private sessions or kids profiles.",
        ),
        |_| {},
    );
    let services = [
        (
            "AniList",
            anime.anilist_connected,
            anime.anilist_url.as_deref(),
            t("Paste the token"),
        ),
        (
            "MyAnimeList",
            anime.mal_connected,
            anime.mal_url.as_deref(),
            t("Paste the address you were sent to"),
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
                chip(ui, t("Connected"), theme::good());
                if theme::Btn::new(t("Disconnect"), theme::Kind::Secondary)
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
                ui.hyperlink_to(tf(format!("Open {name}")), url);
                sized_field(ui, paste, paste_hint, true, 220.0);
                if theme::Btn::new(t("Finish"), theme::Kind::Primary)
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
                if theme::Btn::new(&tf(format!("Connect {name}")), theme::Kind::Secondary)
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
pub(super) fn speech_ui(
    ui: &mut Ui,
    draft: &mut Settings,
    snap: &Snapshot,
    actions: &mut Vec<Action>,
) {
    use torrent::transcribe::TranslatorKind;
    let whisper = &snap.whisper;
    row(
        ui,
        t("Subtitles from speech"),
        t(
            "Make subtitles on this computer from what is said, or straight into English. \
         Needs a speech model, downloaded only when you click.",
        ),
        |_| {},
    );
    if !whisper.available {
        hint(ui, t("This build doesn't include speech-to-text."));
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
                        RichText::new(tf(format!("Downloading {:.0}% of {size}", done * 100.0)))
                            .size(12.0)
                            .color(theme::muted()),
                    );
                }
                _ if model.downloaded => {
                    chip(ui, t("Downloaded"), theme::good());
                    if theme::Btn::new(t("Delete"), theme::Kind::Secondary)
                        .size(theme::Size::Small)
                        .show(ui)
                        .clicked()
                    {
                        actions.push(Action::Send(Command::DeleteWhisperModel(model.model)));
                    }
                }
                _ => {
                    if theme::Btn::new(&tf(format!("Download ({size})")), theme::Kind::Secondary)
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
        crate::ui::i18n::t("Translate subtitles"),
        crate::ui::i18n::t(
            "Into other languages through a service you run or pay for: your own LibreTranslate \
         server (hosted ones need a paid key) or a local Ollama.",
        ),
        |ui| {
            for (kind, label) in [
                (TranslatorKind::Off, crate::ui::i18n::t("Off")),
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
            sized_field(ui, &mut t.url, crate::ui::i18n::t("Address"), false, 220.0);
            sized_field(
                ui,
                &mut t.target,
                crate::ui::i18n::t("Language (e.g. es)"),
                false,
                120.0,
            );
            match t.kind {
                TranslatorKind::LibreTranslate => {
                    sized_field(
                        ui,
                        &mut t.api_key,
                        crate::ui::i18n::t("API key (if needed)"),
                        true,
                        180.0,
                    );
                }
                TranslatorKind::Ollama => {
                    sized_field(
                        ui,
                        &mut t.model,
                        crate::ui::i18n::t("Model (e.g. llama3.1)"),
                        false,
                        160.0,
                    );
                }
                TranslatorKind::Off => {}
            }
        });
        ui.add_space(8.0);
    }
}

pub(super) fn paint_qr_code(ui: &mut Ui, data: &str) {
    let Ok(code) = qrcode::QrCode::new(data.as_bytes()) else {
        return;
    };
    let width = code.width();
    let module = 3.0_f32;
    let pad = 6.0_f32;
    let total = (width as f32).mul_add(module, pad * 2.0);
    let (rect, _) = ui.allocate_exact_size(vec2(total, total), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, theme::RADIUS_XS, Color32::WHITE);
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

pub(super) fn debrid(ui: &mut Ui, draft: &mut Settings, snap: &Snapshot) {
    use torrent::debrid::Service;
    row(
        ui,
        "Debrid",
        t(
            "With a Real-Debrid, AllDebrid, Premiumize or TorBox account, releases the service already has start at once and seek instantly. Sajilo asks it alongside the torrent, and whichever is ready first plays.",
        ),
        |ui| {
            let name = draft.debrid_service.map_or_else(|| t("Off"), Service::name);
            egui::ComboBox::from_id_salt("debrid-service")
                .selected_text(name)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut draft.debrid_service, None, t("Off"));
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
        t(
            "Kept on this computer. Releases Sajilo adds to your account are taken back out after half a day.",
        ),
        |ui| {
            field(ui, &mut draft.debrid_token, t("Paste your API token"), true);
            ui.add_space(4.0);
            let (text, color) = match snap.debrid_status.as_deref() {
                _ if draft.debrid_token.trim().is_empty() => (t("Not set"), theme::muted()),
                Some(status) if status.starts_with("Signed in as") || status == "Signed in" => {
                    (status, theme::good())
                }
                Some(status) if status.starts_with("Checking") => (status, theme::muted()),
                Some(_) => (t("Not working"), theme::warn()),
                None => (t("Saved"), theme::muted()),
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
            RichText::new(t("Where is my token?"))
                .size(12.0)
                .color(theme::muted()),
        );
        ui.hyperlink_to(
            RichText::new(tf(format!("Open {}", service.name()))).size(12.0),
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
                sized_field(ui, &mut account.token, t("Backup API token"), true, 220.0);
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
            &icons::with_label(Icon::Plus, t("Add backup debrid account")),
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

pub(super) fn mdblist_lists_ui(ui: &mut Ui, lists: &mut Vec<torrent::mdblist::MdblistList>) {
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
        sized_field(ui, &mut new_name, t("Row title on Home"), false, 180.0);
        if theme::Btn::new(t("Add list"), theme::Kind::Secondary)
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

pub(super) fn key_row(ui: &mut Ui, title: &str, description: &str, key: &mut String, url: &str) {
    // A key this build already carries (TMDB in release builds) works with
    // the box left empty.
    let built_in = title == "TMDB" && torrent::metadata::tmdb_key("").is_some();
    let empty = key.trim().is_empty();
    row(ui, title, description, |ui| {
        field(
            ui,
            key,
            if built_in {
                t("Optional: your own key")
            } else {
                t("Paste your API key")
            },
            true,
        );
        ui.add_space(4.0);
        let (text, color) = match (empty, built_in) {
            (true, true) => (t("Built in"), theme::good()),
            (true, false) => (t("Not set"), theme::muted()),
            (false, _) => (t("Key added"), theme::good()),
        };
        chip(ui, text, color);
    });
    if built_in {
        ui.add_space(12.0);
        return;
    }
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(t("No key yet?"))
                .size(12.0)
                .color(theme::muted()),
        );
        ui.hyperlink_to(RichText::new(t("Get a free one")).size(12.0), url);
    });
    ui.add_space(12.0);
}
