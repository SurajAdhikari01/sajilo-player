//! Makes `sajilo://` links open Sajilo.
//!
//! - Windows: the installer registers the scheme; a portable copy registers
//!   itself for the current user at start (`HKCU\Software\Classes\sajilo`). The
//!   link arrives as an argument, which a running copy receives through the
//!   single-instance inbox.
//! - Linux: a `.desktop` entry in `~/.local/share/applications` claims
//!   `x-scheme-handler/sajilo`; the link arrives as an argument as on Windows.
//! - macOS: the app bundle's `Info.plist` claims the scheme, and the link
//!   arrives as an Apple Event ("get URL"), which [`listen`] hands to the inbox.

use crate::single_instance::Mailbox;

/// Registers the scheme for this user where the system allows an app to do
/// it itself; macOS reads it from the bundle instead.
#[cfg_attr(
    target_os = "macos",
    expect(clippy::missing_const_for_fn, reason = "does work on other systems")
)]
pub fn register() {
    #[cfg(windows)]
    windows::register();
    #[cfg(all(unix, not(target_os = "macos")))]
    linux::register();
}

/// Starts receiving links the system sends while Sajilo runs (macOS only;
/// elsewhere they come as arguments).
#[cfg_attr(
    not(target_os = "macos"),
    expect(clippy::missing_const_for_fn, reason = "does work on macOS only")
)]
pub fn listen(mailbox: &Mailbox) {
    #[cfg(target_os = "macos")]
    macos::listen(mailbox.clone());
    #[cfg(not(target_os = "macos"))]
    let _ = mailbox;
}

/// The `.desktop` entry that makes Linux desktops open `sajilo://` links with
/// `exe`.
#[cfg_attr(
    all(not(test), any(windows, target_os = "macos")),
    expect(dead_code, reason = "Linux only")
)]
fn desktop_entry(exe: &str) -> String {
    let quoted = format!("\"{}\"", exe.replace('\\', "\\\\").replace('"', "\\\""));
    format!(
        "[Desktop Entry]\nType=Application\nName=Sajilo\nComment=Stream shows from torrents\nExec={quoted} %u\nIcon=sajilo\nStartupWMClass=sajilo\nTerminal=false\nCategories=AudioVideo;Video;Player;\nMimeType=x-scheme-handler/sajilo;x-scheme-handler/magnet;\nNoDisplay=false\n"
    )
}

/// The registry values that make Windows open `sajilo://` links with `exe`:
/// (key, value name or empty for the default, data).
#[cfg_attr(
    all(not(test), not(windows)),
    expect(dead_code, reason = "Windows only")
)]
fn registry_entries(exe: &str) -> Vec<(String, &'static str, String)> {
    let root = r"HKCU\Software\Classes\sajilo".to_owned();
    vec![
        (root.clone(), "", "URL:Sajilo link".to_owned()),
        (root.clone(), "URL Protocol", String::new()),
        (format!(r"{root}\DefaultIcon"), "", format!("\"{exe}\",0")),
        (
            format!(r"{root}\shell\open\command"),
            "",
            format!("\"{exe}\" \"%1\""),
        ),
    ]
}

#[cfg(windows)]
mod windows {
    use std::os::windows::process::CommandExt as _;
    use std::process::Command;

    /// Starts `reg.exe` without flashing a console window.
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    fn reg(args: &[&str]) -> bool {
        Command::new("reg")
            .args(args)
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .is_ok_and(|o| o.status.success())
    }

    pub fn register() {
        let Ok(exe) = std::env::current_exe() else {
            return;
        };
        let exe = exe.to_string_lossy().into_owned();
        let entries = super::registry_entries(&exe);
        // Already pointing at this copy: nothing to do.
        let command = format!("\"{exe}\" \"%1\"");
        let current = Command::new("reg")
            .args([
                "query",
                r"HKCU\Software\Classes\sajilo\shell\open\command",
                "/ve",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default();
        if current.contains(&command) {
            return;
        }
        for (key, name, data) in &entries {
            let ok = if name.is_empty() {
                reg(&["add", key, "/ve", "/d", data, "/f"])
            } else {
                reg(&["add", key, "/v", name, "/d", data, "/f"])
            };
            if !ok {
                tracing::warn!(key, "couldn't register sajilo:// links");
                return;
            }
        }
        tracing::info!("registered sajilo:// links");
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod linux {
    use std::path::Path;
    use std::process::Command;

    /// Puts the app's icon where desktops look for the one the entry names.
    fn save_icon(data: &Path) {
        for size in [48, 128, 256, 512] {
            let dir = data.join(format!("icons/hicolor/{size}x{size}/apps"));
            let path = dir.join("sajilo.png");
            if path.exists() {
                continue;
            }
            let saved = std::fs::create_dir_all(&dir)
                .map_err(anyhow::Error::from)
                .and_then(|()| Ok(std::fs::write(&path, crate::app_icon::png(size)?)?));
            if let Err(e) = saved {
                tracing::warn!(error = %e, "couldn't save the app's icon");
                return;
            }
        }
    }

    pub fn register() {
        let (Ok(exe), Some(data)) = (
            std::env::current_exe(),
            std::env::var_os("XDG_DATA_HOME")
                .map(std::path::PathBuf::from)
                .or_else(|| {
                    std::env::var_os("HOME").map(|h| std::path::Path::new(&h).join(".local/share"))
                }),
        ) else {
            return;
        };
        save_icon(&data);
        let dir = data.join("applications");
        let path = dir.join("sajilo.desktop");
        let entry = super::desktop_entry(&exe.to_string_lossy());
        if std::fs::read_to_string(&path).is_ok_and(|old| old == entry) {
            return;
        }
        if let Err(e) = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&path, entry)) {
            tracing::warn!(error = %e, "couldn't register sajilo:// links");
            return;
        }
        // Missing on some desktops; the .desktop entry alone is often enough.
        let _ = Command::new("xdg-mime")
            .args(["default", "sajilo.desktop", "x-scheme-handler/sajilo"])
            .status();
        let _ = Command::new("update-desktop-database").arg(&dir).status();
        tracing::info!("registered sajilo:// links");
    }
}

#[cfg(target_os = "macos")]
#[expect(
    unsafe_code,
    reason = "macOS hands links over only through an Objective-C Apple Event handler"
)]
mod macos {
    use objc2::rc::Retained;
    use objc2::runtime::NSObject;
    use objc2::{AllocAnyThread, DefinedClass, define_class, msg_send, sel};
    use objc2_foundation::{NSAppleEventDescriptor, NSAppleEventManager};

    use crate::single_instance::Mailbox;

    /// `'GURL'`: the Internet event class and its "get URL" event.
    const GET_URL: u32 = u32::from_be_bytes(*b"GURL");
    /// `'----'`: the event's direct object, the link.
    const DIRECT_OBJECT: u32 = u32::from_be_bytes(*b"----");

    define_class!(
        #[unsafe(super(NSObject))]
        #[name = "SajiloLinkHandler"]
        #[ivars = Mailbox]
        struct LinkHandler;

        impl LinkHandler {
            #[unsafe(method(handleGetURLEvent:withReplyEvent:))]
            fn handle_get_url(
                &self,
                event: &NSAppleEventDescriptor,
                _reply: &NSAppleEventDescriptor,
            ) {
                // Typed bindings for this need another crate; the call is plain.
                let link_object: Option<Retained<NSAppleEventDescriptor>> =
                    unsafe { msg_send![event, paramDescriptorForKeyword: DIRECT_OBJECT] };
                let link = link_object
                    .and_then(|d| d.stringValue())
                    .map(|s| s.to_string());
                if let Some(link) = link {
                    tracing::info!("link from macOS");
                    self.ivars().send(vec![link]);
                }
            }
        }
    );

    impl LinkHandler {
        fn new(mailbox: Mailbox) -> Retained<Self> {
            let this = Self::alloc().set_ivars(mailbox);
            unsafe { msg_send![super(this), init] }
        }
    }

    pub fn listen(mailbox: Mailbox) {
        let handler = LinkHandler::new(mailbox);
        let manager = NSAppleEventManager::sharedAppleEventManager();
        let handler_object: &NSObject = &handler;
        unsafe {
            let (): () = msg_send![
                &*manager,
                setEventHandler: handler_object,
                andSelector: sel!(handleGetURLEvent:withReplyEvent:),
                forEventClass: GET_URL,
                andEventID: GET_URL
            ];
        }
        // The manager doesn't keep its handler alive; it lives as long as the app.
        std::mem::forget(handler);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linux_entry_claims_the_scheme_with_this_exe() {
        let entry = desktop_entry("/opt/Sajilo App/sajilo");
        assert!(entry.contains("Exec=\"/opt/Sajilo App/sajilo\" %u\n"));
        assert!(entry.contains("MimeType=x-scheme-handler/sajilo;"));
        // The icon is found by name, the window by its class.
        assert!(entry.contains("Icon=sajilo\n") && entry.contains("StartupWMClass=sajilo\n"));
    }

    #[test]
    fn windows_entries_open_links_with_this_exe() {
        let entries = registry_entries(r"C:\Sajilo\sajilo.exe");
        assert!(entries.iter().any(|(_, name, _)| *name == "URL Protocol"));
        assert!(
            entries
                .iter()
                .any(|(key, _, data)| key.ends_with(r"shell\open\command")
                    && data == r#""C:\Sajilo\sajilo.exe" "%1""#)
        );
    }
}
