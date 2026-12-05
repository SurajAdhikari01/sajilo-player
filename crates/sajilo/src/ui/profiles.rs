//! "Who's watching?": the household profiles as big avatar tiles, over the
//! whole window. Pick one to switch, add one with the plus tile, or manage
//! them (name, colour, Kids mode, an optional PIN) without going to Settings.

use eframe::egui::{
    self, Align, Align2, Color32, FontId, Id, Layout, Order, Rect, RichText, Sense, Stroke,
    TextEdit, Ui, UiBuilder, pos2, vec2,
};
use torrent::controller::{Command, ProfileView, Snapshot};
use torrent::library::profiles::{DEFAULT_PROFILE_ID, pin_hash};

use super::icons::{self, Icon};
use super::theme::{self, BG, BORDER, ERROR, MUTED, SURFACE, SURFACE_HOVER, TEXT, TEXT_SOFT};

/// Avatar colours, picked per profile.
pub const COLORS: [Color32; 8] = [
    Color32::from_rgb(229, 72, 77),
    Color32::from_rgb(59, 130, 246),
    Color32::from_rgb(16, 185, 129),
    Color32::from_rgb(245, 158, 11),
    Color32::from_rgb(168, 85, 247),
    Color32::from_rgb(236, 72, 153),
    Color32::from_rgb(20, 184, 166),
    Color32::from_rgb(100, 116, 139),
];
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
            avatar: u8::try_from(count % COLORS.len()).unwrap_or_default(),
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
                ui.painter().rect_filled(
                    screen,
                    0,
                    Color32::from_rgba_unmultiplied(10, 12, 15, 250),
                );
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
            "Manage profiles"
        } else {
            "Who's watching?"
        };
        ui.label(RichText::new(heading).size(40.0).strong().color(TEXT));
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
            if theme::primary_button(ui, "Done").clicked() || escape {
                self.mode = Mode::Pick;
            }
        } else {
            ui.horizontal(|ui| {
                let buttons = if self.gate { 190.0 } else { 300.0 };
                ui.add_space(((ui.available_width() - buttons) / 2.0).max(0.0));
                if theme::secondary_button(ui, &icons::with_label(Icon::Pencil, "Manage profiles"))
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
            "Edit profile"
        } else {
            "Add profile"
        };
        ui.label(RichText::new(heading).size(34.0).strong().color(TEXT));
        ui.add_space(28.0);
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
        let (rect, _) = ui.allocate_exact_size(vec2(104.0, 104.0), Sense::hover());
        paint_avatar(ui, rect, &preview, 40.0);
        ui.add_space(20.0);
        ui.add(
            TextEdit::singleline(&mut draft.name)
                .hint_text("Name")
                .font(FontId::proportional(18.0))
                .desired_width(320.0)
                .char_limit(24),
        );
        ui.add_space(16.0);
        ui.horizontal(|ui| {
            let swatches = 8.0f32.mul_add(40.0, 0.0);
            ui.add_space(((ui.available_width() - swatches) / 2.0).max(0.0));
            ui.spacing_mut().item_spacing.x = 10.0;
            for (i, color) in COLORS.iter().enumerate() {
                let index = u8::try_from(i).unwrap_or_default();
                let (rect, response) = ui.allocate_exact_size(vec2(30.0, 30.0), Sense::click());
                let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
                ui.painter().circle_filled(rect.center(), 14.0, *color);
                if draft.avatar == index {
                    ui.painter().circle_stroke(
                        rect.center(),
                        17.0,
                        Stroke::new(2.0, Color32::WHITE),
                    );
                }
                if response.clicked() {
                    draft.avatar = index;
                }
            }
        });
        ui.add_space(18.0);
        let column = 320.0;
        ui.allocate_ui_with_layout(vec2(column, 0.0), Layout::top_down(Align::Min), |ui| {
            ui.checkbox(&mut draft.kids, "Kids profile")
                .on_hover_text("Hides adult Live TV channels.");
            ui.add_space(6.0);
            ui.checkbox(&mut draft.lock, "Lock with a PIN");
            if draft.lock {
                ui.add_space(6.0);
                let hint = if draft.had_pin {
                    "New 4-digit PIN (empty keeps it)"
                } else {
                    "4-digit PIN"
                };
                ui.add(
                    TextEdit::singleline(&mut draft.pin)
                        .password(true)
                        .hint_text(hint)
                        .char_limit(PIN_DIGITS)
                        .font(FontId::proportional(16.0))
                        .desired_width(column),
                );
                draft.pin.retain(|c| c.is_ascii_digit());
                ui.label(
                    RichText::new("Asked before anyone opens this profile.")
                        .size(12.0)
                        .color(MUTED),
                );
            }
        });
        ui.add_space(26.0);
        let can_save = !draft.name.trim().is_empty() && draft.pin_ok();
        let mut back = escape;
        ui.horizontal(|ui| {
            let deletable = draft
                .id
                .as_deref()
                .is_some_and(|id| id != DEFAULT_PROFILE_ID);
            let width = if deletable { 430.0 } else { 270.0 };
            ui.add_space(((ui.available_width() - width) / 2.0).max(0.0));
            if ui
                .add_enabled_ui(can_save, |ui| theme::primary_button(ui, "Save"))
                .inner
                .clicked()
            {
                save(&draft, commands);
                back = true;
            }
            if theme::secondary_button(ui, "  Cancel  ").clicked() {
                back = true;
            }
            if deletable && let Some(id) = draft.id.clone() {
                let text = if draft.confirm_delete {
                    "Delete for good?"
                } else {
                    "Delete"
                };
                let delete = ui.add(
                    egui::Button::new(
                        RichText::new(icons::with_label(Icon::Trash2, text)).color(ERROR),
                    )
                    .fill(Color32::TRANSPARENT)
                    .stroke(Stroke::new(1.0, ERROR.gamma_multiply(0.5)))
                    .corner_radius(10)
                    .min_size(vec2(0.0, 44.0)),
                );
                if delete.clicked() {
                    if draft.confirm_delete {
                        commands.push(Command::DeleteProfile(id));
                        back = true;
                    } else {
                        draft.confirm_delete = true;
                    }
                }
            }
        });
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
        let (rect, _) = ui.allocate_exact_size(vec2(96.0, 96.0), Sense::hover());
        paint_avatar(ui, rect, profile, 38.0);
        ui.add_space(18.0);
        let ask = if then == Then::Edit {
            format!("Enter the PIN to edit {}", profile.name)
        } else {
            format!("Enter the PIN for {}", profile.name)
        };
        ui.label(RichText::new(ask).size(22.0).strong().color(TEXT));
        ui.add_space(20.0);
        let field = ui.add(
            TextEdit::singleline(&mut entered)
                .password(true)
                .char_limit(PIN_DIGITS)
                .align(Align2::CENTER_CENTER)
                .font(FontId::proportional(34.0))
                .desired_width(180.0),
        );
        field.request_focus();
        entered.retain(|c| c.is_ascii_digit());
        if field.changed() {
            wrong = false;
        }
        ui.add_space(10.0);
        ui.label(
            RichText::new(if wrong { "Wrong PIN. Try again." } else { " " })
                .size(13.5)
                .color(ERROR),
        );
        ui.add_space(18.0);
        let cancel = theme::secondary_button(ui, "  Cancel  ").clicked() || escape;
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
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let hovered = response.hovered();
    let grow = ui.ctx().animate_bool_with_time(response.id, hovered, 0.12);
    let picture = Rect::from_min_size(rect.min, vec2(TILE, TILE)).expand(grow * 4.0);
    paint_avatar(ui, picture, profile, 54.0);
    if hovered || active {
        let stroke = if hovered {
            Stroke::new(3.0, Color32::WHITE)
        } else {
            Stroke::new(2.0, Color32::from_white_alpha(90))
        };
        ui.painter()
            .rect_stroke(picture, 14, stroke, egui::StrokeKind::Outside);
    }
    if manage {
        ui.painter()
            .rect_filled(picture, 14, Color32::from_black_alpha(130));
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
        if hovered { TEXT } else { TEXT_SOFT },
    );
    response
}

/// The plus tile that adds a profile.
fn add_tile(ui: &mut Ui) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(TILE, TILE + 56.0), Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let picture = Rect::from_min_size(rect.min, vec2(TILE, TILE));
    let hovered = response.hovered();
    ui.painter().rect(
        picture,
        14,
        if hovered { SURFACE_HOVER } else { SURFACE },
        Stroke::new(1.5, if hovered { Color32::WHITE } else { BORDER }),
        egui::StrokeKind::Inside,
    );
    ui.painter().text(
        picture.center(),
        Align2::CENTER_CENTER,
        icons::icon(Icon::Plus),
        FontId::proportional(48.0),
        if hovered { TEXT } else { MUTED },
    );
    ui.painter().text(
        pos2(rect.center().x, rect.top() + TILE + 16.0),
        Align2::CENTER_TOP,
        "Add profile",
        FontId::proportional(16.0),
        if hovered { TEXT } else { MUTED },
    );
    response
}

/// A profile's avatar: its colour with its initial, and a Kids badge.
pub fn paint_avatar(ui: &Ui, rect: Rect, profile: &ProfileView, letter: f32) {
    let color = COLORS[usize::from(profile.avatar) % COLORS.len()];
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
        painter.rect_filled(badge, 9, BG.gamma_multiply(0.85));
        painter.text(
            badge.center(),
            Align2::CENTER_CENTER,
            "KIDS",
            FontId::proportional(10.5),
            Color32::WHITE,
        );
    }
}

/// The profile button in the top bar: a small avatar and the name.
pub fn top_button(ui: &mut Ui, profile: &ProfileView) -> egui::Response {
    let galley =
        ui.painter()
            .layout_no_wrap(profile.name.clone(), FontId::proportional(14.0), TEXT);
    let size = vec2(galley.size().x + 26.0 + 22.0, 34.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let response = response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text("Switch or manage profiles");
    if response.hovered() {
        ui.painter().rect_filled(rect, 17, SURFACE_HOVER);
    }
    let avatar = Rect::from_min_size(pos2(rect.left() + 4.0, rect.top() + 4.0), vec2(26.0, 26.0));
    let small = ProfileView {
        kids_safe: false,
        ..profile.clone()
    };
    paint_avatar(ui, avatar, &small, 13.0);
    ui.painter().galley(
        pos2(
            avatar.right() + 9.0,
            rect.center().y - galley.size().y / 2.0,
        ),
        galley,
        TEXT,
    );
    response
}
