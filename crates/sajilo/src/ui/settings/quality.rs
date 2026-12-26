//! Settings: quality profiles, their resolutions and rules.

use super::{
    Color32, Icon, QualityProfile, RichText, Ui, divider, egui, field, hint, icons, row,
    sized_field, stacked_row, step_button, theme,
};
use crate::ui::i18n::t;

/// A titled card holding rows.
/// Resolutions a profile can list.
pub(super) const RESOLUTIONS: [&str; 4] = ["2160p", "1080p", "720p", "480p"];

/// The quality profiles: one to edit at a time, picked from a row of pills.
pub(super) fn profiles(ui: &mut Ui, list: &mut Vec<QualityProfile>) {
    use torrent::planner::DEFAULT_PROFILE;
    if !list.iter().any(|p| p.id == DEFAULT_PROFILE) {
        list.insert(0, QualityProfile::default());
    }
    let editing_id = ui.scope_id().with("editing-profile");
    let mut editing: String = ui
        .data_mut(|d| d.get_temp(editing_id))
        .filter(|id: &String| list.iter().any(|p| &p.id == id))
        .unwrap_or_else(|| DEFAULT_PROFILE.to_owned());
    ui.add_space(12.0);
    hint(
        ui,
        t(
            "Which releases a title accepts and how they are ordered. Titles use the default profile unless you pick another on their page.",
        ),
    );
    ui.add_space(8.0);
    ui.horizontal_wrapped(|ui| {
        for profile in list.iter() {
            if theme::pill(ui, &profile.name, profile.id == editing).clicked() {
                editing.clone_from(&profile.id);
            }
        }
        for preset in QualityProfile::presets() {
            let has = list.iter().any(|p| p.id == preset.id);
            if !has && theme::pill(ui, &format!("+ {}", preset.name), false).clicked() {
                editing.clone_from(&preset.id);
                list.push(preset);
            }
        }
        if theme::pill(ui, &icons::with_label(Icon::Plus, t("New profile")), false).clicked() {
            let millis = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_millis());
            let profile = QualityProfile {
                id: format!("profile-{millis}"),
                name: format!("Profile {}", list.len() + 1),
                ..QualityProfile::default()
            };
            editing.clone_from(&profile.id);
            list.push(profile);
        }
    });
    ui.add_space(6.0);
    let delete = list
        .iter_mut()
        .find(|p| p.id == editing)
        .is_some_and(|profile| profile_editor(ui, profile));
    if delete {
        list.retain(|p| p.id != editing);
        DEFAULT_PROFILE.clone_into(&mut editing);
    }
    ui.data_mut(|d| d.insert_temp(editing_id, editing));
}

/// Plain names for the resolutions, beside their technical ones.
pub(super) fn resolution_name(resolution: &str) -> &'static str {
    match resolution {
        "2160p" => "4K",
        "1080p" => "Full HD",
        "720p" => "HD",
        "480p" => "SD",
        _ => "",
    }
}

/// What one row of the resolution list asked for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum ResolutionEdit {
    Up(usize),
    Down(usize),
    Toggle(&'static str),
}

/// Applies a change from the resolution list: moves a chosen one up or down,
/// or switches one on (to the bottom of the chosen ones) or off.
pub(super) fn edit_resolutions(chosen: &mut Vec<String>, edit: ResolutionEdit) {
    match edit {
        ResolutionEdit::Up(index) if index > 0 && index < chosen.len() => {
            chosen.swap(index - 1, index);
        }
        ResolutionEdit::Down(index) if index + 1 < chosen.len() => chosen.swap(index, index + 1),
        ResolutionEdit::Toggle(resolution) => {
            if let Some(at) = chosen.iter().position(|r| r == resolution) {
                chosen.remove(at);
            } else {
                chosen.push(resolution.to_owned());
            }
        }
        ResolutionEdit::Up(_) | ResolutionEdit::Down(_) => {}
    }
}

/// The resolutions as a ranked list: chosen ones first, numbered, with arrows
/// to reorder and a switch each; the ones switched off follow, greyed.
pub(super) fn resolution_list(ui: &mut Ui, chosen: &mut Vec<String>) {
    let mut edit = None;
    let rows: Vec<(Option<usize>, &'static str)> = chosen
        .iter()
        .filter_map(|c| RESOLUTIONS.iter().copied().find(|r| r == c))
        .enumerate()
        .map(|(i, r)| (Some(i), r))
        .chain(
            RESOLUTIONS
                .into_iter()
                .filter(|r| !chosen.iter().any(|c| c == r))
                .map(|r| (None, r)),
        )
        .collect();
    let count = chosen.len();
    egui::Frame::new()
        .fill(theme::surface())
        .corner_radius(theme::CONTROL_RADIUS)
        .inner_margin(egui::vec2(6.0, 6.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width().min(520.0));
            ui.spacing_mut().item_spacing.y = 2.0;
            for (rank, resolution) in rows {
                let on = rank.is_some();
                ui.horizontal(|ui| {
                    ui.set_min_height(44.0);
                    ui.add_space(8.0);
                    let number = rank.map_or_else(|| "–".to_owned(), |i| (i + 1).to_string());
                    let (badge, _) =
                        ui.allocate_exact_size(egui::vec2(26.0, 26.0), egui::Sense::hover());
                    ui.painter().rect_filled(
                        badge,
                        theme::RADIUS_SM,
                        if on { theme::ACCENT } else { theme::wash(14) },
                    );
                    ui.painter().text(
                        badge.center(),
                        egui::Align2::CENTER_CENTER,
                        number,
                        egui::FontId::new(13.0, theme::semibold()),
                        if on { Color32::WHITE } else { theme::muted() },
                    );
                    ui.add_space(6.0);
                    let ink = if on { theme::text() } else { theme::muted() };
                    ui.label(
                        RichText::new(resolution_name(resolution))
                            .size(15.0)
                            .family(theme::semibold())
                            .color(ink),
                    );
                    ui.label(RichText::new(resolution).size(13.0).color(theme::muted()));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add_space(8.0);
                        let mut enabled = on;
                        if theme::switch(ui, &mut enabled) {
                            edit = Some(ResolutionEdit::Toggle(resolution));
                        }
                        if let Some(index) = rank {
                            ui.add_space(10.0);
                            let down = ui.add_enabled(
                                index + 1 < count,
                                egui::Button::new(icons::icon(Icon::ChevronDown))
                                    .min_size(egui::vec2(32.0, 32.0))
                                    .corner_radius(theme::RADIUS_SM),
                            );
                            if down.on_hover_text(t("Lower")).clicked() {
                                edit = Some(ResolutionEdit::Down(index));
                            }
                            let up = ui.add_enabled(
                                index > 0,
                                egui::Button::new(icons::icon(Icon::ChevronUp))
                                    .min_size(egui::vec2(32.0, 32.0))
                                    .corner_radius(theme::RADIUS_SM),
                            );
                            if up.on_hover_text(t("Prefer it")).clicked() {
                                edit = Some(ResolutionEdit::Up(index));
                            }
                        }
                    });
                });
            }
        });
    if let Some(edit) = edit {
        edit_resolutions(chosen, edit);
    }
}

/// The settings of one profile; true when the viewer asks to delete it.
pub(super) fn profile_editor(ui: &mut Ui, profile: &mut QualityProfile) -> bool {
    let built_in = profile.id == torrent::planner::DEFAULT_PROFILE;
    row(ui, t("Name"), t("Shown on title pages."), |ui| {
        field(ui, &mut profile.name, t("Profile name"), false);
    });
    divider(ui);
    ui.add_space(14.0);
    ui.label(RichText::new(t("Preferred quality")).size(15.0));
    ui.label(
        RichText::new(t(
            "Sajilo plays the first one on this list it can find. Move them with the arrows; \
             switch off any you never want.",
        ))
        .size(12.5)
        .color(theme::muted()),
    );
    ui.add_space(10.0);
    resolution_list(ui, &mut profile.resolutions);
    ui.add_space(14.0);
    divider(ui);
    row(
        ui,
        t("Accept other resolutions"),
        t(
            "Also accept releases whose resolution isn't listed or isn't known, after the listed ones.",
        ),
        |ui| {
            theme::switch(ui, &mut profile.allow_other_resolutions);
        },
    );
    divider(ui);
    row(
        ui,
        t("File size"),
        t("Smallest and largest file to accept, in MB; 0 for no limit. Season packs are exempt."),
        |ui| {
            ui.add(
                egui::DragValue::new(&mut profile.max_size_mb)
                    .speed(50)
                    .prefix("max ")
                    .suffix(" MB"),
            );
            ui.add(
                egui::DragValue::new(&mut profile.min_size_mb)
                    .speed(10)
                    .prefix("min ")
                    .suffix(" MB"),
            );
        },
    );
    divider(ui);
    row(
        ui,
        t("Minimum seeders"),
        t("Torrents with fewer are passed over. Ones whose seeders aren't known still count."),
        |ui| {
            ui.add(egui::DragValue::new(&mut profile.min_seeders).range(0..=1000));
        },
    );
    divider(ui);
    row(
        ui,
        t("Reject words"),
        t("Releases whose name has any of these, comma separated, e.g. CAM, TS, HDCAM."),
        |ui| {
            field(ui, &mut profile.reject_words, "CAM, TS, HDCAM", false);
        },
    );
    divider(ui);
    row(
        ui,
        t("Prefer words"),
        t(
            "Codecs, HDR or release groups that go first among the same resolution, e.g. x265, HDR, NTb.",
        ),
        |ui| {
            field(ui, &mut profile.prefer_words, "x265, HDR", false);
        },
    );
    divider(ui);
    rules_editor(ui, profile);
    if built_in {
        return false;
    }
    divider(ui);
    let mut delete = false;
    row(
        ui,
        t("Delete profile"),
        t("Titles using it go back to the default profile."),
        |ui| {
            delete = ui
                .button(
                    RichText::new(icons::with_label(Icon::Trash2, t("Delete")))
                        .color(theme::error()),
                )
                .clicked();
        },
    );
    delete
}

pub(super) fn rules_editor(ui: &mut Ui, profile: &mut QualityProfile) {
    use torrent::planner::Cond;

    row(
        ui,
        t("Deduplicate across add-ons"),
        t("Merge identical torrents and streams found in multiple add-ons into one row."),
        |ui| {
            theme::switch(ui, &mut profile.rules.dedupe);
        },
    );
    divider(ui);
    stacked_row(
        ui,
        t("Stream rules"),
        t("Require or exclude streams matching these rules."),
        |ui| {
            ui.horizontal_wrapped(|ui| {
                let mut toggle_req = |label: &str, cond: Cond| {
                    let on = profile.rules.require.contains(&cond);
                    if theme::pill(ui, label, on).clicked() {
                        if on {
                            profile.rules.require.retain(|c| *c != cond);
                        } else {
                            profile.rules.require.push(cond);
                        }
                    }
                };
                toggle_req(t("Require HDR / DV"), Cond::Hdr);
                toggle_req(t("Require Cached"), Cond::Cached);
                toggle_req(t("Require 1080p+"), Cond::MinResolution("1080p".to_owned()));

                let cam = Cond::Regex("^(.*\\b(CAM|HDCAM|TS|TELESYNC)\\b.*)$".to_owned());
                let exc_cam = profile.rules.exclude.contains(&cam);
                if theme::pill(ui, t("Exclude CAM / TS"), exc_cam).clicked() {
                    if exc_cam {
                        profile.rules.exclude.retain(|c| *c != cam);
                    } else {
                        profile.rules.exclude.push(cam);
                    }
                }
            });
        },
    );
    egui::CollapsingHeader::new(t("Advanced (Regex rules)"))
        .id_salt(("profile-regex", &profile.id))
        .show(ui, |ui| {
            let pat_id = egui::Id::NULL.with(("profile-regex-input", &profile.id));
            let mut pat = ui.data_mut(|d| d.get_temp::<String>(pat_id).unwrap_or_default());
            ui.horizontal(|ui| {
                sized_field(ui, &mut pat, "Case-insensitive regex…", false, 240.0);
                let has_pat = !pat.trim().is_empty();
                if theme::Btn::new(t("Require"), theme::Kind::Secondary)
                    .size(theme::Size::Small)
                    .enabled(has_pat)
                    .show(ui)
                    .clicked()
                {
                    profile
                        .rules
                        .require
                        .push(Cond::Regex(pat.trim().to_owned()));
                    pat.clear();
                }
                if theme::Btn::new(t("Exclude"), theme::Kind::Secondary)
                    .size(theme::Size::Small)
                    .enabled(has_pat)
                    .show(ui)
                    .clicked()
                {
                    profile
                        .rules
                        .exclude
                        .push(Cond::Regex(pat.trim().to_owned()));
                    pat.clear();
                }
            });
            ui.data_mut(|d| d.insert_temp(pat_id, pat));
            let mut drop_req = None;
            for (idx, cond) in profile.rules.require.iter().enumerate() {
                if let Cond::Regex(p) = cond {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!("Require /{p}/"))
                                .size(12.0)
                                .color(theme::good()),
                        );
                        if step_button(ui, Icon::X, true).clicked() {
                            drop_req = Some(idx);
                        }
                    });
                }
            }
            if let Some(idx) = drop_req {
                profile.rules.require.remove(idx);
            }
            let mut drop_exc = None;
            for (idx, cond) in profile.rules.exclude.iter().enumerate() {
                if let Cond::Regex(p) = cond {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!("Exclude /{p}/"))
                                .size(12.0)
                                .color(theme::warn()),
                        );
                        if step_button(ui, Icon::X, true).clicked() {
                            drop_exc = Some(idx);
                        }
                    });
                }
            }
            if let Some(idx) = drop_exc {
                profile.rules.exclude.remove(idx);
            }
        });
}
