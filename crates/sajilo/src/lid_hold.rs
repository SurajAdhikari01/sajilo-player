//! Lets a TV go on playing with the laptop's lid shut.
//!
//! Keeping a computer awake doesn't cover a shut lid. On macOS a helper copy
//! of Sajilo asks the power manager to ignore the lid; on Linux
//! `systemd-inhibit` does. Either lasts as long as its input stays open, so a
//! crash of the app ends it as well and the lid works as before.

use std::process::{Child, Command, Stdio};

/// Whether this system lets a program do this. On Windows the lid follows the
/// power settings.
pub const AVAILABLE: bool = cfg!(any(target_os = "macos", target_os = "linux"));

/// The hold on the lid; let go when dropped.
#[derive(Debug, Default)]
pub struct LidHold {
    helper: Option<Child>,
    /// It didn't start once: don't try every second.
    failed: bool,
}

impl LidHold {
    /// Holds the lid, or lets it go.
    pub fn set(&mut self, wanted: bool) {
        if !wanted {
            self.release();
            return;
        }
        if self.helper.is_some() || self.failed {
            return;
        }
        let Some(mut command) = helper() else {
            self.failed = true;
            return;
        };
        match command
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(child) => {
                tracing::info!("a TV is playing: the lid may be shut");
                self.helper = Some(child);
            }
            Err(e) => {
                self.failed = true;
                tracing::warn!(error = %e, "couldn't hold off sleep for a shut lid");
            }
        }
    }

    fn release(&mut self) {
        if let Some(mut helper) = self.helper.take() {
            // Closing its input ends it, after it has put the lid back.
            drop(helper.stdin.take());
            let _ended = helper.wait();
        }
    }
}

impl Drop for LidHold {
    fn drop(&mut self) {
        self.release();
    }
}

#[cfg(target_os = "macos")]
fn helper() -> Option<Command> {
    let mut command = Command::new(std::env::current_exe().ok()?);
    command.arg("--hold-lid");
    Some(command)
}

#[cfg(target_os = "linux")]
fn helper() -> Option<Command> {
    let mut command = Command::new("systemd-inhibit");
    command.args([
        "--what=handle-lid-switch:sleep",
        "--who=Sajilo",
        "--why=A TV is playing",
        "--mode=block",
        "cat",
    ]);
    Some(command)
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
const fn helper() -> Option<Command> {
    None
}

/// What the helper does: ignores the lid until its input closes.
#[cfg(target_os = "macos")]
pub fn hold_until_input_closes() -> anyhow::Result<()> {
    let power = power::Manager::open()?;
    power.ignore_lid(true)?;
    // The system may put it back when the power source changes, so ask again
    // now and then.
    let (closed_tx, closed) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(move || {
        let _ended = std::io::copy(&mut std::io::stdin().lock(), &mut std::io::sink());
        drop(closed_tx);
    });
    while closed.recv_timeout(std::time::Duration::from_secs(5))
        == Err(std::sync::mpsc::RecvTimeoutError::Timeout)
    {
        power.ignore_lid(true)?;
    }
    power.ignore_lid(false)
}

/// Only macOS needs a helper copy.
#[cfg(not(target_os = "macos"))]
pub fn hold_until_input_closes() -> anyhow::Result<()> {
    anyhow::bail!("only for macOS")
}

#[cfg(target_os = "macos")]
mod power {
    //! The root power domain, through `IOKit`.

    #[link(name = "IOKit", kind = "framework")]
    #[expect(unsafe_code, reason = "IOKit has no safe binding for this")]
    unsafe extern "C" {
        fn IOPMFindPowerManagement(main_port: u32) -> u32;
        fn IOServiceClose(connection: u32) -> i32;
        fn IOConnectCallScalarMethod(
            connection: u32,
            selector: u32,
            input: *const u64,
            input_count: u32,
            output: *mut u64,
            output_count: *mut u32,
        ) -> i32;
    }

    /// `kPMSetClamshellSleepState` in `IOPMLibDefs.h`.
    const SET_CLAMSHELL_SLEEP_STATE: u32 = 12;

    /// A connection to the power manager.
    pub(super) struct Manager(u32);

    impl Manager {
        #[expect(unsafe_code, reason = "a plain IOKit call")]
        pub(super) fn open() -> anyhow::Result<Self> {
            // SAFETY: 0 is the default main port; no pointers are involved.
            let connection = unsafe { IOPMFindPowerManagement(0) };
            anyhow::ensure!(connection != 0, "the power manager didn't answer");
            Ok(Self(connection))
        }

        #[expect(unsafe_code, reason = "a plain IOKit call")]
        pub(super) fn ignore_lid(&self, ignore: bool) -> anyhow::Result<()> {
            let input = u64::from(ignore);
            // SAFETY: `input` is one scalar, as the count says, and lives
            // through the call; there is no output.
            let answer = unsafe {
                IOConnectCallScalarMethod(
                    self.0,
                    SET_CLAMSHELL_SLEEP_STATE,
                    &raw const input,
                    1,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            };
            anyhow::ensure!(answer == 0, "the power manager refused ({answer:#x})");
            Ok(())
        }
    }

    impl Drop for Manager {
        #[expect(unsafe_code, reason = "a plain IOKit call")]
        fn drop(&mut self) {
            // SAFETY: the connection is ours and closed once.
            unsafe {
                IOServiceClose(self.0);
            }
        }
    }
}
