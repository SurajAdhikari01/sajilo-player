//! Cuts the last seconds of a video into a clip to share, with the subtitles
//! that were showing.
//!
//! A second mpv does it, so the clip looks as it did while watching and no
//! other program is needed. Only a GIF also needs ffmpeg, which the app ships.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::Context as _;
use libmpv2::Mpv;
use libmpv2::events::Event;

use crate::player::{PlayerState, TrackKind};

/// Longest a clip may take to make. The video may still be coming in.
const PATIENCE: Duration = Duration::from_secs(180);

/// H.264 encoders to try, the system's own first.
const ENCODERS: &[&str] = if cfg!(target_os = "macos") {
    &["h264_videotoolbox", "libx264", "mpeg4"]
} else if cfg!(windows) {
    &["h264_mf", "libx264", "mpeg4"]
} else {
    &["libx264", "libopenh264", "mpeg4"]
};

/// What to cut.
#[derive(Debug, Clone, PartialEq)]
pub struct Cut {
    /// File or address the player has open.
    pub source: String,
    /// Seconds from the start.
    pub from: f64,
    /// Seconds from the start.
    pub to: f64,
    /// mpv's options for the tracks and the subtitles' timing.
    options: Vec<(&'static str, String)>,
}

impl Cut {
    /// The last `secs` seconds of what `state` plays, as it plays it. `None`
    /// when nothing plays or it only just began. `output_delay` is the part of
    /// the sound delay these speakers or headphones need, not the video.
    #[must_use]
    pub fn last(state: &PlayerState, secs: f64, output_delay: f64) -> Option<Self> {
        let to = state.position;
        let from = (to - secs).max(0.0);
        if !state.position_known || to - from < 1.0 {
            return None;
        }
        let id = |id: Option<i64>| id.map_or_else(|| "no".to_owned(), |id| id.to_string());
        let mut options = vec![
            ("aid", id(state.aid)),
            ("sub-delay", state.sub_delay.to_string()),
            (
                "audio-delay",
                (state.audio_delay - output_delay).to_string(),
            ),
        ];
        // A subtitle from a file of its own gets another number in a new player.
        let from_file = state
            .tracks
            .iter()
            .find(|t| t.kind == TrackKind::Subtitle && Some(t.id) == state.sid)
            .and_then(|t| t.external_filename.clone());
        if let Some(file) = from_file {
            options.push(("sub-files", escaped(&file)));
            options.push(("sid", "auto".to_owned()));
        } else {
            options.push(("sid", id(state.sid)));
        }
        Some(Self {
            source: state.path.clone()?,
            from,
            to,
            options,
        })
    }

    /// Writes the clip to `path`, as a GIF when it ends in `.gif`, else as a
    /// video. Takes as long as reading and encoding does; call it off the
    /// interface thread.
    ///
    /// # Errors
    /// Fails when the video can't be read or written, or takes too long.
    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        if path.extension().is_some_and(|e| e == "gif") {
            let video = path.with_extension("part.mp4");
            let made = self.video(&video).and_then(|()| gif(&video, path));
            let _left_for_the_system_to_clear = std::fs::remove_file(&video);
            return made;
        }
        self.video(path)
    }

    fn video(&self, path: &Path) -> anyhow::Result<()> {
        let mut problem = None;
        for encoder in ENCODERS {
            match self.encode(path, encoder) {
                Ok(()) => return Ok(()),
                Err(e) => {
                    tracing::info!(encoder, error = format!("{e:#}"), "making a clip");
                    let _nothing_written_is_fine = std::fs::remove_file(path);
                    problem.get_or_insert(e);
                }
            }
        }
        Err(problem.unwrap_or_else(|| anyhow::anyhow!("no video encoder")))
    }

    fn encode(&self, path: &Path, encoder: &str) -> anyhow::Result<()> {
        let length = (self.to - self.from).max(1.0);
        let mpv = Mpv::with_initializer(|init| {
            init.set_option("config", "no")?;
            init.set_option("terminal", "no")?;
            init.set_option("ytdl", "no")?;
            init.set_option("hwdec", "no")?;
            // Times are only taken as text.
            init.set_option("start", self.from.to_string().as_str())?;
            init.set_option("length", length.to_string().as_str())?;
            for (name, value) in &self.options {
                init.set_option(name, value.as_str())?;
            }
            // Full HD at most: a clip is for a chat, not a cinema.
            init.set_option("vf", "lavfi=[scale='min(1920,iw)':-2,format=yuv420p]")?;
            init.set_option("audio-channels", "stereo")?;
            init.set_option("ovc", encoder)?;
            init.set_option("ovcopts", "b=8000000")?;
            init.set_option("oac", "aac")?;
            init.set_option("oacopts", "b=160000")?;
            init.set_option("of", "mp4")?;
            init.set_option("ofopts", "movflags=+faststart")?;
            init.set_option("o", path.to_string_lossy().as_ref())?;
            Ok(())
        })
        .map_err(|e| anyhow::anyhow!("starting the clip: {e}"))?;
        mpv.command("loadfile", &[&self.source])
            .map_err(|e| anyhow::anyhow!("opening the video: {e}"))?;
        let began = Instant::now();
        loop {
            anyhow::ensure!(began.elapsed() < PATIENCE, "the clip took too long");
            match mpv.wait_event(0.5) {
                Some(Ok(Event::EndFile(_) | Event::Shutdown)) => break,
                Some(Err(e)) => anyhow::bail!("reading the video: {e}"),
                _ => {}
            }
        }
        // The file is complete only once mpv is gone.
        drop(mpv);
        let size = std::fs::metadata(path).map_or(0, |m| m.len());
        anyhow::ensure!(size > 1000, "nothing was written with {encoder}");
        Ok(())
    }
}

/// mpv splits lists of files at the system's path separator.
fn escaped(file: &str) -> String {
    let separator = if cfg!(windows) { ';' } else { ':' };
    file.replace('\\', "\\\\")
        .replace(separator, &format!("\\{separator}"))
}

/// Turns the clip at `video` into a GIF with colours of its own.
fn gif(video: &Path, path: &Path) -> anyhow::Result<()> {
    let output = crate::tools::command("ffmpeg")?
        .args(["-v", "error", "-y", "-i"])
        .arg(video)
        .args([
            "-vf",
            "fps=12,scale='min(480,iw)':-2:flags=lanczos,split[a][b];[a]palettegen[p];[b][p]paletteuse=dither=bayer:bayer_scale=4",
            "-loop",
            "0",
        ])
        .arg(path)
        .output()
        .context("starting ffmpeg")?;
    anyhow::ensure!(
        output.status.success(),
        "making the GIF: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(())
}

/// A free name for a clip of `name` in the viewer's Movies folder.
///
/// # Errors
/// Fails when the folder can't be made.
pub fn place(name: &str, extension: &str) -> anyhow::Result<PathBuf> {
    let videos = if cfg!(target_os = "macos") {
        "Movies"
    } else {
        "Videos"
    };
    let dir = crate::library::home_dir().join(videos).join("Sajilo");
    std::fs::create_dir_all(&dir).with_context(|| format!("making {}", dir.display()))?;
    Ok(free_name(&dir, name, extension))
}

fn free_name(dir: &Path, name: &str, extension: &str) -> PathBuf {
    let plain: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || " -_.".contains(c) {
                c
            } else {
                ' '
            }
        })
        .take(80)
        .collect();
    let plain = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    let plain = plain.trim_matches('.');
    let stem = if plain.is_empty() { "Clip" } else { plain };
    let mut path = dir.join(format!("{stem}.{extension}"));
    for n in 2.. {
        if !path.exists() {
            break;
        }
        path = dir.join(format!("{stem} {n}.{extension}"));
    }
    path
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player::Track;

    fn playing() -> PlayerState {
        PlayerState {
            position: 45.0,
            position_known: true,
            path: Some("http://127.0.0.1:1/film.mkv".to_owned()),
            aid: Some(2),
            sid: Some(1),
            sub_delay: 0.5,
            ..PlayerState::default()
        }
    }

    fn option(cut: &Cut, name: &str) -> Option<String> {
        cut.options
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, v)| v.clone())
    }

    #[test]
    fn cuts_what_was_just_seen_and_heard() -> anyhow::Result<()> {
        let cut = Cut::last(&playing(), 30.0, 0.0).context("a clip")?;
        assert!((cut.from - 15.0).abs() < 0.01 && (cut.to - 45.0).abs() < 0.01);
        assert_eq!(option(&cut, "aid").as_deref(), Some("2"));
        assert_eq!(option(&cut, "sid").as_deref(), Some("1"));
        assert_eq!(option(&cut, "sub-delay").as_deref(), Some("0.5"));
        let start = PlayerState {
            position: 0.4,
            ..playing()
        };
        assert_eq!(Cut::last(&start, 30.0, 0.0), None);
        assert_eq!(Cut::last(&PlayerState::default(), 30.0, 0.0), None);
        Ok(())
    }

    #[test]
    fn brings_a_subtitle_file_along() -> anyhow::Result<()> {
        let mut state = playing();
        state.sid = Some(3);
        state.tracks = vec![Track {
            id: 3,
            kind: TrackKind::Subtitle,
            lang: String::new(),
            title: String::new(),
            codec: String::new(),
            forced: false,
            external: true,
            external_filename: Some("/tmp/a.srt".to_owned()),
            selected: true,
            secondary: false,
        }];
        let cut = Cut::last(&state, 10.0, 0.0).context("a clip")?;
        assert_eq!(option(&cut, "sub-files").as_deref(), Some("/tmp/a.srt"));
        assert_eq!(option(&cut, "sid").as_deref(), Some("auto"));
        Ok(())
    }

    #[test]
    fn names_never_overwrite_or_leave_the_folder() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let first = free_name(dir.path(), "../Dune: Part/Two", "mp4");
        assert_eq!(first, dir.path().join(" Dune Part Two.mp4"));
        std::fs::write(&first, b"")?;
        assert_ne!(free_name(dir.path(), "../Dune: Part/Two", "mp4"), first);
        assert_eq!(
            free_name(dir.path(), "…", "gif"),
            dir.path().join("Clip.gif")
        );
        Ok(())
    }

    /// Cuts a made-up video for real, where ffmpeg is there to make one up.
    #[test]
    fn a_real_clip_has_the_length_asked_for() -> anyhow::Result<()> {
        if crate::tools::find("ffmpeg").is_none() || crate::tools::find("ffprobe").is_none() {
            return Ok(());
        }
        let dir = tempfile::tempdir()?;
        let film = dir.path().join("film.mkv");
        let made = crate::tools::command("ffmpeg")?
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=s=320x180:r=24:d=12",
            ])
            .args([
                "-f",
                "lavfi",
                "-i",
                "sine=440:d=12",
                "-c:v",
                "mpeg4",
                "-c:a",
                "aac",
            ])
            .arg(&film)
            .status()?;
        anyhow::ensure!(made.success(), "making a video to cut");
        let state = PlayerState {
            position: 9.0,
            path: Some(film.to_string_lossy().into_owned()),
            aid: Some(1),
            sid: None,
            sub_delay: 0.0,
            ..playing()
        };
        let cut = Cut::last(&state, 4.0, 0.0).context("a clip")?;
        for name in ["clip.mp4", "clip.gif"] {
            let path = dir.path().join(name);
            cut.save(&path)?;
            let length = crate::tools::command("ffprobe")?
                .args([
                    "-v",
                    "error",
                    "-show_entries",
                    "format=duration",
                    "-of",
                    "csv=p=0",
                ])
                .arg(&path)
                .output()?;
            let secs: f64 = String::from_utf8_lossy(&length.stdout).trim().parse()?;
            assert!((secs - 4.0).abs() < 0.5, "{name} is {secs} s long");
        }
        Ok(())
    }
}
