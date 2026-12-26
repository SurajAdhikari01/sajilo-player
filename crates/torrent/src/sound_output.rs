//! Which speakers or headphones the sound goes to, by name. mpv only knows it
//! as "automatic", so the system is asked.

/// The name of the output the system plays sound on, when it tells. Runs one of
/// the system's own tools, so not on a thread that must stay quick.
#[cfg(target_os = "macos")]
#[must_use]
pub fn current() -> Option<String> {
    let out = crate::tools::quiet("/usr/sbin/system_profiler")
        .args(["SPAudioDataType", "-json"])
        .output()
        .ok()?;
    from_system_profiler(&out.stdout)
}

/// The name of the output the system plays sound on, when it tells. Runs one of
/// the system's own tools, so not on a thread that must stay quick.
#[cfg(target_os = "windows")]
#[must_use]
pub fn current() -> Option<String> {
    // The id is `\\?\SWD#MMDEVAPI#{..}.{..}#{interface}`; its middle names the
    // device to Plug and Play, which knows what people call it.
    let out = crate::tools::quiet("powershell")
        .args([
            "-NoProfile",
            "-WindowStyle",
            "Hidden",
            "-Command",
            "[Console]::OutputEncoding = [Text.Encoding]::UTF8; \
             [Windows.Media.Devices.MediaDevice, Windows.Media.Devices, ContentType = WindowsRuntime] > $null; \
             $id = [Windows.Media.Devices.MediaDevice]::GetDefaultAudioRenderId(0).Split('#'); \
             (Get-PnpDevice -InstanceId ($id[0].Replace('\\\\?\\', '') + '\\' + $id[1] + '\\' + $id[2])).FriendlyName",
        ])
        .output()
        .ok()?;
    first_line(&out.stdout)
}

/// The name of the output the system plays sound on, when it tells. Runs one of
/// the system's own tools, so not on a thread that must stay quick.
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
#[must_use]
pub fn current() -> Option<String> {
    let run = |args: &[&str]| {
        std::process::Command::new("pactl")
            .args(args)
            .env("LC_ALL", "C")
            .output()
            .ok()
    };
    let sink = first_line(&run(&["get-default-sink"])?.stdout)?;
    let named = run(&["list", "sinks"]).and_then(|out| described(&out.stdout, &sink));
    Some(named.unwrap_or(sink))
}

#[cfg(any(target_os = "macos", test))]
fn from_system_profiler(json: &[u8]) -> Option<String> {
    let report: serde_json::Value = serde_json::from_slice(json).ok()?;
    let groups = report.get("SPAudioDataType")?.as_array()?;
    groups
        .iter()
        .filter_map(|group| group.get("_items")?.as_array())
        .flatten()
        .find(|device| {
            device
                .get("coreaudio_default_audio_output_device")
                .is_some_and(|v| v == "spaudio_yes")
        })?
        .get("_name")?
        .as_str()
        .map(str::to_owned)
}

#[cfg(any(not(target_os = "macos"), test))]
fn first_line(text: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(text);
    let line = text.lines().next()?.trim();
    (!line.is_empty()).then(|| line.to_owned())
}

/// What `pactl list sinks` calls the sink named `sink`.
#[cfg(any(not(any(target_os = "macos", target_os = "windows")), test))]
fn described(list: &[u8], sink: &str) -> Option<String> {
    let list = String::from_utf8_lossy(list);
    let mut lines = list.lines().map(str::trim);
    lines.find(|l| l.strip_prefix("Name: ") == Some(sink))?;
    lines
        .take_while(|l| !l.starts_with("Name: "))
        .find_map(|l| l.strip_prefix("Description: "))
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_macs_default_output() {
        let json = br#"{"SPAudioDataType": [{"_items": [
            {"_name": "MacBook Air Microphone", "coreaudio_default_audio_input_device": "spaudio_yes"},
            {"_name": "MacBook Air Speakers", "coreaudio_device_output": 2},
            {"_name": "Headphones", "coreaudio_default_audio_output_device": "spaudio_yes"}
        ], "_name": "coreaudio_device"}]}"#;
        assert_eq!(from_system_profiler(json).as_deref(), Some("Headphones"));
        assert_eq!(from_system_profiler(b"{}"), None);
        assert_eq!(from_system_profiler(b""), None);
    }

    #[test]
    fn reads_what_pulseaudio_calls_a_sink() {
        let list = b"Sink #1\n\tName: hdmi\n\tDescription: TV\nSink #2\n\tState: RUNNING\n\tName: bluez.1\n\tDescription: My Buds\n";
        assert_eq!(described(list, "bluez.1").as_deref(), Some("My Buds"));
        assert_eq!(described(list, "hdmi").as_deref(), Some("TV"));
        assert_eq!(described(list, "gone"), None);
        assert_eq!(first_line(b"bluez.1\n").as_deref(), Some("bluez.1"));
        assert_eq!(first_line(b"\n"), None);
    }
}
