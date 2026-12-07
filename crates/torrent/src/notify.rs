//! Optional OS-native desktop notifications (`B5`) with zero external crates.

/// Sends a best-effort, non-blocking OS notification.
pub fn send(title: &str, body: &str) {
    let title = title.to_owned();
    let body = body.to_owned();
    tokio::task::spawn_blocking(move || {
        let _ = send_os(&title, &body);
    });
}

#[cfg(target_os = "macos")]
fn send_os(title: &str, body: &str) -> std::io::Result<()> {
    let args = osascript_args(title, body);
    let _ = std::process::Command::new("osascript")
        .args(args)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()?;
    Ok(())
}

#[cfg(target_os = "windows")]
fn send_os(title: &str, body: &str) -> std::io::Result<()> {
    let ps = powershell_script();
    let _ = std::process::Command::new("powershell")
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

/// Builds `osascript` arguments passing `title` and `body` via `argv` without script interpolation.
#[cfg_attr(
    all(not(target_os = "macos"), not(test)),
    expect(dead_code, reason = "tested cross-platform")
)]
const fn osascript_args<'a>(title: &'a str, body: &'a str) -> [&'a str; 9] {
    [
        "-e",
        "on run argv",
        "-e",
        "display notification (item 2 of argv) with title (item 1 of argv)",
        "-e",
        "end run",
        "--",
        title,
        body,
    ]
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

/// Escapes quotes, backslashes, and newlines for an `AppleScript` string literal.
#[must_use]
pub fn escape_applescript(input: &str) -> String {
    input
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace(['\r', '\n'], " ")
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
    fn escapes_applescript_and_powershell_safely() {
        assert_eq!(
            escape_applescript("Show \"1\"\\2\nline"),
            "Show \\\"1\\\"\\\\2 line"
        );
        assert_eq!(escape_ps("It's out\nnow"), "It''s out now");
    }

    #[test]
    fn handles_quotes_backticks_and_subshells_without_interpolation() {
        let title = "Show \"O'Reilly\" `id` $(whoami)";
        let body = "Episode '1' \"Pilot\" $(touch /tmp/pwn) `uname`";

        let args = osascript_args(title, body);
        // Script fragments must be static; untrusted text only appears after "--".
        assert_eq!(args[6], "--");
        assert_eq!(args[7], title);
        assert_eq!(args[8], body);
        for script_part in &args[..6] {
            assert!(!script_part.contains(title));
            assert!(!script_part.contains(body));
        }

        let ps = powershell_script();
        assert!(ps.contains("$env:SAJILO_NOTIFY_TITLE"));
        assert!(ps.contains("$env:SAJILO_NOTIFY_BODY"));
        assert!(!ps.contains(title));
        assert!(!ps.contains(body));

        assert_eq!(
            escape_applescript(title),
            "Show \\\"O'Reilly\\\" `id` $(whoami)"
        );
        assert_eq!(escape_ps(title), "Show \"O''Reilly\" `id` $(whoami)");
    }
}
