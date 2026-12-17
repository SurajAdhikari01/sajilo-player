//! Watch together: start a watch party from the computer, show one big code
//! for everyone to scan, and see which phones are on and what they watch.
//! Few choices on purpose; the details live in Settings, Home sharing.

use eframe::egui::{
    self, Align, Align2, Color32, FontId, Frame, Layout, Rect, RichText, Sense, TextEdit, Ui, pos2,
    vec2,
};
use torrent::controller::{Command, PartyPickView, PartyView, Snapshot};

use super::Action;
use super::icons::{self, Icon};
use super::theme::{self, ACCENT};

/// Picks shown before the list says "type to find more".
const PICKS_SHOWN: usize = 24;

/// Side of the join code, in points: big enough to scan from a sofa.
const QR_SIDE: f32 = 280.0;

pub fn show(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    let home = &snap.home;
    if !home.enabled {
        sharing_off(ui, actions);
        return;
    }
    summary(ui, snap);
    ui.add_space(14.0);
    let wide = ui.available_width() >= 860.0;
    if wide {
        ui.columns(2, |columns| {
            party_column(&mut columns[0], snap, actions);
            devices_column(&mut columns[1], snap, actions);
        });
    } else {
        party_column(ui, snap, actions);
        ui.add_space(18.0);
        devices_column(ui, snap, actions);
    }
}

/// Home sharing is off: one card and one button.
fn sharing_off(ui: &mut Ui, actions: &mut Vec<Action>) {
    ui.add_space(40.0);
    ui.vertical_centered(|ui| {
        ui.label(
            RichText::new(icons::icon(Icon::Users))
                .size(40.0)
                .color(theme::muted()),
        );
        ui.add_space(10.0);
        ui.label(
            RichText::new("Watch together on your Wi-Fi")
                .size(20.0)
                .strong()
                .color(theme::text()),
        );
        ui.add_space(6.0);
        ui.label(
            RichText::new(
                "Turn on sharing, and phones in your home can open your library, \
                 watch on their own, or join a watch party that stays in step.",
            )
            .size(13.5)
            .color(theme::muted()),
        );
        ui.add_space(16.0);
        if theme::primary_button(ui, "Turn on sharing").clicked() {
            actions.push(Action::Send(Command::OpenPhoneLibrary));
        }
    });
}

/// "3 connected · 2 watching · 1 party", as quiet chips.
fn summary(ui: &mut Ui, snap: &Snapshot) {
    let home = &snap.home;
    let parties = home.parties.len();
    let chips = [
        (Icon::Smartphone, format!("{} connected", home.connected())),
        (Icon::Tv, format!("{} watching", home.watching())),
        (
            Icon::Users,
            match parties {
                1 => "1 watch party".to_owned(),
                n => format!("{n} watch parties"),
            },
        ),
    ];
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        for (icon, text) in chips {
            Frame::new()
                .fill(theme::surface())
                .stroke(egui::Stroke::new(1.0, theme::border()))
                .corner_radius(theme::RADIUS_SM)
                .inner_margin(vec2(10.0, 6.0))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(format!("{}  {text}", icons::icon(icon)))
                            .size(13.0)
                            .color(theme::text()),
                    );
                });
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if let Some(url) = &home.local_url {
                ui.label(
                    RichText::new(url)
                        .size(12.5)
                        .monospace()
                        .color(theme::muted()),
                );
            }
        });
    });
}

fn section(ui: &mut Ui, title: &str) {
    ui.label(
        RichText::new(title)
            .size(16.0)
            .strong()
            .color(theme::text()),
    );
    ui.add_space(8.0);
}

fn party_column(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    let home = &snap.home;
    section(ui, "Watch party");
    if let Some(party) = home.parties.iter().find(|p| p.hosted_here) {
        hosted_party(ui, party, actions);
    } else {
        picker(ui, &home.party_picks, actions);
    }
    let others: Vec<&PartyView> = home.parties.iter().filter(|p| !p.hosted_here).collect();
    if !others.is_empty() {
        ui.add_space(16.0);
        section(ui, "Started on phones");
        for party in others {
            party_row(ui, party, actions);
        }
    }
    ui.add_space(12.0);
    ui.label(
        RichText::new(format!(
            "{}  Watch parties work only on this Wi-Fi for now: everyone must be on the same network as this computer.",
            icons::icon(Icon::Info)
        ))
        .size(12.0)
        .color(theme::muted()),
    );
}

/// The party this computer hosts: picture, state, the big code, and the
/// two buttons that matter.
fn hosted_party(ui: &mut Ui, party: &PartyView, actions: &mut Vec<Action>) {
    Frame::new()
        .fill(theme::surface())
        .stroke(egui::Stroke::new(1.0, theme::border()))
        .corner_radius(theme::RADIUS_LG)
        .inner_margin(16.0)
        .show(ui, |ui| {
            let width = ui.available_width();
            if let Some(url) = party.image.as_deref().and_then(crate::artwork::uri) {
                let (rect, _) = ui.allocate_exact_size(vec2(width, width * 0.32), Sense::hover());
                egui::Image::new(url)
                    .corner_radius(theme::RADIUS_MD)
                    .fit_to_exact_size(rect.size())
                    .paint_at(ui, rect);
                ui.painter().rect_filled(
                    Rect::from_min_max(pos2(rect.left(), rect.bottom() - 40.0), rect.max),
                    egui::CornerRadius {
                        nw: 0,
                        ne: 0,
                        sw: 10,
                        se: 10,
                    },
                    Color32::from_black_alpha(140),
                );
                ui.painter().text(
                    pos2(rect.left() + 12.0, rect.bottom() - 20.0),
                    Align2::LEFT_CENTER,
                    &party.label,
                    FontId::proportional(16.0),
                    Color32::WHITE,
                );
                ui.add_space(10.0);
            } else {
                ui.label(
                    RichText::new(&party.label)
                        .size(16.0)
                        .strong()
                        .color(theme::text()),
                );
            }
            let state = if party.paused {
                "Paused at"
            } else {
                "Playing ·"
            };
            let who = match party.members.len() {
                0 => "Nobody has joined yet".to_owned(),
                1 => format!("{} joined", party.members[0]),
                n => format!("{n} joined: {}", party.members.join(", ")),
            };
            ui.label(
                RichText::new(format!(
                    "{state} {}  ·  {who}  ·  code {}",
                    theme::format_time(party.position_secs),
                    party.id
                ))
                .size(13.0)
                .color(theme::muted()),
            );
            ui.add_space(12.0);
            if let Some(url) = &party.join_url {
                ui.vertical_centered(|ui| {
                    super::player_view::qr_code(ui, url, QR_SIDE.min(width));
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new("Everyone scans this with their phone's camera to join.")
                            .size(13.0)
                            .color(theme::muted()),
                    );
                });
            }
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                let (text, paused) = if party.paused {
                    ("Play for everyone", false)
                } else {
                    ("Pause for everyone", true)
                };
                if theme::primary_button(ui, text).clicked() {
                    actions.push(Action::Send(Command::SteerParty {
                        id: party.id.clone(),
                        paused,
                    }));
                }
                if theme::secondary_button(ui, "End party").clicked() {
                    actions.push(Action::Send(Command::EndParty(party.id.clone())));
                }
            });
        });
}

/// A party a phone started: what, who, and an end button.
fn party_row(ui: &mut Ui, party: &PartyView, actions: &mut Vec<Action>) {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(icons::icon(Icon::Users))
                .size(15.0)
                .color(ACCENT),
        );
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.label(RichText::new(&party.label).size(13.5).color(theme::text()));
            let state = if party.paused { "Paused" } else { "Playing" };
            ui.label(
                RichText::new(format!(
                    "{state} at {} · {}",
                    theme::format_time(party.position_secs),
                    party.members.join(", ")
                ))
                .size(11.5)
                .color(theme::muted()),
            );
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if theme::secondary_button(ui, "End").clicked() {
                actions.push(Action::Send(Command::EndParty(party.id.clone())));
            }
        });
    });
    ui.add_space(6.0);
}

/// Pick what to watch: what's next in each title, newest first, with a
/// search over every title.
fn picker(ui: &mut Ui, picks: &[PartyPickView], actions: &mut Vec<Action>) {
    if picks.is_empty() {
        ui.label(
            RichText::new(
                "Nothing on this computer to share yet. Videos you download or add show up here.",
            )
            .size(13.0)
            .color(theme::muted()),
        );
        return;
    }
    ui.label(
        RichText::new(
            "Pick what to watch. Everyone joins by scanning one code, and stays in step.",
        )
        .size(13.0)
        .color(theme::muted()),
    );
    ui.add_space(8.0);
    let id = egui::Id::NULL.with("together-search");
    let mut query = ui.data_mut(|d| d.get_temp::<String>(id).unwrap_or_default());
    ui.add(
        TextEdit::singleline(&mut query)
            .hint_text("Find a show or film")
            .desired_width(f32::INFINITY),
    );
    ui.data_mut(|d| d.insert_temp(id, query.clone()));
    ui.add_space(8.0);
    let needle = query.trim().to_lowercase();
    let shown: Vec<&PartyPickView> = picks
        .iter()
        .filter(|p| needle.is_empty() || p.title.to_lowercase().contains(&needle))
        .take(PICKS_SHOWN)
        .collect();
    if shown.is_empty() {
        ui.label(
            RichText::new("Nothing matches that.")
                .size(13.0)
                .color(theme::muted()),
        );
    }
    for pick in shown {
        if pick_row(ui, pick).clicked() {
            actions.push(Action::Send(Command::StartParty(pick.key.clone())));
        }
    }
}

/// One thing to watch: poster, name, episode, and "Start" on hover.
fn pick_row(ui: &mut Ui, pick: &PartyPickView) -> egui::Response {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(vec2(width, 60.0), Sense::click());
    let hovered = response.hovered();
    if hovered {
        ui.painter()
            .rect_filled(rect, theme::RADIUS_SM, theme::surface());
    }
    let poster = Rect::from_min_size(rect.min + vec2(6.0, 4.0), vec2(36.0, 52.0));
    if let Some(url) = pick.poster.as_deref().and_then(crate::artwork::uri) {
        egui::Image::new(url)
            .corner_radius(theme::RADIUS_SM)
            .paint_at(ui, poster);
    } else {
        ui.painter().rect_filled(poster, 4, theme::surface());
    }
    let left = poster.right() + 12.0;
    let has_episode = !pick.episode.is_empty();
    let name_y = if has_episode {
        rect.center().y - 9.0
    } else {
        rect.center().y
    };
    ui.painter().text(
        pos2(left, name_y),
        Align2::LEFT_CENTER,
        &pick.title,
        FontId::proportional(14.0),
        theme::text(),
    );
    if has_episode {
        ui.painter().text(
            pos2(left, rect.center().y + 10.0),
            Align2::LEFT_CENTER,
            &pick.episode,
            FontId::proportional(12.0),
            theme::muted(),
        );
    }
    if hovered {
        ui.painter().text(
            pos2(rect.right() - 12.0, rect.center().y),
            Align2::RIGHT_CENTER,
            format!("{}  Start party", icons::icon(Icon::Users)),
            FontId::proportional(13.0),
            ACCENT,
        );
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn devices_column(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    let home = &snap.home;
    let connected: Vec<_> = home.devices.iter().filter(|d| d.connected).collect();
    section(ui, &format!("Connected now · {}", connected.len()));
    if connected.is_empty() {
        ui.label(
            RichText::new(
                "No phones yet. Scan the code from the phone button in the top bar, \
                 or open the address above on any device on this Wi-Fi.",
            )
            .size(13.0)
            .color(theme::muted()),
        );
    }
    for device in &connected {
        super::device_row(ui, device);
        ui.add_space(6.0);
    }
    let earlier: Vec<_> = home.devices.iter().filter(|d| !d.connected).collect();
    if !earlier.is_empty() {
        ui.add_space(10.0);
        egui::CollapsingHeader::new(
            RichText::new(format!("Signed in before · {}", earlier.len()))
                .size(13.0)
                .color(theme::muted()),
        )
        .id_salt("together-earlier")
        .show(ui, |ui| {
            for device in earlier {
                super::device_row(ui, device);
                ui.add_space(6.0);
            }
        });
    }
    for knock in &home.knocks {
        ui.add_space(8.0);
        if let Some(allow) = super::knock_row(ui, knock) {
            actions.push(Action::Send(Command::AnswerDevice {
                id: knock.id.clone(),
                allow,
            }));
        }
    }
    ui.add_space(14.0);
    if theme::secondary_button(ui, "Sharing settings").clicked() {
        actions.push(Action::OpenSettings("Home sharing".to_owned()));
    }
}
