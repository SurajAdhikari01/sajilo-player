//! Finding helper programs (ffmpeg, ffprobe).
//!
//! An app opened from the Finder or the Start menu doesn't get the shell's
//! `PATH`, so Homebrew's folders are missed. Look next to the app first (a
//! release may ship them), then in the usual install folders, then `PATH`.

use std::path::{Path, PathBuf};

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

    use super::candidates;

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
