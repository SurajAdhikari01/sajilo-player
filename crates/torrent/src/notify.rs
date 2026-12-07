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
    let script = format!(
        "display notification \"{}\" with title \"{}\"",
        escape_applescript(body),
        escape_applescript(title),
    );
    let _ = std::process::Command::new("osascript")
        .arg("-e")
        .arg(script)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()?;
    Ok(())
}

#[cfg(target_os = "windows")]
fn send_os(title: &str, body: &str) -> std::io::Result<()> {
    let ps = format!(
        "[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] > $null; \
         $xml = [Windows.UI.Notifications.ToastNotificationManager]::GetTemplateContent([Windows.UI.Notifications.ToastTemplateType]::ToastText02); \
         $texts = $xml.GetElementsByTagName('text'); \
         $texts.Item(0).AppendChild($xml.CreateTextNode('{}')) > $null; \
         $texts.Item(1).AppendChild($xml.CreateTextNode('{}')) > $null; \
         $toast = [Windows.UI.Notifications.ToastNotification]::new($xml); \
         [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier('Sajilo').Show($toast);",
        escape_ps(title),
        escape_ps(body),
    );
    let _ = std::process::Command::new("powershell")
        .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps])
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
}
