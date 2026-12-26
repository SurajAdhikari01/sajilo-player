//! Opens what is playing in another player on this computer.

use std::ffi::OsString;
use std::path::PathBuf;

use anyhow::Context as _;

/// A player found on this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outside {
    /// Its name, as people know it.
    pub name: &'static str,
    program: PathBuf,
    kind: Kind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Iina,
    Vlc,
    Mpv,
    PotPlayer,
}

/// Players that can be opened with a video and a starting place, where each
/// system installs them.
fn known() -> Vec<Outside> {
    let at = |name, kind, program: PathBuf| Outside {
        name,
        program,
        kind,
    };
    if cfg!(target_os = "macos") {
        let mut roots = vec![PathBuf::from("/Applications")];
        roots.extend([crate::library::home_dir().join("Applications")]);
        roots
            .iter()
            .flat_map(|root| {
                [
                    at(
                        "IINA",
                        Kind::Iina,
                        root.join("IINA.app/Contents/MacOS/iina-cli"),
                    ),
                    at("VLC", Kind::Vlc, root.join("VLC.app/Contents/MacOS/VLC")),
                ]
            })
            .collect()
    } else if cfg!(windows) {
        ["ProgramFiles", "ProgramFiles(x86)"]
            .iter()
            .filter_map(std::env::var_os)
            .map(PathBuf::from)
            .flat_map(|root| {
                [
                    at("VLC", Kind::Vlc, root.join("VideoLAN/VLC/vlc.exe")),
                    at(
                        "PotPlayer",
                        Kind::PotPlayer,
                        root.join("DAUM/PotPlayer/PotPlayerMini64.exe"),
                    ),
                ]
            })
            .collect()
    } else {
        [("VLC", Kind::Vlc, "vlc"), ("mpv", Kind::Mpv, "mpv")]
            .into_iter()
            .filter_map(|(name, kind, program)| {
                crate::tools::find(program).map(|path| at(name, kind, path))
            })
            .collect()
    }
}

/// The players installed here, each once.
#[must_use]
pub fn players() -> Vec<Outside> {
    let mut found: Vec<Outside> = Vec::new();
    for player in known() {
        if player.program.is_file() && !found.iter().any(|f| f.name == player.name) {
            found.push(player);
        }
    }
    found
}

impl Outside {
    /// Opens `source` (a file or an address) at `position` seconds.
    ///
    /// # Errors
    /// Fails when the player can't be started.
    pub fn open(&self, source: &str, position: f64) -> anyhow::Result<()> {
        anyhow::ensure!(!source.starts_with('-'), "not a video");
        crate::tools::quiet(&self.program)
            .args(arguments(self.kind, source, position))
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .with_context(|| format!("starting {}", self.name))?;
        Ok(())
    }
}

/// How each player is told where to start.
fn arguments(kind: Kind, source: &str, position: f64) -> Vec<OsString> {
    let secs = position.max(0.0).floor();
    let start = match kind {
        Kind::Iina => format!("--mpv-start={secs}"),
        Kind::Vlc => format!("--start-time={secs}"),
        Kind::Mpv => format!("--start={secs}"),
        Kind::PotPlayer => return vec![source.into(), format!("/seek={secs}").into()],
    };
    vec![start.into(), source.into()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_player_is_told_where_to_start() {
        let said = |kind| {
            arguments(kind, "http://127.0.0.1:1/a.mkv", 61.9)
                .into_iter()
                .map(|a| a.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            said(Kind::Iina),
            ["--mpv-start=61", "http://127.0.0.1:1/a.mkv"]
        );
        assert_eq!(
            said(Kind::Vlc),
            ["--start-time=61", "http://127.0.0.1:1/a.mkv"]
        );
        assert_eq!(said(Kind::Mpv), ["--start=61", "http://127.0.0.1:1/a.mkv"]);
        assert_eq!(
            said(Kind::PotPlayer),
            ["http://127.0.0.1:1/a.mkv", "/seek=61"]
        );
    }

    #[test]
    fn an_option_in_place_of_a_video_is_refused() {
        let player = Outside {
            name: "mpv",
            program: PathBuf::from("/nowhere/mpv"),
            kind: Kind::Mpv,
        };
        assert!(player.open("--script=/tmp/x", 0.0).is_err());
    }
}
