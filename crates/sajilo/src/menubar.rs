//! The macOS menu bar: Sajilo, File, View, Playback, Window and Help.
//!
//! Items with a shortcut take the key before egui sees it, so every such
//! item does the same thing as the in-app shortcut. Copy, paste and the
//! playback keys (space, arrows) stay out of the menus so text fields and
//! the player keep them. Elsewhere this module does nothing.

/// What a menu item asks the app to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuCommand {
    Settings,
    CheckUpdates,
    AddMedia,
    Home,
    Series,
    Movies,
    LiveTv,
    Library,
    Downloads,
    Search,
    FullScreen,
    Appearance,
    PlayPause,
    NextEpisode,
    Back10,
    Forward10,
    Shortcuts,
    ReportProblem,
    Quit,
}

/// Every command with the id its menu item carries.
const IDS: [(&str, MenuCommand); 19] = [
    ("settings", MenuCommand::Settings),
    ("check-updates", MenuCommand::CheckUpdates),
    ("add-media", MenuCommand::AddMedia),
    ("home", MenuCommand::Home),
    ("series", MenuCommand::Series),
    ("movies", MenuCommand::Movies),
    ("live-tv", MenuCommand::LiveTv),
    ("library", MenuCommand::Library),
    ("downloads", MenuCommand::Downloads),
    ("search", MenuCommand::Search),
    ("full-screen", MenuCommand::FullScreen),
    ("appearance", MenuCommand::Appearance),
    ("play-pause", MenuCommand::PlayPause),
    ("next-episode", MenuCommand::NextEpisode),
    ("back-10", MenuCommand::Back10),
    ("forward-10", MenuCommand::Forward10),
    ("shortcuts", MenuCommand::Shortcuts),
    ("report-problem", MenuCommand::ReportProblem),
    ("quit", MenuCommand::Quit),
];

/// The command a menu item's id stands for.
#[must_use]
#[cfg_attr(
    not(any(target_os = "macos", test)),
    expect(dead_code, reason = "menus are macOS only")
)]
pub fn command_for(id: &str) -> Option<MenuCommand> {
    IDS.iter().find(|(key, _)| *key == id).map(|(_, c)| *c)
}

/// The id a command's menu item carries.
#[cfg_attr(
    not(any(target_os = "macos", test)),
    expect(dead_code, reason = "menus are macOS only")
)]
fn id_of(command: MenuCommand) -> &'static str {
    IDS.iter()
        .find(|(_, c)| *c == command)
        .map_or("", |(key, _)| key)
}

/// Builds the menu bar; menu clicks wake `ctx`.
#[cfg(target_os = "macos")]
pub fn install(ctx: &eframe::egui::Context) {
    if let Err(e) = mac::install(ctx) {
        tracing::warn!("menu bar: {e}");
    }
}

/// Other systems keep their menus in the window.
#[cfg(not(target_os = "macos"))]
pub const fn install(_ctx: &eframe::egui::Context) {}

/// The menu items chosen since the last call.
#[cfg(target_os = "macos")]
#[must_use]
pub fn take() -> Vec<MenuCommand> {
    mac::take()
}

/// Other systems have no menu bar to choose from.
#[cfg(not(target_os = "macos"))]
#[must_use]
pub const fn take() -> Vec<MenuCommand> {
    Vec::new()
}

#[cfg(target_os = "macos")]
mod mac {
    use std::sync::mpsc::{Receiver, channel};
    use std::sync::{Mutex, OnceLock};

    use muda::accelerator::{Accelerator, Code, Modifiers};
    use muda::{AboutMetadata, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};

    use super::{MenuCommand, command_for, id_of};

    static CHOSEN: OnceLock<Mutex<Receiver<MenuCommand>>> = OnceLock::new();

    fn item(text: &str, command: MenuCommand, keys: Option<Accelerator>) -> MenuItem {
        MenuItem::with_id(id_of(command), text, true, keys)
    }

    fn cmd(code: Code) -> Accelerator {
        Accelerator::new(Some(Modifiers::SUPER), code)
    }

    pub fn install(ctx: &eframe::egui::Context) -> Result<(), muda::Error> {
        if CHOSEN.get().is_some() {
            return Ok(());
        }
        let sep = PredefinedMenuItem::separator;
        let about = AboutMetadata {
            name: Some("Sajilo".to_owned()),
            version: Some(env!("CARGO_PKG_VERSION").to_owned()),
            ..AboutMetadata::default()
        };
        let app = Submenu::with_items(
            "Sajilo",
            true,
            &[
                &PredefinedMenuItem::about(Some("About Sajilo"), Some(about)),
                &item("Check for Updates…", MenuCommand::CheckUpdates, None),
                &sep(),
                &item("Settings…", MenuCommand::Settings, Some(cmd(Code::Comma))),
                &sep(),
                &PredefinedMenuItem::services(None),
                &sep(),
                &PredefinedMenuItem::hide(None),
                &PredefinedMenuItem::hide_others(None),
                &PredefinedMenuItem::show_all(None),
                &sep(),
                &item("Quit Sajilo", MenuCommand::Quit, Some(cmd(Code::KeyQ))),
            ],
        )?;
        let file = Submenu::with_items(
            "File",
            true,
            &[&item(
                "Add Media…",
                MenuCommand::AddMedia,
                Some(cmd(Code::KeyN)),
            )],
        )?;
        let view = Submenu::with_items(
            "View",
            true,
            &[
                &item("Home", MenuCommand::Home, None),
                &item("Series", MenuCommand::Series, None),
                &item("Movies", MenuCommand::Movies, None),
                &item("Live TV", MenuCommand::LiveTv, None),
                &item("Library", MenuCommand::Library, None),
                &item("Downloads", MenuCommand::Downloads, None),
                &sep(),
                &item("Search", MenuCommand::Search, Some(cmd(Code::KeyK))),
                &sep(),
                &item("Switch Light/Dark", MenuCommand::Appearance, None),
                &item(
                    "Enter Full Screen",
                    MenuCommand::FullScreen,
                    Some(Accelerator::new(
                        Some(Modifiers::SUPER | Modifiers::CONTROL),
                        Code::KeyF,
                    )),
                ),
            ],
        )?;
        let playback = Submenu::with_items(
            "Playback",
            true,
            &[
                &item("Play/Pause", MenuCommand::PlayPause, None),
                &item("Next Episode", MenuCommand::NextEpisode, None),
                &sep(),
                &item("Back 10 Seconds", MenuCommand::Back10, None),
                &item("Forward 10 Seconds", MenuCommand::Forward10, None),
            ],
        )?;
        let window = Submenu::with_items(
            "Window",
            true,
            &[
                &PredefinedMenuItem::minimize(None),
                &PredefinedMenuItem::maximize(None),
                &sep(),
                &PredefinedMenuItem::bring_all_to_front(None),
            ],
        )?;
        let help = Submenu::with_items(
            "Help",
            true,
            &[
                &item("Keyboard Shortcuts", MenuCommand::Shortcuts, None),
                &item("Report a Problem…", MenuCommand::ReportProblem, None),
            ],
        )?;
        let menu = Menu::with_items(&[&app, &file, &view, &playback, &window, &help])?;
        menu.init_for_nsapp();
        window.set_as_windows_menu_for_nsapp();
        help.set_as_help_menu_for_nsapp();

        let (tx, rx) = channel();
        let ctx = ctx.clone();
        let tx = Mutex::new(tx);
        MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
            if let Some(command) = command_for(event.id().as_ref())
                && let Ok(tx) = tx.lock()
            {
                let _closed_on_exit = tx.send(command);
                ctx.request_repaint();
            }
        }));
        let _set_once = CHOSEN.set(Mutex::new(rx));
        // The menus live as long as the app.
        std::mem::forget(menu);
        Ok(())
    }

    pub fn take() -> Vec<MenuCommand> {
        CHOSEN
            .get()
            .and_then(|rx| rx.lock().ok().map(|rx| rx.try_iter().collect()))
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::{IDS, command_for, id_of};

    #[test]
    fn every_command_round_trips_through_its_id() {
        for (id, command) in IDS {
            assert_eq!(command_for(id), Some(command));
            assert_eq!(id_of(command), id);
        }
        assert_eq!(command_for("nope"), None);
    }
}
