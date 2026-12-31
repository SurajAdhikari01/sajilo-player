//! "Who's watching?": the household profiles as big avatar tiles, over the
//! whole window. Pick one to switch, add one with the plus tile, or manage
//! them (name, colour, Kids mode, an optional PIN) without going to Settings.

use crate::ui::i18n::{t, tf};
use eframe::egui::{
    self, Align, Align2, Color32, FontId, Id, Layout, Order, Rect, RichText, Sense, Stroke,
    TextEdit, Ui, UiBuilder, pos2, vec2,
};
use torrent::controller::{Command, ProfileView, Snapshot};
use torrent::library::profiles::{DEFAULT_PROFILE_ID, pin_hash};

use super::icons::{self, Icon};
use super::theme;

/// Most profiles a household can have.
const MOST: usize = 8;
/// Size of an avatar tile.
const TILE: f32 = 132.0;
const PIN_DIGITS: usize = 4;

#[derive(Default)]
pub struct Picker {
    open: bool,
    /// Opened at start-up: a profile has to be chosen to go on.
    gate: bool,
    /// Whether start-up has been looked at yet.
    started: bool,
    mode: Mode,
}

#[derive(Default)]
enum Mode {
    #[default]
    Pick,
    Manage,
    Edit(Draft),
    Pin {
        id: String,
        entered: String,
        wrong: bool,
        then: Then,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Then {
    Switch,
    Edit,
}

/// A profile being added (no `id`) or changed.
#[expect(
    clippy::struct_excessive_bools,
    reason = "the edit form's checkboxes, each its own field"
)]
struct Draft {
    id: Option<String>,
    name: String,
    kids: bool,
    avatar: u8,
    lock: bool,
    /// A new PIN; empty keeps the one it has.
    pin: String,
    had_pin: bool,
    confirm_delete: bool,
}

impl Draft {
    fn of(profile: &ProfileView) -> Self {
        Self {
            id: Some(profile.id.clone()),
            name: profile.name.clone(),
            kids: profile.kids_safe,
            avatar: profile.avatar,
            lock: profile.pin.is_some(),
            pin: String::new(),
            had_pin: profile.pin.is_some(),
            confirm_delete: false,
        }
    }

    fn new(count: usize) -> Self {
        Self {
            id: None,
            name: String::new(),
            kids: false,
            avatar: u8::try_from(count % theme::PROFILE_COLORS.len()).unwrap_or_default(),
            lock: false,
            pin: String::new(),
            had_pin: false,
            confirm_delete: false,
        }
    }

    const fn pin_ok(&self) -> bool {
        !self.lock || (self.pin.is_empty() && self.had_pin) || self.pin.len() == PIN_DIGITS
    }
}

impl Picker {
    pub const fn is_open(&self) -> bool {
        self.open
    }

    pub fn open(&mut self) {
        self.open = true;
        self.gate = false;
        self.mode = Mode::Pick;
    }

    /// At start-up, asks who's watching when the household has more than one
    /// profile, or the one profile has a PIN.
    pub fn start(&mut self, snap: &Snapshot) {
        if self.started || snap.household_profiles.is_empty() {
            return;
        }
        self.started = true;
        if snap.household_profiles.len() > 1 || snap.active_profile.pin.is_some() {
            self.open = true;
            self.gate = true;
            self.mode = Mode::Pick;
        }
    }

    pub fn show(&mut self, ctx: &egui::Context, snap: &Snapshot, commands: &mut Vec<Command>) {
        if !self.open {
            return;
        }
        let screen = ctx.content_rect();
        egui::Area::new(Id::NULL.with("profiles-overlay"))
            .order(Order::Foreground)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                // Takes every click, so nothing behind it reacts.
                ui.allocate_rect(screen, Sense::click());
                ui.painter()
                    .rect_filled(screen, 0, theme::bg().gamma_multiply(0.98));
                let width = (screen.width() - 96.0).min(1000.0);
                let column = Rect::from_center_size(screen.center(), vec2(width, screen.height()));
                let mut ui = ui.new_child(
                    UiBuilder::new()
                        .max_rect(column)
                        .layout(Layout::top_down(Align::Center)),
                );
                ui.add_space((screen.height() * 0.18).max(40.0));
                let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
                match std::mem::take(&mut self.mode) {
                    Mode::Pick => self.pick(&mut ui, snap, false, escape, commands),
                    Mode::Manage => self.pick(&mut ui, snap, true, escape, commands),
                    Mode::Edit(draft) => self.edit(&mut ui, draft, escape, commands),
                    Mode::Pin {
                        id,
                        entered,
                        wrong,
                        then,
                    } => self.pin(&mut ui, snap, id, entered, wrong, then, escape, commands),
                }
            });
    }

    /// The tiles: pick one, or with `manage` edit one.
    fn pick(
        &mut self,
        ui: &mut Ui,
        snap: &Snapshot,
        manage: bool,
        escape: bool,
        commands: &mut Vec<Command>,
    ) {
        self.mode = if manage { Mode::Manage } else { Mode::Pick };
        let heading = if manage {
            t("Manage profiles")
        } else {
            t("Who's watching?")
        };
        ui.label(
            RichText::new(heading)
                .size(40.0)
                .strong()
                .color(theme::text()),
        );
        ui.add_space(40.0);
        let profiles = &snap.household_profiles;
        let add = profiles.len() < MOST;
        let count = profiles.len() + usize::from(add);
        let gap = 28.0;
        #[expect(clippy::cast_precision_loss, reason = "a handful of tiles")]
        let row = (count as f32).mul_add(TILE + gap, -gap);
        ui.allocate_ui_with_layout(
            vec2(row.min(ui.available_width()), TILE + 64.0),
            Layout::left_to_right(Align::Min),
            |ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for profile in profiles {
                    let active = profile.id == snap.active_profile.id;
                    if tile(ui, profile, manage, active).clicked() {
                        let locked = profile.pin.is_some();
                        if manage {
                            self.mode = if locked && !active {
                                pin_mode(profile, Then::Edit)
                            } else {
                                Mode::Edit(Draft::of(profile))
                            };
                        } else if locked && (!active || self.gate) {
                            self.mode = pin_mode(profile, Then::Switch);
                        } else {
                            if !active {
                                commands.push(Command::SwitchProfile(profile.id.clone()));
                            }
                            self.open = false;
                        }
                    }
                }
                if add && add_tile(ui).clicked() {
                    self.mode = Mode::Edit(Draft::new(profiles.len()));
                }
            },
        );
        ui.add_space(48.0);
        if manage {
            if theme::primary_button(ui, t("Done")).clicked() || escape {
                self.mode = Mode::Pick;
            }
        } else {
            if !self.gate {
                private_session_row(ui, snap.private_session, commands);
                ui.add_space(24.0);
            }
            ui.horizontal(|ui| {
                let buttons = if self.gate { 190.0 } else { 300.0 };
                ui.add_space(((ui.available_width() - buttons) / 2.0).max(0.0));
                if theme::secondary_button(
                    ui,
                    &icons::with_label(Icon::Pencil, t("Manage profiles")),
                )
                .clicked()
                {
                    self.mode = Mode::Manage;
                }
                if !self.gate && theme::secondary_button(ui, "  Close  ").clicked() {
                    self.open = false;
                }
            });
            if escape && !self.gate {
                self.open = false;
            }
        }
    }

    fn edit(&mut self, ui: &mut Ui, mut draft: Draft, escape: bool, commands: &mut Vec<Command>) {
        let heading = if draft.id.is_some() {
            t("Edit profile")
        } else {
            t("Add profile")
        };
        let mut back = escape;
        let card_w = 420.0;
        let mut save_clicked = false;

        egui::Frame::new()
            .fill(theme::sidebar_bg())
            .stroke(Stroke::new(1.0, theme::border()))
            .corner_radius(theme::RADIUS_XL)
            .inner_margin(vec2(28.0, 24.0))
            .show(ui, |ui| {
                ui.set_width(card_w - 56.0);
                let inner_w = ui.available_width();

                // Header
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(heading)
                            .size(20.0)
                            .strong()
                            .color(theme::text()),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let close = ui.add(
                            egui::Button::new(
                                RichText::new(icons::icon(Icon::X))
                                    .size(16.0)
                                    .color(theme::muted()),
                            )
                            .fill(theme::surface())
                            .stroke(Stroke::NONE)
                            .corner_radius(theme::RADIUS_XS)
                            .min_size(vec2(28.0, 28.0)),
                        );
                        if close
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            back = true;
                        }
                    });
                });

                ui.add_space(20.0);
                // Avatar preview centered
                let preview = ProfileView {
                    name: if draft.name.trim().is_empty() {
                        "?".to_owned()
                    } else {
                        draft.name.clone()
                    },
                    avatar: draft.avatar,
                    kids_safe: draft.kids,
                    ..ProfileView::default()
                };
                ui.vertical_centered(|ui| {
                    let (rect, _) = ui.allocate_exact_size(vec2(84.0, 84.0), Sense::hover());
                    paint_avatar(ui, rect, &preview, 34.0);
                });

                ui.add_space(16.0);
                // Color swatches
                ui.horizontal(|ui| {
                    let swatches_w = 8.0f32.mul_add(26.0, 7.0 * 10.0);
                    ui.add_space(((inner_w - swatches_w) / 2.0).max(0.0));
                    ui.spacing_mut().item_spacing.x = 10.0;
                    for (i, color) in theme::PROFILE_COLORS.iter().enumerate() {
                        let index = u8::try_from(i).unwrap_or_default();
                        let (rect, response) =
                            ui.allocate_exact_size(vec2(26.0, 26.0), Sense::click());
                        let response =
                            crate::ui::access::button(response, &format!("Colour {}", i + 1));
                        let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
                        ui.painter().circle_filled(rect.center(), 11.5, *color);
                        if draft.avatar == index {
                            ui.painter().circle_stroke(
                                rect.center(),
                                14.5,
                                Stroke::new(2.0, theme::ink(255)),
                            );
                        }
                        if response.clicked() {
                            draft.avatar = index;
                        }
                    }
                });

                ui.add_space(20.0);
                // Name input
                ui.label(
                    RichText::new(t("Profile name"))
                        .size(12.5)
                        .color(theme::muted()),
                );
                ui.add_space(6.0);
                egui::Frame::new()
                    .fill(theme::surface())
                    .stroke(Stroke::new(1.0, theme::border()))
                    .corner_radius(theme::RADIUS_SM)
                    .inner_margin(vec2(12.0, 9.0))
                    .show(ui, |ui| {
                        ui.add(
                            TextEdit::singleline(&mut draft.name)
                                .frame(egui::Frame::NONE)
                                .hint_text(t("Enter name"))
                                .font(FontId::proportional(14.5))
                                .desired_width(inner_w - 24.0)
                                .char_limit(24),
                        );
                    });

                ui.add_space(16.0);
                // Options card
                egui::Frame::new()
                    .fill(theme::surface())
                    .stroke(Stroke::new(1.0, theme::border()))
                    .corner_radius(theme::RADIUS_MD)
                    .inner_margin(vec2(14.0, 12.0))
                    .show(ui, |ui| {
                        ui.set_width(inner_w - 28.0);
                        option_toggle_row(
                            ui,
                            t("Kids profile"),
                            t("Hides adult Live TV channels"),
                            &mut draft.kids,
                        );
                        ui.add_space(10.0);
                        let (div, _) =
                            ui.allocate_exact_size(vec2(inner_w - 28.0, 1.0), Sense::hover());
                        ui.painter().line_segment(
                            [div.left_center(), div.right_center()],
                            Stroke::new(1.0, theme::border()),
                        );
                        ui.add_space(10.0);
                        option_toggle_row(
                            ui,
                            t("Lock with a PIN"),
                            t("Asked before opening this profile"),
                            &mut draft.lock,
                        );
                        if draft.lock {
                            ui.add_space(10.0);
                            let hint = if draft.had_pin {
                                t("New 4-digit PIN (empty keeps current)")
                            } else {
                                t("Enter 4-digit PIN")
                            };
                            egui::Frame::new()
                                .fill(theme::bg())
                                .stroke(Stroke::new(1.0, theme::border()))
                                .corner_radius(theme::RADIUS_SM)
                                .inner_margin(vec2(12.0, 8.0))
                                .show(ui, |ui| {
                                    ui.add(
                                        TextEdit::singleline(&mut draft.pin)
                                            .frame(egui::Frame::NONE)
                                            .password(true)
                                            .hint_text(hint)
                                            .char_limit(PIN_DIGITS)
                                            .font(FontId::proportional(14.0))
                                            .desired_width(inner_w - 52.0),
                                    );
                                });
                            draft.pin.retain(|c| c.is_ascii_digit());
                        }
                    });

                ui.add_space(22.0);
                // Footer actions
                let can_save = !draft.name.trim().is_empty() && draft.pin_ok();
                let deletable = draft
                    .id
                    .as_deref()
                    .is_some_and(|id| id != DEFAULT_PROFILE_ID);

                ui.horizontal(|ui| {
                    if deletable && let Some(id) = draft.id.clone() {
                        let text = if draft.confirm_delete {
                            t("Confirm delete?")
                        } else {
                            t("Delete")
                        };
                        let label = icons::with_label(Icon::Trash2, text);
                        if theme::Btn::new(&label, theme::Kind::Danger)
                            .show(ui)
                            .clicked()
                        {
                            if draft.confirm_delete {
                                commands.push(Command::DeleteProfile(id));
                                back = true;
                            } else {
                                draft.confirm_delete = true;
                            }
                        }
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        if theme::Btn::new(t("Save"), theme::Kind::Primary)
                            .enabled(can_save)
                            .min_width(84.0)
                            .show(ui)
                            .clicked()
                        {
                            save_clicked = true;
                        }

                        if theme::Btn::new(t("Cancel"), theme::Kind::Secondary)
                            .min_width(80.0)
                            .show(ui)
                            .clicked()
                        {
                            back = true;
                        }
                    });
                });
            });

        if save_clicked {
            save(&draft, commands);
            back = true;
        }
        self.mode = if back {
            Mode::Manage
        } else {
            Mode::Edit(draft)
        };
    }

    #[expect(clippy::too_many_arguments, reason = "the parts of the PIN step")]
    fn pin(
        &mut self,
        ui: &mut Ui,
        snap: &Snapshot,
        id: String,
        mut entered: String,
        mut wrong: bool,
        then: Then,
        escape: bool,
        commands: &mut Vec<Command>,
    ) {
        let Some(profile) = snap.household_profiles.iter().find(|p| p.id == id) else {
            self.mode = Mode::Pick;
            return;
        };
        let back = if then == Then::Edit {
            Mode::Manage
        } else {
            Mode::Pick
        };
        let mut cancel = escape;
        let card_w = 360.0;

        egui::Frame::new()
            .fill(theme::sidebar_bg())
            .stroke(Stroke::new(1.0, theme::border()))
            .corner_radius(theme::RADIUS_XL)
            .inner_margin(vec2(28.0, 28.0))
            .show(ui, |ui| {
                ui.set_width(card_w - 56.0);
                ui.vertical_centered(|ui| {
                    let (rect, _) = ui.allocate_exact_size(vec2(76.0, 76.0), Sense::hover());
                    paint_avatar(ui, rect, profile, 30.0);
                    ui.add_space(16.0);
                    let ask = if then == Then::Edit {
                        tf(format!("Enter PIN to edit {}", profile.name))
                    } else {
                        tf(format!("Enter PIN for {}", profile.name))
                    };
                    ui.label(RichText::new(ask).size(18.0).strong().color(theme::text()));
                    ui.add_space(18.0);
                    egui::Frame::new()
                        .fill(theme::surface())
                        .stroke(Stroke::new(
                            1.0,
                            if wrong {
                                theme::error()
                            } else {
                                theme::border()
                            },
                        ))
                        .corner_radius(theme::RADIUS_MD)
                        .inner_margin(vec2(14.0, 10.0))
                        .show(ui, |ui| {
                            let field = ui.add(
                                TextEdit::singleline(&mut entered)
                                    .frame(egui::Frame::NONE)
                                    .password(true)
                                    .char_limit(PIN_DIGITS)
                                    .align(Align2::CENTER_CENTER)
                                    .font(FontId::monospace(28.0))
                                    .desired_width(150.0),
                            );
                            field.request_focus();
                            entered.retain(|c| c.is_ascii_digit());
                            if field.changed() {
                                wrong = false;
                            }
                        });
                    ui.add_space(10.0);
                    ui.label(
                        RichText::new(if wrong {
                            t("Wrong PIN. Try again.")
                        } else {
                            " "
                        })
                        .size(12.5)
                        .color(theme::error()),
                    );
                    ui.add_space(14.0);
                    if theme::Btn::new(t("Cancel"), theme::Kind::Secondary)
                        .min_width(100.0)
                        .show(ui)
                        .clicked()
                    {
                        cancel = true;
                    }
                });
            });
        if entered.len() == PIN_DIGITS {
            if profile.pin.as_deref() == Some(pin_hash(&profile.id, &entered).as_str()) {
                match then {
                    Then::Switch => {
                        if profile.id != snap.active_profile.id {
                            commands.push(Command::SwitchProfile(profile.id.clone()));
                        }
                        self.open = false;
                        self.gate = false;
                    }
                    Then::Edit => self.mode = Mode::Edit(Draft::of(profile)),
                }
                return;
            }
            entered.clear();
            wrong = true;
        }
        self.mode = if cancel {
            back
        } else {
            Mode::Pin {
                id,
                entered,
                wrong,
                then,
            }
        };
    }
}

fn pin_mode(profile: &ProfileView, then: Then) -> Mode {
    Mode::Pin {
        id: profile.id.clone(),
        entered: String::new(),
        wrong: false,
        then,
    }
}

fn option_toggle_row(ui: &mut Ui, title: &str, subtitle: &str, on: &mut bool) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(
                RichText::new(title)
                    .size(13.5)
                    .strong()
                    .color(theme::text()),
            );
            ui.label(RichText::new(subtitle).size(11.5).color(theme::muted()));
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let (rect, response) = ui.allocate_exact_size(vec2(38.0, 22.0), Sense::click());
            let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
            if response.clicked() {
                *on = !*on;
            }
            let t = ui
                .ctx()
                .animate_bool_with_time(response.id, *on, theme::HOVER_SECS);
            let bg = theme::surface_highest().lerp_to_gamma(theme::ACCENT, t);
            ui.painter().rect_filled(rect, 11.0, bg);
            let knob_x = t.mul_add(rect.width() - 22.0, rect.left() + 11.0);
            ui.painter()
                .circle_filled(pos2(knob_x, rect.center().y), 8.0, Color32::WHITE);
        });
    });
}

fn save(draft: &Draft, commands: &mut Vec<Command>) {
    let name = draft.name.trim().to_owned();
    let new_pin = (draft.lock && draft.pin.len() == PIN_DIGITS).then(|| draft.pin.clone());
    let Some(id) = draft.id.clone() else {
        commands.push(Command::CreateProfile {
            name,
            kids_safe: draft.kids,
            avatar: Some(draft.avatar),
            pin: new_pin,
        });
        return;
    };
    commands.push(Command::UpdateProfile {
        id: id.clone(),
        name,
        kids_safe: draft.kids,
        avatar: draft.avatar,
    });
    if new_pin.is_some() || (!draft.lock && draft.had_pin) {
        commands.push(Command::SetProfilePin { id, pin: new_pin });
    }
}

/// One profile's tile: avatar, name, and a lock when it has a PIN.
fn tile(ui: &mut Ui, profile: &ProfileView, manage: bool, active: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(TILE, TILE + 56.0), Sense::click());
    let response = super::access::button(response, &profile.name)
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let hovered = response.hovered();
    let grow = ui
        .ctx()
        .animate_bool_with_time(response.id, hovered, theme::HOVER_SECS);
    let picture = Rect::from_min_size(rect.min, vec2(TILE, TILE)).expand(grow * 4.0);
    paint_avatar(ui, picture, profile, 54.0);
    if hovered || active {
        let stroke = if hovered {
            Stroke::new(3.0, theme::ink(255))
        } else {
            Stroke::new(2.0, theme::ink(90))
        };
        ui.painter()
            .rect_stroke(picture, theme::RADIUS_LG, stroke, egui::StrokeKind::Outside);
    }
    if manage {
        ui.painter()
            .rect_filled(picture, theme::RADIUS_LG, Color32::from_black_alpha(130));
        ui.painter().text(
            picture.center(),
            Align2::CENTER_CENTER,
            icons::icon(Icon::Pencil),
            FontId::proportional(34.0),
            Color32::WHITE,
        );
    }
    let name = if profile.pin.is_some() {
        format!("{}  {}", profile.name, icons::icon(Icon::Lock))
    } else {
        profile.name.clone()
    };
    ui.painter().text(
        pos2(rect.center().x, rect.top() + TILE + 16.0),
        Align2::CENTER_TOP,
        name,
        FontId::proportional(16.0),
        if hovered {
            theme::text()
        } else {
            theme::text_soft()
        },
    );
    response
}

/// The plus tile that adds a profile.
fn add_tile(ui: &mut Ui) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(TILE, TILE + 56.0), Sense::click());
    let response = super::access::button(response, t("Add a profile"))
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let picture = Rect::from_min_size(rect.min, vec2(TILE, TILE));
    let hovered = response.hovered();
    ui.painter().rect(
        picture,
        14,
        if hovered {
            theme::surface_hover()
        } else {
            theme::surface()
        },
        Stroke::new(
            1.5,
            if hovered {
                theme::ink(255)
            } else {
                theme::border()
            },
        ),
        egui::StrokeKind::Inside,
    );
    ui.painter().text(
        picture.center(),
        Align2::CENTER_CENTER,
        icons::icon(Icon::Plus),
        FontId::proportional(48.0),
        if hovered {
            theme::text()
        } else {
            theme::muted()
        },
    );
    ui.painter().text(
        pos2(rect.center().x, rect.top() + TILE + 16.0),
        Align2::CENTER_TOP,
        t("Add profile"),
        FontId::proportional(16.0),
        if hovered {
            theme::text()
        } else {
            theme::muted()
        },
    );
    response
}

/// A profile's avatar: its colour with its initial, and a Kids badge.
pub fn paint_avatar(ui: &Ui, rect: Rect, profile: &ProfileView, letter: f32) {
    let color = theme::PROFILE_COLORS[usize::from(profile.avatar) % theme::PROFILE_COLORS.len()];
    let radius = (rect.width() * 0.11).round();
    let painter = ui.painter();
    painter.rect_filled(rect, radius, color);
    // A soft light from the top, so the tile isn't flat.
    theme::vertical_gradient(
        ui,
        Rect::from_min_max(rect.min, pos2(rect.right(), rect.center().y)),
        Color32::from_white_alpha(28),
        Color32::TRANSPARENT,
    );
    let initial: String = profile
        .name
        .chars()
        .next()
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_default();
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        initial,
        FontId::proportional(letter),
        Color32::WHITE,
    );
    if profile.kids_safe && rect.width() >= 60.0 {
        let badge = Rect::from_center_size(
            pos2(rect.center().x, rect.bottom() - 14.0),
            vec2(44.0, 18.0),
        );
        painter.rect_filled(badge, 9, theme::bg().gamma_multiply(0.85));
        painter.text(
            badge.center(),
            Align2::CENTER_CENTER,
            "KIDS",
            FontId::proportional(10.5),
            theme::ink(255),
        );
    }
}

/// The profile button in the sidebar footer: avatar, name, and chevron spanning up to Settings.
/// Turns the private session on or off: while on, nothing watched is kept
/// in Continue watching or the watch history.
fn private_session_row(ui: &mut Ui, on: bool, commands: &mut Vec<Command>) {
    let width = 420.0;
    ui.allocate_ui_with_layout(
        vec2(width, 56.0),
        Layout::left_to_right(Align::Center),
        |ui| {
            egui::Frame::new()
                .fill(theme::sidebar_bg())
                .stroke(Stroke::new(1.0, theme::border()))
                .corner_radius(theme::RADIUS_LG)
                .inner_margin(vec2(16.0, 10.0))
                .show(ui, |ui| {
                    ui.set_width(width - 32.0);
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(icons::icon(Icon::EyeOff))
                                .size(18.0)
                                .color(theme::muted()),
                        );
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new(t("Private session"))
                                    .size(14.5)
                                    .strong()
                                    .color(theme::text()),
                            );
                            ui.label(
                                RichText::new(t(
                                    "Nothing you watch is remembered until you turn it off.",
                                ))
                                .size(12.0)
                                .color(theme::muted()),
                            );
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let mut value = on;
                            if theme::switch(ui, &mut value) {
                                commands.push(Command::SetPrivateSession(value));
                            }
                        });
                    });
                });
        },
    );
}

pub fn top_button(ui: &mut Ui, profile: &ProfileView, private: bool) -> egui::Response {
    let galley = ui.painter().layout_no_wrap(
        profile.name.clone(),
        FontId::proportional(13.5),
        theme::text(),
    );
    let width = (ui.available_width() - 40.0).max(galley.size().x + 68.0);
    let (rect, response) = ui.allocate_exact_size(vec2(width, 36.0), Sense::click());
    let response = crate::ui::access::button(response, &profile.name);
    let response = response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(if private {
            t("Private session: nothing you watch is remembered")
        } else {
            t("Switch or manage profiles")
        });
    let from = theme::mark(ui);
    if response.hovered() {
        ui.painter()
            .rect_filled(rect, theme::RADIUS_SM, theme::surface_hover());
    }
    let avatar = Rect::from_min_size(pos2(rect.left() + 6.0, rect.top() + 5.0), vec2(26.0, 26.0));
    let small = ProfileView {
        kids_safe: false,
        ..profile.clone()
    };
    paint_avatar(ui, avatar, &small, 13.0);
    ui.painter().galley(
        pos2(
            avatar.right() + 10.0,
            rect.center().y - galley.size().y / 2.0,
        ),
        galley,
        theme::text(),
    );
    ui.painter().text(
        pos2(rect.right() - 10.0, rect.center().y),
        egui::Align2::RIGHT_CENTER,
        icons::icon(if private {
            Icon::EyeOff
        } else {
            Icon::ChevronsUpDown
        }),
        FontId::proportional(14.0),
        if private {
            theme::ACCENT
        } else {
            theme::muted()
        },
    );
    theme::sink(ui, from, &response);
    response
}
