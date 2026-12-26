//! The player's two menus, built from one set of parts so they look and behave
//! alike:
//!
//! - **Audio & subtitles**: pick tracks, then Timing and Style pages.
//! - **Settings**: Speed, Picture, Sound, Sleep timer and Intro pages, then
//!   window actions (mini-player, float on top, screenshot, shortcuts).
//!   Picture and Sound can be kept for one title.
//!
//! Each menu is a stack of pages: the first lists rows that show their current
//! value and open a page; a page has a back arrow to return. Every row has the
//! same height, every group sits in the same card, every page has the same
//! header, and both menus are the same width.

use crate::ui::i18n::{t, tf};
use eframe::egui::{self, Align2, Color32, FontId, Rect, Sense, Stroke, Ui, pos2, vec2};

use super::access;
use super::icons::{self, Icon};
use super::player_view::{
    Picture, PlayerAction, SleepChoice, Status, VideoFrame, adjust_delay, alpha, format_speed,
    intro_marker_rows, menu_card, menu_divider, menu_heading, menu_row, screenshot, showing_track,
    subtitle_look, switch_row, toggle_shortcuts, track_menu,
};
use super::sleep::{CHOICES, SleepTimer};
use super::theme;

/// Width of every player menu but the episode list.
pub const PANEL_WIDTH: f32 = 340.0;

/// The speeds offered, slowest first.
pub const SPEEDS: [f64; 8] = [0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0];

/// Which page of a menu shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Page {
    #[default]
    Main,
    Speed,
    Picture,
    Sound,
    Sleep,
    Intro,
    Chapters,
    Clip,
    OpenIn,
    SubtitleTiming,
    SubtitleStyle,
    SecondSubtitle,
    Learn,
}

fn page(ui: &Ui, id: egui::Id) -> Page {
    ui.data(|d| d.get_temp::<Page>(id).unwrap_or_default())
}

fn go(ui: &Ui, id: egui::Id, to: Page) {
    ui.data_mut(|d| d.insert_temp(id, to));
}

/// Forgets which page a menu was on, so it opens on its first page next time.
pub fn reset(ui: &Ui, id: egui::Id) {
    ui.data_mut(|d| d.remove::<Page>(id));
}

// ---------------------------------------------------------------- the menus

/// The Settings menu. `folded`: the bar is narrow, so the mini-player button
/// lives here too.
pub fn settings_menu(
    ui: &mut Ui,
    id: egui::Id,
    video: &VideoFrame<'_>,
    status: &Status,
    folded: bool,
    actions: &mut Vec<PlayerAction>,
) {
    let mpv = video.mpv;
    match page(ui, id) {
        Page::Speed => {
            if header(ui, t("Playback speed"), true) {
                go(ui, id, Page::Main);
            }
            let speed = status.speed;
            menu_card(ui, |ui| {
                for &option in &SPEEDS {
                    if menu_row(
                        ui,
                        (speed - option).abs() < 0.01,
                        None,
                        &speed_label(option),
                        "",
                    )
                    .clicked()
                    {
                        mpv.set_property("speed", option);
                        go(ui, id, Page::Main);
                    }
                }
            });
            hint(
                ui,
                t(
                    "Kept for this title; others play at normal speed. Fine steps with [ and ], larger with < and >.",
                ),
            );
        }
        Page::Picture => {
            if header(ui, t("Picture"), true) {
                go(ui, id, Page::Main);
            }
            let (picture, own) = video.picture;
            let mut set = |look: Picture| {
                actions.push(PlayerAction::SetLook {
                    look: Some(look),
                    own,
                });
            };
            menu_card(ui, |ui| {
                for (option, title, detail) in FITS {
                    if menu_row(ui, option == picture.fit, None, title, detail).clicked() {
                        set(Picture {
                            fit: option,
                            ..picture
                        });
                    }
                }
            });
            ui.add_space(6.0);
            menu_heading(ui, t("Enhance"));
            menu_card(ui, |ui| {
                for preset in torrent::player::ShaderPreset::ALL {
                    if menu_row(
                        ui,
                        picture.shader == preset,
                        None,
                        preset.label(),
                        t(shader_detail(preset)),
                    )
                    .clicked()
                    {
                        set(Picture {
                            shader: preset,
                            ..picture
                        });
                    }
                }
            });
            ui.add_space(6.0);
            menu_heading(ui, t("Motion"));
            menu_card(ui, |ui| {
                if switch_row(
                    ui,
                    picture.smooth,
                    t("Smooth motion"),
                    t("Match your screen's refresh rate so pans don't judder"),
                ) {
                    set(Picture {
                        smooth: !picture.smooth,
                        ..picture
                    });
                }
                if picture.smooth
                    && switch_row(
                        ui,
                        picture.blend,
                        t("Blend frames"),
                        t("Smoother still; uses more graphics power"),
                    )
                {
                    set(Picture {
                        blend: !picture.blend,
                        ..picture
                    });
                }
            });
            scope_switch(ui, video, actions);
        }
        Page::Sound => {
            if header(ui, t("Sound"), true) {
                go(ui, id, Page::Main);
            }
            let (picture, own) = video.picture;
            menu_card(ui, |ui| {
                if switch_row(
                    ui,
                    picture.loudness,
                    t("Level loudness"),
                    t("Quiet voices louder, loud scenes softer"),
                ) {
                    actions.push(PlayerAction::SetLook {
                        look: Some(Picture {
                            loudness: !picture.loudness,
                            ..picture
                        }),
                        own,
                    });
                }
            });
            ui.add_space(6.0);
            menu_heading(ui, t("Audio sync"));
            menu_card(ui, |ui| {
                adjust_delay(ui, mpv, "audio-delay", video.state.audio_delay, t("Sound"));
                if let Some(output) = video.sound_output {
                    let kept = output.delay.is_some();
                    let label = tf(format!("Always on {}", output.name));
                    if switch_row(
                        ui,
                        kept,
                        &label,
                        t("For headphones or speakers that play late"),
                    ) {
                        actions.push(PlayerAction::KeepOutputDelay(!kept));
                    }
                }
            });
            let kept = video.sound_output.is_some_and(|o| o.delay.is_some());
            hint(
                ui,
                t(if kept {
                    "Move the sound if voices and lips don't match. Kept for every video you play there."
                } else {
                    "Move the sound if voices and lips don't match. Kept for this video and the rest of its release."
                }),
            );
            scope_switch(ui, video, actions);
        }
        Page::Sleep => {
            if header(ui, t("Sleep timer"), true) {
                go(ui, id, Page::Main);
            }
            let chosen = sleep_choice_index(video.sleep);
            menu_card(ui, |ui| {
                for (index, (choice, title)) in
                    sleep_choices(video.live.is_some()).into_iter().enumerate()
                {
                    if menu_row(ui, chosen == Some(index), None, &title, "").clicked() {
                        actions.push(PlayerAction::SetSleepTimer(choice));
                        go(ui, id, Page::Main);
                    }
                }
            });
            if let Some(note) = sleep_label(video.sleep, std::time::Instant::now()) {
                hint(ui, &tf(format!("Pauses {note}.")));
            }
        }
        Page::Intro => {
            if header(ui, t("Intro"), true) {
                go(ui, id, Page::Main);
            }
            intro_marker_rows(ui, video.intro_marker, status.position, actions);
            hint(
                ui,
                t(
                    "Mark where the opening starts and ends; Skip intro then shows in every episode.",
                ),
            );
        }
        Page::Chapters => {
            if header(ui, t("Chapters"), true) {
                go(ui, id, Page::Main);
            }
            chapter_rows(ui, video, status);
        }
        Page::Clip => {
            if header(ui, t("Make a clip"), true) {
                go(ui, id, Page::Main);
            }
            super::player_view::clip::rows(ui, video);
            hint(
                ui,
                t(
                    "Ends where you are now, with the sound and subtitles you have on. Saved in Sajilo's folder with your videos.",
                ),
            );
        }
        Page::OpenIn => {
            if header(ui, t("Open in another player"), true) {
                go(ui, id, Page::Main);
            }
            super::player_view::outside::rows(ui, video);
            hint(
                ui,
                t(
                    "It starts where you are now. Leave Sajilo open: it keeps fetching the video. Your place there isn't brought back here.",
                ),
            );
        }
        Page::Main
        | Page::SubtitleTiming
        | Page::SubtitleStyle
        | Page::SecondSubtitle
        | Page::Learn => {
            header(ui, t("Settings"), false);
            menu_card(ui, |ui| {
                // A live channel plays at the live edge: there is nothing to speed up into.
                if video.live.is_none() {
                    let speed = status.speed;
                    if nav_row(ui, Icon::Gauge, t("Speed"), &speed_label(speed)).clicked() {
                        go(ui, id, Page::Speed);
                    }
                }
                let fit = picture_label(video.picture.0);
                if nav_row(ui, Icon::Scaling, t("Picture"), &fit).clicked() {
                    go(ui, id, Page::Picture);
                }
                if nav_row(ui, Icon::AudioLines, t("Sound"), &sound_label(video)).clicked() {
                    go(ui, id, Page::Sound);
                }
                let sleep = sleep_label(video.sleep, std::time::Instant::now())
                    .unwrap_or_else(|| t("Off").to_owned());
                if nav_row(ui, Icon::Moon, t("Sleep timer"), &sleep).clicked() {
                    go(ui, id, Page::Sleep);
                }
                // Only episodes share an opening; a movie shows it when it has one.
                let has_intro = video.heading.episode.is_some() || video.marks.intro.is_some();
                if video.live.is_none() && !video.state.chapters.is_empty() {
                    let count = video.state.chapters.len().to_string();
                    if nav_row(ui, Icon::List, t("Chapters"), &count).clicked() {
                        go(ui, id, Page::Chapters);
                    }
                }
                if video.live.is_none() && has_intro {
                    let intro = intro_label(video.marks.intro, video.intro_source);
                    if nav_row(ui, Icon::SkipForward, t("Intro"), &intro).clicked() {
                        go(ui, id, Page::Intro);
                    }
                }
            });
            ui.add_space(8.0);
            menu_card(ui, |ui| {
                if folded
                    && action_row(ui, Icon::PictureInPicture2, t("Mini-player"), &["P"]).clicked()
                {
                    actions.push(PlayerAction::TogglePip);
                    ui.close();
                }
                if action_row(ui, Icon::Pin, t("Float on top"), &["Shift", "P"]).clicked() {
                    actions.push(PlayerAction::TogglePopOut);
                    ui.close();
                }
                if action_row(ui, Icon::Camera, t("Screenshot"), &[]).clicked() {
                    screenshot(mpv);
                    ui.close();
                }
                if video.live.is_none()
                    && nav_row(ui, Icon::Clapperboard, t("Make a clip"), "").clicked()
                {
                    go(ui, id, Page::Clip);
                }
                if video.live.is_none()
                    && super::player_view::outside::any(ui)
                    && nav_row(ui, Icon::ExternalLink, t("Open in another player"), "").clicked()
                {
                    go(ui, id, Page::OpenIn);
                }
                if action_row(ui, Icon::Keyboard, t("Keyboard shortcuts"), &["?"]).clicked() {
                    toggle_shortcuts(ui.ctx());
                    ui.close();
                }
            });
        }
    }
}

/// The Audio & subtitles menu.
pub fn subtitles_menu(
    ui: &mut Ui,
    id: egui::Id,
    video: &VideoFrame<'_>,
    actions: &mut Vec<PlayerAction>,
) {
    let mpv = video.mpv;
    let (style, own) = video.subtitles;
    match page(ui, id) {
        Page::SubtitleTiming => {
            if header(ui, t("Subtitle timing"), true) {
                go(ui, id, Page::Main);
            }
            menu_card(ui, |ui| {
                adjust_delay(ui, mpv, "sub-delay", video.state.sub_delay, t("Subtitles"));
                menu_divider(ui);
                let sync_label = if video.subsync_busy {
                    t("Syncing to speech...")
                } else {
                    t("Sync to speech")
                };
                if ui
                    .add_enabled_ui(!video.subsync_busy, |ui| {
                        action_row(ui, Icon::AudioLines, sync_label, &[])
                    })
                    .inner
                    .clicked()
                {
                    actions.push(PlayerAction::SyncSubtitles);
                }
                if let Some(status) = video.subsync_status {
                    hint(ui, status);
                }
                speech_rows(ui, video.whisper, actions);
            });
            hint(
                ui,
                "Z shows them earlier, X later. Kept for this video and the rest of its release.",
            );
        }
        Page::SubtitleStyle => {
            if header(ui, t("Subtitle style"), true) {
                go(ui, id, Page::Main);
            }
            subtitle_look(ui, style, own, actions);
        }
        Page::SecondSubtitle => {
            if header(ui, t("Second subtitle"), true) {
                go(ui, id, Page::Main);
            }
            track_menu(ui, mpv, video.state, "sub", "secondary-sid");
            hint(
                ui,
                t(
                    "Shows at the top of the picture, with the first one at the bottom. Each title remembers it.",
                ),
            );
        }
        Page::Learn => {
            if header(ui, t("Learn a language"), true) {
                go(ui, id, Page::Main);
            }
            super::player_view::learn_menu(ui, video, actions);
            hint(
                ui,
                t(
                    "Click a word in the subtitles for what it means. It is looked up on Wiktionary, and by your own translation service if you set one up in Settings.",
                ),
            );
        }
        _ => {
            header(ui, t("Audio & subtitles"), false);
            menu_heading(ui, t("Audio"));
            track_menu(ui, mpv, video.state, "audio", "aid");
            ui.add_space(6.0);
            menu_heading(ui, t("Subtitles"));
            track_menu(ui, mpv, video.state, "sub", "sid");
            ui.add_space(8.0);
            menu_card(ui, |ui| {
                if switch_row(
                    ui,
                    video.catch_up,
                    t("After jumping back"),
                    t("Shows subtitles for 10 seconds, to catch a missed line"),
                ) {
                    actions.push(PlayerAction::SetCatchUp(!video.catch_up));
                }
                let second = showing_track(video.state, "sub", "secondary-sid");
                if nav_row(
                    ui,
                    Icon::Captions,
                    t("Second subtitle"),
                    second.as_deref().unwrap_or_else(|| t("Off")),
                )
                .clicked()
                {
                    go(ui, id, Page::SecondSubtitle);
                }
                let delay = video.state.sub_delay;
                if nav_row(ui, Icon::Timer, t("Timing"), &delay_label(delay)).clicked() {
                    go(ui, id, Page::SubtitleTiming);
                }
                let learning = if video.learn.choice.on {
                    t("On")
                } else {
                    t("Off")
                };
                if nav_row(ui, Icon::Languages, t("Learn a language"), learning).clicked() {
                    go(ui, id, Page::Learn);
                }
                // A live channel has no file to sync against, no title to search
                // subtitles for, and an outside file can't line up with it.
                let live = video.live.is_some();
                if !live {
                    let sync_label = if video.subsync_busy {
                        t("Syncing to speech...")
                    } else {
                        t("Sync to speech")
                    };
                    if ui
                        .add_enabled_ui(!video.subsync_busy, |ui| {
                            action_row(ui, Icon::AudioLines, sync_label, &[])
                        })
                        .inner
                        .clicked()
                    {
                        actions.push(PlayerAction::SyncSubtitles);
                    }
                }
                let scope = if own {
                    t("This title")
                } else {
                    t("All titles")
                };
                if nav_row(ui, Icon::Type, t("Style"), scope).clicked() {
                    go(ui, id, Page::SubtitleStyle);
                }
                if !live {
                    menu_divider(ui);
                    if action_row(ui, Icon::Search, t("Search online"), &[]).clicked() {
                        actions.push(PlayerAction::SearchSubtitles);
                        ui.close();
                    }
                    if action_row(ui, Icon::FolderOpen, t("Load from file"), &[]).clicked() {
                        ui.close();
                        if let Some(path) = rfd::FileDialog::new()
                            .add_filter(t("Subtitles"), &["srt", "vtt", "ass", "ssa", "sub"])
                            .pick_file()
                        {
                            mpv.command("sub-add", &[&path.to_string_lossy(), "select"]);
                        }
                    }
                }
            });
        }
    }
}

// ---------------------------------------------------------------- the parts

/// How the picture can fill the player.
const FITS: [(torrent::library::VideoFit, &str, &str); 3] = [
    (
        torrent::library::VideoFit::Fit,
        "Fit",
        "Shows the whole picture",
    ),
    (
        torrent::library::VideoFit::Fill,
        "Fill",
        "Fills the screen, cropping the edges",
    ),
    (
        torrent::library::VideoFit::Stretch,
        "Stretch",
        "Fills the screen, stretching the picture",
    ),
];

/// Height of a header, a link row and an action row.
const ROW: f32 = 40.0;

/// A page's title. Sub-pages get a back arrow, and the whole header goes back.
/// Returns whether it was clicked.
pub fn header(ui: &mut Ui, title: &str, back: bool) -> bool {
    let title = crate::ui::i18n::t(title);
    let sense = if back { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), sense);
    let response = if back {
        access::button(response, &tf(format!("Back from {title}")))
            .on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        access::name(response, egui::Role::Label, title)
    };
    let painter = ui.painter();
    let mut left = rect.left() + 8.0;
    if back {
        if response.hovered() {
            painter.rect_filled(rect, theme::RADIUS_SM, Color32::from_white_alpha(12));
        }
        painter.text(
            pos2(left + 8.0, rect.center().y),
            Align2::CENTER_CENTER,
            icons::icon(Icon::ChevronLeft),
            FontId::proportional(18.0),
            Color32::WHITE,
        );
        left += 24.0;
    }
    painter.text(
        pos2(left, rect.center().y),
        Align2::LEFT_CENTER,
        title,
        FontId::proportional(16.0),
        Color32::WHITE,
    );
    ui.add_space(6.0);
    response.clicked()
}

/// A row that opens a page: icon, name, its current value and a chevron.
fn nav_row(ui: &mut Ui, icon: Icon, title: &str, value: &str) -> egui::Response {
    let title = crate::ui::i18n::t(title);
    let (rect, response) = row_frame(ui, icon, title, &format!("{title}: {value}"));
    let painter = ui.painter();
    let chevron = pos2(rect.right() - 16.0, rect.center().y);
    painter.text(
        chevron,
        Align2::CENTER_CENTER,
        icons::icon(Icon::ChevronRight),
        FontId::proportional(15.0),
        theme::muted(),
    );
    painter.text(
        pos2(chevron.x - 14.0, rect.center().y),
        Align2::RIGHT_CENTER,
        value,
        FontId::proportional(13.0),
        theme::muted(),
    );
    response
}

/// A row that does something at once, with its keys on the right.
pub fn action_row(ui: &mut Ui, icon: Icon, title: &str, keys: &[&str]) -> egui::Response {
    let title = crate::ui::i18n::t(title);
    let (rect, response) = row_frame(ui, icon, title, title);
    keycaps(
        ui.painter(),
        rect.right() - 10.0,
        rect.center().y,
        keys,
        Color32::from_white_alpha(10),
    );
    response
}

/// Allocates a link or action row and draws what they share: the hover wash,
/// the icon and the name.
fn row_frame(ui: &mut Ui, icon: Icon, title: &str, spoken: &str) -> (Rect, egui::Response) {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
    let response = access::button(response, spoken).on_hover_cursor(egui::CursorIcon::PointingHand);
    let hover = ui
        .ctx()
        .animate_bool_with_time(response.id, response.hovered(), theme::HOVER_SECS);
    let painter = ui.painter();
    if hover > 0.0 {
        painter.rect_filled(
            rect,
            theme::RADIUS_SM,
            Color32::from_white_alpha(alpha(14.0 * hover)),
        );
    }
    painter.text(
        pos2(rect.left() + 20.0, rect.center().y),
        Align2::CENTER_CENTER,
        icons::icon(icon),
        FontId::proportional(15.0),
        Color32::from_white_alpha(210),
    );
    painter.text(
        pos2(rect.left() + 42.0, rect.center().y),
        Align2::LEFT_CENTER,
        title,
        FontId::proportional(14.0),
        Color32::from_white_alpha(230),
    );
    (rect, response)
}

/// Draws keys as keycaps ending at `right`, centred on `mid`. Returns where the
/// leftmost cap starts. The shortcuts sheet uses the same caps.
pub fn keycaps(painter: &egui::Painter, right: f32, mid: f32, keys: &[&str], fill: Color32) -> f32 {
    let mut right = right;
    for key in keys.iter().rev() {
        let galley = painter.layout_no_wrap(
            t(key).to_owned(),
            FontId::proportional(12.0),
            Color32::WHITE,
        );
        let cap = Rect::from_min_max(
            pos2(right - (galley.size().x + 14.0).max(24.0), mid - 11.0),
            pos2(right, mid + 11.0),
        );
        painter.rect_filled(cap, theme::RADIUS_XS, fill);
        painter.rect_stroke(
            cap,
            theme::RADIUS_XS,
            Stroke::new(1.0, Color32::from_white_alpha(40)),
            egui::StrokeKind::Inside,
        );
        painter.galley(cap.center() - galley.size() / 2.0, galley, Color32::WHITE);
        right = cap.left() - 5.0;
    }
    right
}

/// The chapters: each one's start and name, the one playing marked; a click
/// jumps there.
fn chapter_rows(ui: &mut Ui, video: &VideoFrame<'_>, status: &Status) {
    let chapters = &video.state.chapters;
    let now = chapters
        .iter()
        .rposition(|c| c.start <= status.position + 0.5);
    menu_card(ui, |ui| {
        for (i, chapter) in chapters.iter().enumerate() {
            let named = super::player_view::meaningful_chapter(&chapter.title);
            let name = if named {
                chapter.title.trim().to_owned()
            } else {
                tf(format!("Chapter {}", i + 1))
            };
            let start = theme::format_time(chapter.start);
            if menu_row(ui, now == Some(i), None, &name, &start).clicked() {
                let to = format!("{:.3}", chapter.start);
                video.mpv.command("seek", &[&to, "absolute"]);
            }
        }
    });
}

/// "Only for this title" under the Picture and Sound pages: on, the title
/// keeps its own look; off, changes apply to every title. Live TV has no
/// title, so its changes always apply everywhere.
fn scope_switch(ui: &mut Ui, video: &VideoFrame<'_>, actions: &mut Vec<PlayerAction>) {
    if video.live.is_some() {
        return;
    }
    let (picture, own) = video.picture;
    ui.add_space(6.0);
    menu_card(ui, |ui| {
        if switch_row(
            ui,
            own,
            t("Only for this title"),
            if own {
                t("Other titles keep the default")
            } else {
                t("Changes apply to every title")
            },
        ) {
            actions.push(PlayerAction::SetLook {
                look: (!own).then_some(picture),
                own: true,
            });
        }
    });
}

/// A muted note under a page's controls.
fn hint(ui: &mut Ui, text: &str) {
    let text = crate::ui::i18n::t(text);
    ui.add_space(6.0);
    theme::note(
        ui,
        8,
        egui::RichText::new(text).size(12.0).color(theme::muted()),
    );
}

/// Every popup's frame, shared with the keyboard shortcuts sheet.
pub fn panel_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(PANEL_FILL)
        .stroke(Stroke::new(1.0, theme::border()))
        .corner_radius(theme::RADIUS_LG)
        .inner_margin(egui::Margin::same(10))
        .shadow(egui::epaint::Shadow {
            offset: [0, 14],
            blur: 36,
            spread: 0,
            color: Color32::from_black_alpha(150),
        })
}

/// The fill of every player panel.
pub const PANEL_FILL: Color32 = theme::PLAYER_PANEL;

// ---------------------------------------------------------------- labels (pure)

/// One line on what each enhancement does.
const fn shader_detail(preset: torrent::player::ShaderPreset) -> &'static str {
    use torrent::player::ShaderPreset;
    match preset {
        ShaderPreset::Off => "The picture as it is",
        ShaderPreset::Sharp => "Sharper upscaling (AMD FSR)",
        ShaderPreset::Light => "A lighter sharpen for older computers",
        ShaderPreset::Anime => "Anime4K, for drawn shows",
    }
}

/// "Fit", or "Fit · Sharp" when an enhancement is on.
fn picture_label(picture: Picture) -> String {
    let fit = FITS
        .iter()
        .find(|f| f.0 == picture.fit)
        .map_or_else(|| t("Fit"), |f| f.1);
    if picture.shader == torrent::player::ShaderPreset::Off {
        fit.to_owned()
    } else {
        format!("{fit} · {}", picture.shader.label())
    }
}

/// "Levelled" when loudness levelling is on, else the audio delay.
fn sound_label(video: &VideoFrame<'_>) -> String {
    let delay = delay_label(video.state.audio_delay);
    if video.picture.0.loudness {
        format!("Levelled · {delay}")
    } else {
        delay
    }
}

/// "Normal" for 1×, else the speed such as "1.25×".
fn speed_label(speed: f64) -> String {
    if (speed - 1.0).abs() < 0.01 {
        t("Normal").to_owned()
    } else {
        format_speed(speed)
    }
}

/// A timing offset as words: "In sync", "0.3 s earlier", "1.2 s later".
pub fn delay_label(delay: f64) -> String {
    if delay.abs() < 0.05 {
        t("In sync").to_owned()
    } else if delay < 0.0 {
        tf(format!("{:.1} s earlier", -delay))
    } else {
        tf(format!("{delay:.1} s later"))
    }
}

/// When the sleep timer will pause, as words, or `None` when it's off.
fn sleep_label(sleep: SleepTimer, now: std::time::Instant) -> Option<String> {
    match sleep {
        SleepTimer::Off => None,
        SleepTimer::EndOfVideo => Some(t("at the end of this video").to_owned()),
        SleepTimer::At(_) => sleep.minutes_left(now).map(|m| tf(format!("in {m} min"))),
    }
}

/// The sleep timer's choices, in menu order.
fn sleep_choices(live: bool) -> Vec<(SleepChoice, String)> {
    let mut list = vec![(SleepChoice::Off, t("Off").to_owned())];
    list.extend(
        CHOICES
            .iter()
            .map(|&m| (SleepChoice::Minutes(m), tf(format!("{m} minutes")))),
    );
    // A channel has no end.
    if !live {
        list.push((SleepChoice::EndOfVideo, t("End of this video").to_owned()));
    }
    list
}

/// Which choice is ticked: Off, End of video, or none for a running countdown
/// (its time left shows under the list instead).
const fn sleep_choice_index(sleep: SleepTimer) -> Option<usize> {
    match sleep {
        SleepTimer::Off => Some(0),
        SleepTimer::EndOfVideo => Some(CHOICES.len() + 1),
        SleepTimer::At(_) => None,
    }
}

/// The Intro row's detail: where the opening's times came from.
fn intro_label(intro: Option<(f64, f64)>, source: Option<torrent::player::IntroSource>) -> String {
    use torrent::player::IntroSource;
    match (intro, source) {
        (Some((from, to)), Some(source)) => {
            let by = match source {
                IntroSource::Chapters => t("Chapters"),
                IntroSource::IntroDb => "IntroDB",
                IntroSource::Marker => t("Yours"),
            };
            format!(
                "{by} · {} – {}",
                theme::format_time(from),
                theme::format_time(to)
            )
        }
        _ => t("Not found").to_owned(),
    }
}

/// Make subtitles from speech (`E5`), once a model is downloaded.
fn speech_rows(
    ui: &mut Ui,
    whisper: &torrent::controller::WhisperView,
    actions: &mut Vec<PlayerAction>,
) {
    use torrent::transcribe::Output;
    if !whisper.available {
        return;
    }
    menu_divider(ui);
    if !whisper.models.iter().any(|m| m.downloaded) {
        hint(
            ui,
            t("Download a speech model in Settings to make subtitles from speech."),
        );
        return;
    }
    let mut rows = vec![
        (Output::Spoken, t("Make subtitles from speech").to_owned()),
        (Output::English, t("Make English subtitles").to_owned()),
    ];
    if whisper.translator_ready {
        rows.push((
            Output::Translated,
            tf(format!("Make subtitles in {}", whisper.translate_target)),
        ));
    }
    for (output, label) in rows {
        if ui
            .add_enabled_ui(!whisper.busy, |ui| {
                action_row(ui, Icon::AudioLines, &label, &[])
            })
            .inner
            .clicked()
        {
            actions.push(PlayerAction::MakeSubtitles(output));
        }
    }
    if let Some(status) = &whisper.status {
        hint(ui, status);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speeds_read_as_words() {
        assert_eq!(speed_label(1.0), "Normal");
        assert_eq!(speed_label(1.25), "1.25×");
        assert_eq!(speed_label(0.5), "0.5×");
        assert!(SPEEDS.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn delays_read_as_words() {
        assert_eq!(delay_label(0.0), "In sync");
        assert_eq!(delay_label(0.04), "In sync");
        assert_eq!(delay_label(-0.3), "0.3 s earlier");
        assert_eq!(delay_label(1.2), "1.2 s later");
    }

    #[test]
    fn sleep_menu_ticks_the_right_choice() {
        let now = std::time::Instant::now();
        assert_eq!(sleep_choices(true).len() + 1, sleep_choices(false).len());
        let choices = sleep_choices(false);
        assert_eq!(choices.len(), CHOICES.len() + 2);
        assert_eq!(sleep_choice_index(SleepTimer::Off), Some(0));
        let end = sleep_choice_index(SleepTimer::EndOfVideo).unwrap_or_default();
        assert_eq!(choices[end].0, SleepChoice::EndOfVideo);
        assert_eq!(sleep_choice_index(SleepTimer::minutes(30, now)), None);
        assert_eq!(sleep_label(SleepTimer::Off, now), None);
        assert_eq!(
            sleep_label(SleepTimer::minutes(30, now), now).as_deref(),
            Some("in 30 min")
        );
    }
}
