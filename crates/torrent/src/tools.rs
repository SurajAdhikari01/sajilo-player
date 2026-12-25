//! Finding helper programs (ffmpeg, ffprobe).
//!
//! An app opened from the Finder or the Start menu doesn't get the shell's
//! `PATH`, so Homebrew's folders are missed. Look next to the app first (a
//! release may ship them), then in the usual install folders, then `PATH`.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::Context as _;

/// Folders to try before `PATH`, after the app's own folder.
const EXTRA_DIRS: &[&str] = &["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"];

/// The full path of program `name`, if it's installed anywhere we look.
#[must_use]
pub fn find(name: &str) -> Option<PathBuf> {
    let file = executable_name(name);
    let own_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf));
    let path_dirs = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
        .unwrap_or_default();
    candidates(own_dir, &path_dirs, &file)
        .into_iter()
        .find(|candidate| candidate.is_file())
}

/// A command that runs helper `name` from wherever [`find`] sees it, so the
/// ffmpeg shipped with the app is used before one installed separately.
///
/// # Errors
/// Fails when the program isn't installed anywhere we look.
pub fn command(name: &str) -> anyhow::Result<Command> {
    find(name)
        .map(quiet)
        .with_context(|| format!("{name} isn't installed"))
}

/// A command for `program` that never opens a console window on Windows,
/// where a windowed app starting a console program flashes one.
#[cfg(windows)]
pub fn quiet<P: AsRef<OsStr>>(program: P) -> Command {
    use std::os::windows::process::CommandExt as _;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut command = Command::new(program);
    command.creation_flags(CREATE_NO_WINDOW);
    command
}

/// A command for `program`. Only Windows needs more: see its version.
#[cfg(not(windows))]
pub fn quiet<P: AsRef<OsStr>>(program: P) -> Command {
    Command::new(program)
}

/// Where to look for `file`, in order: the app's folder, its `ffmpeg`
/// folder (Windows keeps the bundled ffmpeg and its DLLs there), a macOS
/// bundle's `Resources`, the usual install folders, then `PATH`.
fn candidates(own_dir: Option<PathBuf>, path_dirs: &[PathBuf], file: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(dir) = own_dir {
        out.push(dir.join(file));
        out.push(dir.join("ffmpeg").join(file));
        if let Some(contents) = dir.parent() {
            out.push(contents.join("Resources").join(file));
        }
    }
    if cfg!(unix) {
        out.extend(EXTRA_DIRS.iter().map(|d| Path::new(d).join(file)));
    }
    out.extend(path_dirs.iter().map(|d| d.join(file)));
    out
}

fn executable_name(name: &str) -> String {
    if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{candidates, command};

    #[test]
    fn a_missing_helper_is_named() {
        let error = command("sajilo-no-such-helper").err();
        assert!(error.is_some_and(|e| e.to_string().contains("sajilo-no-such-helper")));
    }

    /// Starting ffmpeg by bare name skips the copy shipped with the app.
    #[test]
    fn helpers_are_never_started_by_bare_name() -> anyhow::Result<()> {
        let mut dirs = vec![
            PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/src")),
            PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../sajilo/src")),
        ];
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(dir)? {
                let path = entry?.path();
                if path.is_dir() {
                    dirs.push(path);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    let text = std::fs::read_to_string(&path)?;
                    for name in ["ffmpeg", "ffprobe"] {
                        let bare = format!("Command::new(\"{name}");
                        assert!(!text.contains(&bare), "{}", path.display());
                    }
                }
            }
        }
        Ok(())
    }

    #[test]
    fn looks_beside_the_app_first_then_path() {
        let own = PathBuf::from("/Applications/Sajilo.app/Contents/MacOS");
        let path = [PathBuf::from("/custom/bin")];
        let found = candidates(Some(own), &path, "ffmpeg");
        assert_eq!(
            found.first(),
            Some(&PathBuf::from(
                "/Applications/Sajilo.app/Contents/MacOS/ffmpeg"
            ))
        );
        assert_eq!(
            found.get(1),
            Some(&PathBuf::from(
                "/Applications/Sajilo.app/Contents/MacOS/ffmpeg/ffmpeg"
            ))
        );
        assert_eq!(
            found.get(2),
            Some(&PathBuf::from(
                "/Applications/Sajilo.app/Contents/Resources/ffmpeg"
            ))
        );
        assert_eq!(found.last(), Some(&PathBuf::from("/custom/bin/ffmpeg")));
    }
}
