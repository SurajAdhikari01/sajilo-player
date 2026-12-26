//! Optional OS-native desktop notifications (`B5`): the system notification
//! centre on macOS, toasts on Windows, `notify-send` elsewhere.

/// Sends a best-effort, non-blocking OS notification.
pub fn send(title: &str, body: &str) {
    let title = title.to_owned();
    let body = body.to_owned();
    tokio::task::spawn_blocking(move || {
        let _ = send_os(&title, &body);
    });
}

/// Asks the system for permission to notify, once, so the prompt appears
/// when the viewer turns notifications on rather than at the first episode.
#[cfg(target_os = "macos")]
pub fn prepare() {
    tokio::task::spawn_blocking(|| {
        let _ = mac::ready();
    });
}

/// Elsewhere nothing needs asking for ahead of time.
#[cfg(not(target_os = "macos"))]
pub const fn prepare() {}

#[cfg(target_os = "macos")]
#[expect(
    clippy::unnecessary_wraps,
    reason = "the same signature as on Windows and Linux, where it can fail"
)]
fn send_os(title: &str, body: &str) -> std::io::Result<()> {
    if mac::ready() {
        mac::post(title, body);
        return Ok(());
    }
    // Not running from Sajilo.app (a development build): macOS notifies only for
    // bundles. AppleScript could, but a click on that opens Script Editor.
    tracing::info!("no notification: not running from Sajilo.app");
    Ok(())
}

#[cfg(target_os = "windows")]
fn send_os(title: &str, body: &str) -> std::io::Result<()> {
    let ps = powershell_script();
    let _ = crate::tools::quiet("powershell")
        .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", ps])
        .env("SAJILO_NOTIFY_TITLE", title)
        .env("SAJILO_NOTIFY_BODY", body)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()?;
    Ok(())
}

#[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
fn send_os(title: &str, body: &str) -> std::io::Result<()> {
    let _ = std::process::Command::new("notify-send")
        .arg(title)
        .arg(body)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()?;
    Ok(())
}

/// Notifications through `UNUserNotificationCenter`, shown as coming from
/// Sajilo, with its icon, and listed under Sajilo in System Settings.
#[cfg(target_os = "macos")]
#[expect(
    unsafe_code,
    reason = "the notification centre's delegate is an Objective-C class"
)]
mod mac {
    use std::sync::OnceLock;

    use block2::{DynBlock, RcBlock};
    use objc2::rc::Retained;
    use objc2::runtime::{Bool, NSObject, NSObjectProtocol, ProtocolObject};
    use objc2::{AllocAnyThread as _, define_class, msg_send};
    use objc2_foundation::{NSBundle, NSError, NSString};
    use objc2_user_notifications::{
        UNAuthorizationOptions, UNMutableNotificationContent, UNNotification,
        UNNotificationPresentationOptions, UNNotificationRequest, UNNotificationSound,
        UNUserNotificationCenter, UNUserNotificationCenterDelegate,
    };

    define_class!(
        /// Lets banners show while Sajilo is the front app too; by default
        /// macOS hides an app's own notifications while it's in front.
        #[unsafe(super(NSObject))]
        #[name = "SajiloNotificationDelegate"]
        struct Delegate;

        unsafe impl NSObjectProtocol for Delegate {}

        unsafe impl UNUserNotificationCenterDelegate for Delegate {
            #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
            fn will_present(
                &self,
                _center: &UNUserNotificationCenter,
                _notification: &UNNotification,
                handler: &DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
            ) {
                handler.call((UNNotificationPresentationOptions::Banner
                    | UNNotificationPresentationOptions::List
                    | UNNotificationPresentationOptions::Sound,));
            }
        }
    );

    impl Delegate {
        fn new() -> Retained<Self> {
            let this = Self::alloc().set_ivars(());
            // SAFETY: NSObject's `init` on a freshly allocated object.
            unsafe { msg_send![super(this), init] }
        }
    }

    /// Whether native notifications can be used: Sajilo runs from its app
    /// bundle (the centre throws without one). Sets up the delegate and asks
    /// for permission the first time.
    pub fn ready() -> bool {
        static READY: OnceLock<bool> = OnceLock::new();
        *READY.get_or_init(|| {
            if NSBundle::mainBundle().bundleIdentifier().is_none() {
                return false;
            }
            let center = UNUserNotificationCenter::currentNotificationCenter();
            let delegate = Delegate::new();
            center.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
            // The centre holds its delegate weakly; keep ours for the app's life.
            std::mem::forget(delegate);
            let answered = RcBlock::new(|granted: Bool, _error: *mut NSError| {
                tracing::info!(granted = granted.as_bool(), "notification permission");
            });
            center.requestAuthorizationWithOptions_completionHandler(
                UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound,
                &answered,
            );
            true
        })
    }

    pub fn post(title: &str, body: &str) {
        let content = UNMutableNotificationContent::new();
        content.setTitle(&NSString::from_str(title));
        content.setBody(&NSString::from_str(body));
        content.setSound(Some(&UNNotificationSound::defaultSound()));
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let id = NSString::from_str(&format!("sajilo-{nanos}"));
        let request =
            UNNotificationRequest::requestWithIdentifier_content_trigger(&id, &content, None);
        let done = RcBlock::new(|error: *mut NSError| {
            if !error.is_null() {
                tracing::warn!("macOS refused a notification (permission off?)");
            }
        });
        UNUserNotificationCenter::currentNotificationCenter()
            .addNotificationRequest_withCompletionHandler(&request, Some(&done));
    }
}

/// Returns a static `PowerShell` toast script reading `SAJILO_NOTIFY_TITLE` and `SAJILO_NOTIFY_BODY` from env vars.
#[cfg_attr(
    all(not(target_os = "windows"), not(test)),
    expect(dead_code, reason = "tested cross-platform")
)]
const fn powershell_script() -> &'static str {
    "[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] > $null; \
     $xml = [Windows.UI.Notifications.ToastNotificationManager]::GetTemplateContent([Windows.UI.Notifications.ToastTemplateType]::ToastText02); \
     $texts = $xml.GetElementsByTagName('text'); \
     $texts.Item(0).AppendChild($xml.CreateTextNode($env:SAJILO_NOTIFY_TITLE)) > $null; \
     $texts.Item(1).AppendChild($xml.CreateTextNode($env:SAJILO_NOTIFY_BODY)) > $null; \
     $toast = [Windows.UI.Notifications.ToastNotification]::new($xml); \
     [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier('Sajilo').Show($toast);"
}

/// Escapes single quotes and newlines for a `PowerShell` single-quoted string.
#[must_use]
pub fn escape_ps(input: &str) -> String {
    input.replace('\'', "''").replace(['\r', '\n'], " ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_powershell_safely() {
        assert_eq!(escape_ps("It's out\nnow"), "It''s out now");
    }

    #[test]
    fn handles_quotes_backticks_and_subshells_without_interpolation() {
        let title = "Show \"O'Reilly\" `id` $(whoami)";
        let body = "Episode '1' \"Pilot\" $(touch /tmp/pwn) `uname`";

        let ps = powershell_script();
        assert!(ps.contains("$env:SAJILO_NOTIFY_TITLE"));
        assert!(ps.contains("$env:SAJILO_NOTIFY_BODY"));
        assert!(!ps.contains(title));
        assert!(!ps.contains(body));

        assert_eq!(escape_ps(title), "Show \"O''Reilly\" `id` $(whoami)");
    }
}
