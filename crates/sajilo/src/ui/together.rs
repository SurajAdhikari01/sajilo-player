//! Watch together: start a watch party from the computer, show one big code
//! for everyone to scan, play it here too in step, and see which phones are
//! on and what they watch. Few choices on purpose; the details live in
//! Settings, Home sharing.

use crate::ui::i18n::{t, tf};
use eframe::egui::{
    self, Align, Align2, Color32, FontId, Frame, Layout, Rect, RichText, Sense, Stroke, TextEdit,
    Ui, pos2, vec2,
};
use torrent::controller::{Command, PartyPickView, PartyView, PlayHere, Snapshot};

use super::Action;
use super::home::{columns_for, truncated};
use super::icons::{self, Icon};
use super::theme::{self, ACCENT, MARGIN};

/// Picks shown before the list says "type to find more".
const PICKS_SHOWN: usize = 24;

/// Side of the join code, in points: big enough to scan from a sofa.
const QR_SIDE: f32 = 236.0;

/// Width of the devices column beside the parties, when there's room.
const SIDE_W: f32 = 340.0;

/// Gap between columns and cards.
const GAP: f32 = 20.0;

/// Corner radius of this page's cards, as on Downloads.
const CARD_RADIUS: u8 = theme::RADIUS_LG;

/// Height of one thing to pick.
const PICK_H: f32 = 92.0;

pub fn show(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    let home = &snap.home;
    if home.enabled {
        let parties = home.parties.len();
        theme::publish_bar_stats(
            ui.ctx(),
            vec![
                (home.connected().to_string(), "connected".to_owned()),
                (home.watching().to_string(), "watching".to_owned()),
                (
                    parties.to_string(),
                    if parties == 1 { "party" } else { "parties" }.to_owned(),
                ),
            ],
        );
    }
    // A playing party's clock runs on screen.
    if home.parties.iter().any(|p| !p.paused) {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(500));
    }
    let width = 2.0f32.mul_add(-MARGIN, ui.available_width()).max(320.0);
    ui.add_space(28.0);
    ui.horizontal(|ui| {
        ui.add_space(MARGIN);
        ui.vertical(|ui| {
            ui.set_width(width);
            header(ui, snap, actions);
            ui.add_space(28.0);
            if !home.enabled {
                sharing_off(ui, actions);
                return;
            }
            if width >= 1040.0 {
                let main_w = width - SIDE_W - GAP;
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = GAP;
                    ui.vertical(|ui| {
                        ui.set_width(main_w);
                        parties(ui, snap, actions);
                    });
                    ui.vertical(|ui| {
                        ui.set_width(SIDE_W);
                        devices(ui, snap, actions);
                    });
                });
            } else {
                parties(ui, snap, actions);
                ui.add_space(28.0);
                devices(ui, snap, actions);
            }
        });
    });
    ui.add_space(48.0);
}

/// "Watch together" over where things stand, and the address and settings
/// on the right.
fn header(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    let home = &snap.home;
    let hosted = home.parties.iter().find(|p| p.hosted_here);
    let detail = if !home.enabled {
        t("Off on this computer").to_owned()
    } else if let Some(party) = hosted {
        let n = party.members.len();
        let people = if n == 1 { "person" } else { "people" };
        tf(format!("Party {} · {n} {people} joined", party.id))
    } else {
        match home.connected() {
            0 => t("On your Wi-Fi").to_owned(),
            1 => t("1 phone connected").to_owned(),
            n => tf(format!("{n} phones connected")),
        }
    };
    let heading = |ui: &mut Ui| theme::two_tone(ui, t("Watch together"), &detail, 40.0);
    let controls = |ui: &mut Ui| {
        if !home.enabled {
            return;
        }
        if let Some(url) = &home.ip_url {
            let copied_id = egui::Id::NULL.with("together-url-copied");
            let copied: Option<f64> = ui.data(|d| d.get_temp(copied_id));
            let just_copied = copied.is_some_and(|at| ui.input(|i| i.time) - at < 2.5);
            let label = if just_copied {
                icons::with_label(Icon::Check, t("Copied"))
            } else {
                icons::with_label(Icon::Copy, url.trim_start_matches("http://"))
            };
            if theme::Btn::new(&label, theme::Kind::Quiet)
                .show(ui)
                .on_hover_text(t("Open this on any phone on your Wi-Fi. Click to copy."))
                .clicked()
            {
                ui.ctx().copy_text(url.clone());
                // Read the clock first: `input` inside `data_mut` locks the
                // context twice and deadlocks the app.
                let now = ui.input(|i| i.time);
                ui.data_mut(|d| d.insert_temp(copied_id, now));
            }
            if just_copied {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(500));
            }
        }
        if theme::Btn::new(
            &icons::with_label(Icon::Settings, t("Sharing settings")),
            theme::Kind::Secondary,
        )
        .show(ui)
        .clicked()
        {
            actions.push(Action::OpenSettings("Home sharing".to_owned()));
        }
    };
    theme::header_row(ui, 900.0, heading, controls);
}

/// Home sharing is off: one message and one button.
fn sharing_off(ui: &mut Ui, actions: &mut Vec<Action>) {
    ui.add_space(40.0);
    ui.vertical_centered(|ui| {
        ui.label(icons::sized(Icon::Users, 40.0).color(theme::muted()));
        ui.add_space(10.0);
        ui.label(
            RichText::new(t("Watch together on your Wi-Fi"))
                .size(18.0)
                .strong()
                .color(theme::text()),
        );
        ui.add_space(4.0);
        ui.label(
            RichText::new(t(
                "Turn on sharing, and phones in your home can open your library, \
                 watch on their own, or join a watch party that stays in step.",
            ))
            .color(theme::muted()),
        );
        ui.add_space(14.0);
        if theme::Btn::new("Turn on sharing", theme::Kind::Primary)
            .size(theme::Size::Large)
            .show(ui)
            .clicked()
        {
            actions.push(Action::Send(Command::OpenPhoneLibrary));
        }
    });
}

/// A section's two-tone heading, as on Downloads.
fn section(ui: &mut Ui, heading: &str, detail: &str) {
    ui.horizontal(|ui| theme::two_tone(ui, heading, detail, 22.0));
    ui.add_space(14.0);
}

/// The party this computer is in, or what to start one with; then the
/// parties phones started.
fn parties(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    let home = &snap.home;
    let now = torrent::home::party::now_ms();
    if let Some(party) = home.parties.iter().find(|p| p.hosted_here) {
        hosted_party(ui, party, now, actions);
    } else {
        picker(ui, &home.party_picks, actions);
    }
    let others: Vec<&PartyView> = home.parties.iter().filter(|p| !p.hosted_here).collect();
    if !others.is_empty() {
        ui.add_space(28.0);
        let n = others.len();
        section(
            ui,
            t("Started on phones"),
            &tf(format!("{n} {}", if n == 1 { "party" } else { "parties" })),
        );
        for party in others {
            party_row(ui, party, now, actions);
            ui.add_space(10.0);
        }
    }
    ui.add_space(16.0);
    let same_network = icons::with_label(
        Icon::Info,
        "Watch parties work on this Wi-Fi only: everyone must be on the same network as this computer.",
    );
    theme::note(
        ui,
        0,
        RichText::new(same_network).size(12.5).color(theme::muted()),
    );
}

/// "Playing · 12:30" or "Paused at 12:30", for a party.
fn state_line(party: &PartyView, now: u64) -> String {
    let at = theme::format_time(party.position_at(now));
    if party.paused {
        if party.position_secs < 1.0 {
            t("Waiting to start").to_owned()
        } else {
            tf(format!("Paused at {at}"))
        }
    } else {
        tf(format!("Playing · {at}"))
    }
}

/// A small rounded tag, as on Following's cards.
fn tag(ui: &Ui, at: egui::Pos2, text: &str, fill: Color32, ink: Color32) -> Rect {
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), FontId::proportional(11.0), ink);
    let rect = Rect::from_min_size(at, galley.size() + vec2(16.0, 8.0));
    ui.painter().rect_filled(rect, theme::RADIUS_XS, fill);
    ui.painter().galley(rect.min + vec2(8.0, 4.0), galley, ink);
    rect
}

/// The party this computer is in: its picture and state, the big code,
/// who joined, and the buttons that matter.
fn hosted_party(ui: &mut Ui, party: &PartyView, now: u64, actions: &mut Vec<Action>) {
    section(ui, t("Your watch party"), &tf(format!("Code {}", party.id)));
    Frame::new()
        .fill(theme::surface())
        .corner_radius(CARD_RADIUS)
        .inner_margin(20.0)
        .show(ui, |ui| {
            let width = ui.available_width();
            let side_by_side = width >= 620.0;
            let code_w = QR_SIDE + 24.0;
            let info_w = if side_by_side {
                width - code_w - GAP
            } else {
                width
            };
            let info = |ui: &mut Ui, actions: &mut Vec<Action>| {
                ui.set_width(info_w);
                banner(ui, party, now, info_w);
                ui.add_space(16.0);
                members(ui, party);
                ui.add_space(18.0);
                controls(ui, party, actions, true);
            };
            if side_by_side {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = GAP;
                    ui.vertical(|ui| info(ui, actions));
                    ui.vertical(|ui| {
                        ui.set_width(code_w);
                        join_code(ui, party);
                    });
                });
            } else {
                info(ui, actions);
                ui.add_space(18.0);
                ui.vertical_centered(|ui| join_code(ui, party));
            }
        });
}

/// The party's picture with its name and state painted over the bottom.
fn banner(ui: &mut Ui, party: &PartyView, now: u64, width: f32) {
    let (rect, _) = ui.allocate_exact_size(
        vec2(width, (width * 0.42).clamp(150.0, 260.0)),
        Sense::hover(),
    );
    theme::cover_or_colors(
        ui,
        party.image.as_deref(),
        rect,
        rect.width() / rect.height(),
        8,
        theme::title_colors(&party.label),
    );
    let shade = Rect::from_min_max(pos2(rect.left(), rect.bottom() - 92.0), rect.max);
    theme::rounded_gradient(
        ui,
        shade,
        8,
        Color32::TRANSPARENT,
        Color32::from_black_alpha(200),
    );
    let (word, fill) = match (party.paused, party.position_secs < 1.0) {
        (true, true) => (t("WAITING"), theme::sunken()),
        (true, false) => (t("PAUSED"), theme::sunken()),
        (false, _) => (t("PLAYING"), ACCENT),
    };
    let ink = if party.paused {
        theme::text_soft()
    } else {
        Color32::WHITE
    };
    tag(ui, rect.min + vec2(14.0, 14.0), word, fill, ink);
    if party.watching_here {
        let galley = ui.painter().layout_no_wrap(
            icons::with_label(Icon::Monitor, t("IN STEP HERE")),
            FontId::proportional(11.0),
            Color32::WHITE,
        );
        let pill = Rect::from_min_size(
            pos2(
                rect.right() - 14.0 - galley.size().x - 16.0,
                rect.top() + 14.0,
            ),
            galley.size() + vec2(16.0, 8.0),
        );
        ui.painter()
            .rect_filled(pill, theme::RADIUS_XS, theme::GOOD_DEEP);
        ui.painter()
            .galley(pill.min + vec2(8.0, 4.0), galley, Color32::WHITE);
    }
    let text_w = rect.width() - 28.0;
    if let Some(name) = truncated(ui, &party.label, 20.0, Color32::WHITE, text_w) {
        ui.painter().galley(
            pos2(rect.left() + 14.0, rect.bottom() - 58.0),
            name,
            Color32::WHITE,
        );
    }
    ui.painter().text(
        pos2(rect.left() + 14.0, rect.bottom() - 16.0),
        Align2::LEFT_BOTTOM,
        state_line(party, now),
        FontId::proportional(13.5),
        Color32::from_white_alpha(210),
    );
}

/// Who's in the party, as small name chips.
fn members(ui: &mut Ui, party: &PartyView) {
    if party.members.is_empty() {
        ui.label(
            RichText::new(t(
                "Nobody has joined yet. Everyone scans the code with their phone's camera.",
            ))
            .size(13.5)
            .color(theme::muted()),
        );
        return;
    }
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        for (i, member) in party.members.iter().enumerate() {
            Frame::new()
                .fill(theme::sunken())
                .corner_radius(theme::RADIUS_LG)
                .inner_margin(egui::Margin {
                    left: 4,
                    right: 12,
                    top: 4,
                    bottom: 4,
                })
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let (dot, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
                    let colors = super::theme::PROFILE_COLORS;
                    ui.painter()
                        .rect_filled(dot, 11.0, colors[i % colors.len()]);
                    ui.painter().text(
                        dot.center(),
                        Align2::CENTER_CENTER,
                        member
                            .name
                            .chars()
                            .next()
                            .unwrap_or('?')
                            .to_uppercase()
                            .to_string(),
                        FontId::proportional(11.5),
                        Color32::WHITE,
                    );
                    let host = if member.name == party.host {
                        " · host"
                    } else {
                        ""
                    };
                    ui.label(
                        RichText::new(format!("{}{host}", member.name))
                            .size(13.0)
                            .color(theme::text()),
                    );
                    if !member.device.is_empty() {
                        ui.label(
                            RichText::new(&member.device)
                                .size(12.0)
                                .color(theme::muted()),
                        );
                    }
                });
        }
    });
}

/// Play or pause for everyone, watch here too, and end.
fn controls(ui: &mut Ui, party: &PartyView, actions: &mut Vec<Action>, big: bool) {
    let size = if big {
        theme::Size::Large
    } else {
        theme::Size::Small
    };
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        let (text, paused) = if party.paused {
            (icons::with_label(Icon::Play, t("Play for everyone")), false)
        } else {
            (
                icons::with_label(Icon::Pause, t("Pause for everyone")),
                true,
            )
        };
        if theme::Btn::new(&text, theme::Kind::Primary)
            .size(size)
            .show(ui)
            .clicked()
        {
            actions.push(Action::Send(Command::SteerParty {
                id: party.id.clone(),
                paused,
            }));
        }
        if party.watching_here {
            if theme::Btn::new(
                &icons::with_label(Icon::Monitor, t("Stop syncing here")),
                theme::Kind::Secondary,
            )
            .size(size)
            .show(ui)
            .on_hover_text(t("This computer stays in the party but plays on its own."))
            .clicked()
            {
                actions.push(Action::Send(Command::StopPartyHere));
            }
        } else if let Some(play) = &party.play_here
            && theme::Btn::new(
                &icons::with_label(Icon::Monitor, t("Watch on this computer")),
                theme::Kind::Secondary,
            )
            .size(size)
            .show(ui)
            .on_hover_text(t("Plays it here too, in step with everyone."))
            .clicked()
        {
            actions.push(Action::Send(Command::WatchPartyHere(party.id.clone())));
            actions.push(match play.clone() {
                PlayHere::Download { show, file_id } => Action::Play { show, file_id },
                PlayHere::File { title, key } => Action::PlayFile { title, key },
            });
        }
        let end = if party.hosted_here && party.members.is_empty() {
            t("Cancel party")
        } else {
            t("End for everyone")
        };
        if theme::Btn::new(end, theme::Kind::Danger)
            .size(size)
            .show(ui)
            .clicked()
        {
            actions.push(Action::Send(Command::EndParty(party.id.clone())));
        }
    });
}

/// The big code to scan, on white, with the code to type under it.
fn join_code(ui: &mut Ui, party: &PartyView) {
    let Some(url) = &party.join_url else {
        return;
    };
    ui.vertical_centered(|ui| {
        Frame::new()
            .fill(Color32::WHITE)
            .corner_radius(CARD_RADIUS)
            .inner_margin(4.0)
            .show(ui, |ui| super::player_view::qr_code(ui, url, QR_SIDE));
        ui.add_space(12.0);
        ui.label(
            RichText::new(icons::with_label(Icon::Smartphone, t("Scan to join")))
                .size(15.0)
                .strong()
                .color(theme::text()),
        );
        ui.add_space(2.0);
        ui.label(
            RichText::new(t(
                "Point a phone's camera at the code. Many can scan it at once.",
            ))
            .size(12.5)
            .color(theme::muted()),
        );
    });
}

/// A party a phone started: picture, what, who, and its buttons.
fn party_row(ui: &mut Ui, party: &PartyView, now: u64, actions: &mut Vec<Action>) {
    Frame::new()
        .fill(theme::surface())
        .corner_radius(CARD_RADIUS)
        .inner_margin(14.0)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 14.0;
                let (poster, _) = ui.allocate_exact_size(vec2(48.0, 72.0), Sense::hover());
                theme::cover_or_colors(
                    ui,
                    party.poster.as_deref(),
                    poster,
                    2.0 / 3.0,
                    6,
                    theme::title_colors(&party.label),
                );
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 3.0;
                    ui.add(
                        egui::Label::new(
                            RichText::new(&party.label)
                                .font(FontId::new(15.5, theme::semibold()))
                                .color(theme::text()),
                        )
                        .truncate(),
                    );
                    let who = match party.members.len() {
                        0 => String::new(),
                        1 => " · 1 watching".to_owned(),
                        n => format!(" · {n} watching"),
                    };
                    ui.label(
                        RichText::new(tf(format!(
                            "{} · led by {}{who} · code {}",
                            state_line(party, now),
                            party.host,
                            party.id
                        )))
                        .size(12.5)
                        .color(theme::muted()),
                    );
                    ui.add_space(6.0);
                    controls(ui, party, actions, false);
                });
            });
        });
}

/// Pick what to watch: what plays here now, then what's next in each
/// title, newest first, with a search over every title.
fn picker(ui: &mut Ui, picks: &[PartyPickView], actions: &mut Vec<Action>) {
    ui.horizontal(|ui| theme::two_tone(ui, t("Start a watch party"), "", 22.0));
    ui.add_space(4.0);
    // Under the heading, where it wraps: beside it, it pushed "Connected" out of the window.
    ui.add(
        egui::Label::new(
            RichText::new(t(
                "Pick something. Everyone scans one code and stays in step.",
            ))
            .size(14.0)
            .color(theme::muted()),
        )
        .wrap(),
    );
    ui.add_space(14.0);
    if picks.is_empty() {
        Frame::new()
            .fill(theme::surface())
            .corner_radius(CARD_RADIUS)
            .inner_margin(24.0)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.vertical_centered(|ui| {
                    ui.label(icons::sized(Icon::Film, 30.0).color(theme::muted()));
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new(t("Nothing on this computer to share yet"))
                            .size(15.0)
                            .strong()
                            .color(theme::text()),
                    );
                    ui.label(
                        RichText::new(t(
                            "Videos you download or add to your folders show up here.",
                        ))
                        .size(13.0)
                        .color(theme::muted()),
                    );
                    ui.add_space(14.0);
                    if theme::secondary_button(ui, t("Find something to watch")).clicked() {
                        actions.push(Action::Home);
                    }
                });
            });
        return;
    }
    let id = egui::Id::NULL.with("together-search");
    let mut query = ui.data_mut(|d| d.get_temp::<String>(id).unwrap_or_default());
    search_field(ui, id.with("field"), &mut query);
    ui.data_mut(|d| d.insert_temp(id, query.clone()));
    ui.add_space(14.0);
    let needle = query.trim().to_lowercase();
    let matching: Vec<&PartyPickView> = picks
        .iter()
        .filter(|p| needle.is_empty() || p.title.to_lowercase().contains(&needle))
        .collect();
    if matching.is_empty() {
        ui.label(
            RichText::new(t("Nothing matches that."))
                .size(13.5)
                .color(theme::muted()),
        );
        return;
    }
    let width = ui.available_width();
    let columns = columns_for(width + 12.0, 300.0, 3);
    #[expect(clippy::cast_precision_loss, reason = "1–3 columns")]
    let card_w = 12.0f32.mul_add(-(columns as f32 - 1.0), width) / columns as f32;
    let shown: Vec<&PartyPickView> = matching.iter().copied().take(PICKS_SHOWN).collect();
    for row in shown.chunks(columns) {
        let (rect, _) = ui.allocate_exact_size(vec2(width, PICK_H), Sense::hover());
        if !ui.is_rect_visible(rect.expand2(vec2(0.0, PICK_H))) {
            ui.add_space(12.0);
            continue;
        }
        for (i, pick) in row.iter().enumerate() {
            #[expect(clippy::cast_precision_loss, reason = "1–3 columns")]
            let left = (card_w + 12.0).mul_add(i as f32, rect.left());
            let card = Rect::from_min_size(pos2(left, rect.top()), vec2(card_w, PICK_H));
            if pick_card(ui, pick, card) {
                actions.push(Action::Send(Command::StartParty(pick.key.clone())));
            }
        }
        ui.add_space(12.0);
    }
    if matching.len() > PICKS_SHOWN {
        ui.label(
            RichText::new(tf(format!(
                "{} more. Type to find them.",
                matching.len() - PICKS_SHOWN
            )))
            .size(12.5)
            .color(theme::muted()),
        );
    }
}

/// The search box, styled like Settings' search.
fn search_field(ui: &mut Ui, id: egui::Id, query: &mut String) {
    let focused = ui.ctx().memory(|m| m.has_focus(id));
    Frame::new()
        .fill(theme::surface())
        .stroke(Stroke::new(
            1.0,
            if focused { ACCENT } else { theme::border() },
        ))
        .corner_radius(theme::RADIUS_MD)
        .inner_margin(egui::Margin::symmetric(14, 6))
        .show(ui, |ui| {
            ui.set_height(28.0);
            ui.horizontal_centered(|ui| {
                ui.label(icons::sized(Icon::Search, 15.0).color(theme::muted()));
                // Room for Clear only while it shows, so the box always ends
                // where the cards below it do.
                let clear_w = if query.is_empty() { 0.0 } else { 30.0 };
                let response = ui.add(
                    TextEdit::singleline(query)
                        .id(id)
                        .frame(Frame::NONE)
                        .align(Align2::LEFT_CENTER)
                        .hint_text(t("Find a movie or series"))
                        .font(FontId::proportional(14.5))
                        .desired_width(ui.available_width() - clear_w),
                );
                if response.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    query.clear();
                }
                if !query.is_empty()
                    && ui
                        .add(
                            egui::Button::new(icons::sized(Icon::X, 14.0).color(theme::muted()))
                                .frame(false),
                        )
                        .on_hover_text(t("Clear"))
                        .clicked()
                {
                    query.clear();
                }
            });
        });
}

/// One thing to watch, as a card: poster, name, episode, and "Start party"
/// on hover. Returns whether it was clicked.
fn pick_card(ui: &Ui, pick: &PartyPickView, rect: Rect) -> bool {
    let response = ui
        .interact(
            rect,
            ui.scope_id().with(("party-pick", &pick.key)),
            Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let response = crate::ui::access::button(response, &pick.title);
    let hover = ui.ctx().animate_bool_with_time(
        response.id,
        response.hovered() || response.has_focus(),
        theme::HOVER_SECS,
    );
    if pick.playing {
        theme::rose_panel(ui, rect, CARD_RADIUS);
    } else {
        ui.painter().rect_filled(
            rect,
            CARD_RADIUS,
            theme::surface().lerp_to_gamma(theme::surface_hover(), hover),
        );
    }
    if hover > 0.0 {
        ui.painter().rect_stroke(
            rect,
            CARD_RADIUS,
            Stroke::new(1.0, theme::border().gamma_multiply(hover)),
            egui::StrokeKind::Inside,
        );
    }
    let inner = rect.shrink(12.0);
    let poster = Rect::from_min_size(inner.min, vec2(inner.height() * 2.0 / 3.0, inner.height()));
    theme::cover_or_colors(
        ui,
        pick.poster.as_deref(),
        poster,
        2.0 / 3.0,
        6,
        theme::title_colors(&pick.title),
    );
    let left = poster.right() + 14.0;
    let text_w = (inner.right() - left).max(40.0);
    let mut y = inner.top() + 2.0;
    if pick.playing {
        let pill = tag(ui, pos2(left, y), t("PLAYING HERE"), ACCENT, Color32::WHITE);
        y = pill.bottom() + 6.0;
    }
    if let Some(name) = truncated(ui, &pick.title, 15.5, theme::text(), text_w) {
        let h = name.size().y;
        ui.painter().galley(pos2(left, y), name, theme::text());
        y += h + 2.0;
    }
    let sub = if pick.playing {
        t("Starts from where it is here").to_owned()
    } else if pick.episode.is_empty() {
        t("Movie").to_owned()
    } else {
        pick.episode.clone()
    };
    // "Start party" shows on hover, under the last line where there is room and
    // in its place under "Playing here", where there is none.
    let ink = if pick.playing {
        theme::muted().gamma_multiply(1.0 - hover)
    } else {
        theme::muted()
    };
    if let Some(line) = truncated(ui, &sub, 12.5, ink, text_w) {
        ui.painter().galley(pos2(left, y), line, ink);
    }
    if hover > 0.0 {
        let ink = ACCENT.gamma_multiply(hover);
        ui.painter().text(
            pos2(left, inner.bottom()),
            Align2::LEFT_BOTTOM,
            icons::with_label(Icon::Users, t("Start party")),
            FontId::proportional(13.0),
            ink,
        );
    }
    response.clicked()
}

/// The phones: connected now, asking to join, and signed in before.
fn devices(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    let home = &snap.home;
    let connected: Vec<_> = home.devices.iter().filter(|d| d.connected).collect();
    section(ui, t("Connected"), &tf(format!("{} now", connected.len())));
    Frame::new()
        .fill(theme::surface())
        .corner_radius(CARD_RADIUS)
        .inner_margin(18.0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            for knock in &home.knocks {
                if let Some(allow) = super::knock_row(ui, knock) {
                    actions.push(Action::Send(Command::AnswerDevice {
                        id: knock.id.clone(),
                        allow,
                    }));
                }
                ui.add_space(10.0);
            }
            if connected.is_empty() {
                ui.label(icons::sized(Icon::Smartphone, 22.0).color(theme::muted()));
                ui.add_space(6.0);
                ui.label(
                    RichText::new(t("No phones yet"))
                        .size(14.5)
                        .strong()
                        .color(theme::text()),
                );
                let how = home.ip_url.as_deref().map_or_else(
                    || {
                        t("Scan a party's code, or use the phone button at the bottom of the sidebar.")
                            .to_owned()
                    },
                    |url| {
                        tf(format!(
                            "Scan a party's code, use the phone button at the bottom of the sidebar, or open {url} on a phone on this Wi-Fi."
                        ))
                    },
                );
                ui.label(
                    RichText::new(how)
                    .size(13.0)
                    .color(theme::muted()),
                );
            }
            for device in &connected {
                super::device_row(ui, device);
                ui.add_space(10.0);
            }
            let earlier: Vec<_> = home.devices.iter().filter(|d| !d.connected).collect();
            if !earlier.is_empty() {
                ui.add_space(6.0);
                ui.separator();
                ui.add_space(4.0);
                egui::CollapsingHeader::new(
                    RichText::new(tf(format!("Signed in before · {}", earlier.len())))
                        .size(13.0)
                        .color(theme::muted()),
                )
                .id_salt("together-earlier")
                .show(ui, |ui| {
                    for device in earlier {
                        super::device_row(ui, device);
                        ui.add_space(8.0);
                    }
                });
            }
        });
    ui.add_space(12.0);
    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
        ui.label(
            RichText::new(t("Everyone signs in as the profile in use here."))
                .size(12.0)
                .color(theme::muted()),
        );
    });
}
