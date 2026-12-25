//! Pauses the video when the laptop's lid closes or the computer has been
//! asleep, and leaves it paused: the viewer presses play when they're back.
//! While a video plays it also keeps the screen from dimming or sleeping,
//! and while a TV or phone plays what this computer serves, it keeps the
//! computer (not the screen) awake so the stream doesn't stop, even with the
//! lid shut where the system allows it.

use std::time::{Duration, SystemTime};

use libmpv2::Mpv;
use tokio::sync::watch;
use torrent::controller::Snapshot;

/// How often the guard looks.
const TICK: Duration = Duration::from_secs(1);

/// A gap in wall-clock time longer than this between two looks means the
/// computer slept in between.
const SLEPT_AFTER: Duration = Duration::from_secs(5);

/// How long a TV or phone may be paused before the computer may sleep again.
const PAUSED_GRACE: Duration = Duration::from_secs(10 * 60);

/// Starts the guard on its own thread.
pub fn start(mpv: &'static Mpv, snapshot: watch::Receiver<std::sync::Arc<Snapshot>>) {
    let spawned = std::thread::Builder::new()
        .name("sleep-guard".into())
        .spawn(move || run(mpv, &snapshot));
    if let Err(e) = spawned {
        tracing::warn!(error = %e, "pause on sleep off");
    }
}

fn run(mpv: &'static Mpv, snapshot: &watch::Receiver<std::sync::Arc<Snapshot>>) {
    let mut last = SystemTime::now();
    let mut lid_was_closed = false;
    let mut awake = WakeLock::screen();
    let mut serving = WakeLock::computer();
    let mut lid = crate::lid_hold::LidHold::default();
    let mut remote_last_played = None;
    loop {
        std::thread::sleep(TICK);
        let now = SystemTime::now();
        let gap = now.duration_since(last).unwrap_or_default();
        last = now;
        let playing = !mpv.get_property::<bool>("pause").unwrap_or(true)
            && !mpv.get_property::<bool>("idle-active").unwrap_or(true);
        awake.hold(playing);
        let (remote_playing, casting) = {
            let cast = &snapshot.borrow().cast;
            let on_tv = cast.active_device.is_some();
            (cast.remote_playing(std::time::Instant::now()), on_tv)
        };
        if remote_playing {
            remote_last_played = Some(now);
        } else if !casting {
            remote_last_played = None;
        }
        let paused_for = remote_last_played.and_then(|at| now.duration_since(at).ok());
        let serve = should_serve(remote_playing, paused_for);
        serving.hold(serve);
        lid.set(serve);
        if !playing {
            continue;
        }
        let slept = gap > SLEPT_AFTER;
        // Only ask about the lid while something plays: it starts a process.
        let lid_closed = lid_closed();
        let just_closed = lid_closed && !lid_was_closed;
        lid_was_closed = lid_closed;
        // With a screen plugged in, a shut lid is how people watch on it.
        let pause = should_pause(slept, just_closed && !external_display());
        // ioreg/system_profiler can take seconds. Exclude our own queries from
        // the next sleep-gap measurement, or a slow query pauses the video.
        last = SystemTime::now();
        if pause {
            tracing::info!(slept, lid_closed, "pausing for sleep");
            let _ignored = mpv.set_property("pause", true);
        }
    }
}

/// Keeps the display awake while held: `SetThreadExecutionState` on Windows,
/// an `IOPMAssertion` on macOS and `org.freedesktop.ScreenSaver.Inhibit` (or
/// logind) on Linux, all through `keepawake`. Released when dropped.
struct WakeLock {
    held: Option<keepawake::KeepAwake>,
    /// Asking failed once (no D-Bus session, say): don't ask every second.
    failed: bool,
    /// Keep the screen on too, not just the computer.
    display: bool,
    reason: &'static str,
}

impl WakeLock {
    /// For a video playing here: the screen stays on.
    const fn screen() -> Self {
        Self {
            held: None,
            failed: false,
            display: true,
            reason: "Playing a video",
        }
    }

    /// For a video playing on a TV or phone: the computer stays awake to
    /// serve it, and the screen may sleep.
    const fn computer() -> Self {
        Self {
            held: None,
            failed: false,
            display: false,
            reason: "Playing a video on another device",
        }
    }

    fn hold(&mut self, playing: bool) {
        match wake_change(playing, self.held.is_some(), self.failed) {
            WakeChange::Take => {
                match keepawake::Builder::default()
                    .display(self.display)
                    .idle(true)
                    .reason(self.reason)
                    .app_name("Sajilo")
                    .app_reverse_domain("app.sajilo.Sajilo")
                    .create()
                {
                    Ok(lock) => self.held = Some(lock),
                    Err(e) => {
                        self.failed = true;
                        tracing::warn!(error = %e, "couldn't keep the screen awake");
                    }
                }
            }
            WakeChange::Release => self.held = None,
            WakeChange::Keep => {}
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum WakeChange {
    Take,
    Release,
    Keep,
}

/// Take the wake lock when playback starts, release it when playback stops.
const fn wake_change(playing: bool, held: bool, failed: bool) -> WakeChange {
    match (playing, held) {
        (true, false) if !failed => WakeChange::Take,
        (false, true) => WakeChange::Release,
        _ => WakeChange::Keep,
    }
}

/// Stay awake for a TV or phone while it plays, and for a while after it was
/// paused, so play still works there.
fn should_serve(playing: bool, paused_for: Option<Duration>) -> bool {
    playing || paused_for.is_some_and(|d| d < PAUSED_GRACE)
}

/// Pause when the computer slept or its lid is shut.
const fn should_pause(slept: bool, lid_closed: bool) -> bool {
    slept || lid_closed
}

/// Whether a laptop's lid is shut, as `ioreg` reports it. False on a desktop
/// and on other systems.
#[cfg(target_os = "macos")]
fn lid_closed() -> bool {
    std::process::Command::new("/usr/sbin/ioreg")
        .args(["-r", "-k", "AppleClamshellState", "-d", "1"])
        .output()
        .is_ok_and(|out| clamshell_closed(&String::from_utf8_lossy(&out.stdout)))
}

#[cfg(not(target_os = "macos"))]
const fn lid_closed() -> bool {
    false
}

/// Whether a screen other than the built-in one is connected.
#[cfg(target_os = "macos")]
fn external_display() -> bool {
    std::process::Command::new("/usr/sbin/system_profiler")
        .arg("SPDisplaysDataType")
        .output()
        .is_ok_and(|out| has_external_display(&String::from_utf8_lossy(&out.stdout)))
}

#[cfg(not(target_os = "macos"))]
const fn external_display() -> bool {
    false
}

/// Counts the displays `system_profiler` lists that aren't the built-in one.
#[cfg_attr(
    all(not(test), not(target_os = "macos")),
    expect(dead_code, reason = "only macOS asks system_profiler")
)]
fn has_external_display(profile: &str) -> bool {
    let mut in_displays = false;
    let mut indent = 0;
    let mut displays = 0;
    let mut internal = 0;
    for line in profile.lines() {
        let depth = line.len() - line.trim_start().len();
        let text = line.trim();
        if text == "Displays:" {
            in_displays = true;
            indent = depth;
            continue;
        }
        if !in_displays || text.is_empty() {
            continue;
        }
        if depth <= indent {
            in_displays = false;
        } else if depth == indent + 2 && text.ends_with(':') {
            displays += 1;
        } else if text == "Connection Type: Internal" {
            internal += 1;
        }
    }
    displays > internal
}

/// Reads `"AppleClamshellState" = Yes` out of `ioreg`'s output.
#[cfg_attr(
    all(not(test), not(target_os = "macos")),
    expect(dead_code, reason = "only macOS asks ioreg")
)]
fn clamshell_closed(ioreg: &str) -> bool {
    ioreg.lines().any(|line| {
        let line = line.trim().trim_start_matches('|').trim();
        line.strip_prefix("\"AppleClamshellState\"")
            .is_some_and(|rest| rest.trim_start().trim_start_matches('=').trim() == "Yes")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_lid_state_from_ioreg() {
        let closed = "+-o AppleACPIPlatformExpert\n    |   \"AppleClamshellState\" = Yes\n    |   \"AppleClamshellCausesSleep\" = Yes\n";
        let open =
            "    |   \"AppleClamshellState\" = No\n    |   \"AppleClamshellCausesSleep\" = Yes\n";
        assert!(clamshell_closed(closed));
        assert!(!clamshell_closed(open));
        assert!(!clamshell_closed(""));
    }

    #[test]
    fn tells_a_plugged_in_screen_from_the_built_in_one() {
        let laptop = "Graphics/Displays:\n\n    Apple M1:\n\n      Displays:\n        Color LCD:\n          Main Display: Yes\n          Online: Yes\n          Connection Type: Internal\n";
        let docked = "Graphics/Displays:\n\n    Apple M1:\n\n      Displays:\n        Color LCD:\n          Connection Type: Internal\n        DELL U2720Q:\n          Online: Yes\n";
        assert!(!has_external_display(laptop));
        assert!(has_external_display(docked));
        assert!(!has_external_display(""));
    }

    #[test]
    fn holds_the_screen_awake_only_while_playing() {
        assert_eq!(wake_change(true, false, false), WakeChange::Take);
        assert_eq!(wake_change(true, true, false), WakeChange::Keep);
        assert_eq!(wake_change(false, true, false), WakeChange::Release);
        assert_eq!(wake_change(false, false, false), WakeChange::Keep);
        // A system that refused once isn't asked again every second.
        assert_eq!(wake_change(true, false, true), WakeChange::Keep);
    }

    #[test]
    fn a_paused_tv_keeps_the_computer_up_for_ten_minutes() {
        assert!(should_serve(true, None));
        assert!(should_serve(false, Some(Duration::from_secs(60))));
        assert!(!should_serve(false, Some(Duration::from_secs(601))));
        assert!(!should_serve(false, None), "nothing is being cast");
    }

    #[test]
    fn pauses_after_sleep_or_with_the_lid_shut() {
        assert!(should_pause(true, false));
        assert!(should_pause(false, true));
        assert!(!should_pause(false, false));
    }
}
