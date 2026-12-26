//! Which subtitles a TV gets, and turning them into a file it can read.
//!
//! TVs can't use the ones inside a video the way mpv does, so whatever the
//! viewer picked is written out as a plain `.srt` first.

use std::path::Path;

use anyhow::Context as _;

use crate::player::{Track, TrackKind, language_key};

/// What to show on the TV for the subtitles picked in the player.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Choice {
    /// None picked.
    #[default]
    Off,
    /// A separate file: a path, or an address to fetch it from.
    Read {
        /// Where it is.
        source: String,
        /// What to call it.
        label: String,
    },
    /// Inside the video, which is all here to read.
    Inside {
        /// Which of the video's own subtitle tracks, from 0.
        index: usize,
        /// What to call it.
        label: String,
    },
    /// Inside a video that is still downloading.
    Waiting {
        /// What to call it.
        label: String,
        /// Its language, to look for the same elsewhere meanwhile.
        language: String,
    },
    /// Pictures of text (Blu-ray, DVD), which can't be turned into words.
    Picture {
        /// What to call it.
        label: String,
        /// Its language, to look for the same elsewhere meanwhile.
        language: String,
    },
}

/// Reads the viewer's pick from mpv's track list. `complete`: the whole video
/// can be read, so tracks inside it can be taken out.
#[must_use]
pub fn choose(tracks: &[Track], complete: bool) -> Choice {
    let subtitles = || tracks.iter().filter(|t| t.kind == TrackKind::Subtitle);
    let Some(picked) = subtitles().find(|t| t.selected) else {
        return Choice::Off;
    };
    let label = label(picked);
    if picked.external {
        return picked
            .external_filename
            .clone()
            .map_or(Choice::Off, |source| Choice::Read { source, label });
    }
    let picture = matches!(
        picked.codec.as_str(),
        "hdmv_pgs_subtitle" | "dvd_subtitle" | "dvb_subtitle" | "xsub"
    );
    if complete && !picture {
        let index = subtitles()
            .filter(|t| !t.external)
            .position(|t| t.id == picked.id)
            .unwrap_or_default();
        return Choice::Inside { index, label };
    }
    // A separate file in the same language does the job now.
    let language = language_key(&picked.lang);
    let stand_in = subtitles()
        .filter(|t| t.external && !language.is_empty() && language_key(&t.lang) == language)
        .find_map(|t| t.external_filename.clone());
    match stand_in {
        Some(source) => Choice::Read { source, label },
        None if picture => Choice::Picture { label, language },
        None => Choice::Waiting { label, language },
    }
}

fn label(track: &Track) -> String {
    if !track.title.is_empty() {
        track.title.clone()
    } else if !track.lang.is_empty() {
        track.lang.to_uppercase()
    } else {
        "Subtitles".to_owned()
    }
}

/// Writes the subtitles at `source` (or, with `inside`, that track of the
/// video at `source`) to `to` as `.srt`, shown `delay` seconds later.
///
/// # Errors
/// Fails when they can't be read or hold no timed lines.
pub async fn prepare(
    source: &str,
    inside: Option<usize>,
    delay: f64,
    to: &Path,
) -> anyhow::Result<()> {
    let text = if let Some(index) = inside {
        crate::subsync::extract_subtitle_srt(source, index).await?
    } else {
        let bytes = if source.starts_with("http://") || source.starts_with("https://") {
            reqwest::get(source)
                .await?
                .error_for_status()?
                .bytes()
                .await?
                .to_vec()
        } else {
            tokio::fs::read(source)
                .await
                .with_context(|| format!("reading {source}"))?
        };
        let text = decode(&bytes);
        let start = text.trim_start();
        if start.starts_with("[Script Info]") || start.starts_with("WEBVTT") {
            crate::subsync::extract_subtitle_srt(source, 0).await?
        } else {
            text
        }
    };
    let mut text = without_tags(&text);
    anyhow::ensure!(text.contains("-->"), "no timed lines in these subtitles");
    if delay.abs() > 0.01 {
        text = crate::subsync::shift_srt(&text, 1.0, delay);
    }
    if let Some(dir) = to.parent() {
        tokio::fs::create_dir_all(dir).await?;
    }
    tokio::fs::write(to, text)
        .await
        .context("saving the subtitles")
}

/// Text of a subtitle file: UTF-8, UTF-16 with its mark, or else the Western
/// encoding old files are mostly in.
#[must_use]
pub fn decode(bytes: &[u8]) -> String {
    let wide = |read: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| read(*b))
            .collect();
        String::from_utf16_lossy(&units)
    };
    if bytes.starts_with(&[0xff, 0xfe]) {
        return wide(u16::from_le_bytes);
    }
    if bytes.starts_with(&[0xfe, 0xff]) {
        return wide(u16::from_be_bytes);
    }
    std::str::from_utf8(bytes).map_or_else(
        |_| bytes.iter().map(|&b| char::from(b)).collect(),
        |text| text.trim_start_matches('\u{feff}').to_owned(),
    )
}

/// Drops `{\an8}`-style placement tags, which TVs show as text.
fn without_tags(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("{\\") {
        out.push_str(&rest[..at]);
        let Some(end) = rest[at..].find('}') else {
            rest = &rest[at..];
            break;
        };
        rest = &rest[at + end + 1..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
#[expect(clippy::expect_used, reason = "test assertions")]
mod tests {
    use super::*;

    fn track(id: i64, lang: &str, codec: &str, file: Option<&str>, selected: bool) -> Track {
        Track {
            id,
            kind: TrackKind::Subtitle,
            lang: lang.to_owned(),
            title: String::new(),
            codec: codec.to_owned(),
            forced: false,
            external: file.is_some(),
            external_filename: file.map(str::to_owned),
            selected,
            secondary: false,
        }
    }

    #[test]
    fn the_tv_gets_the_subtitle_picked_here() {
        let off = [track(1, "eng", "subrip", None, false)];
        assert_eq!(choose(&off, true), Choice::Off);

        let inside = [
            track(1, "fra", "subrip", None, false),
            track(3, "eng", "", Some("/a/x.srt"), false),
            track(2, "eng", "subrip", None, true),
        ];
        assert_eq!(
            choose(&inside, true),
            Choice::Inside {
                index: 1,
                label: "ENG".to_owned()
            },
            "separate files don't count towards the video's own tracks"
        );
        assert_eq!(
            choose(&inside, false),
            Choice::Read {
                source: "/a/x.srt".to_owned(),
                label: "ENG".to_owned()
            },
            "still downloading: the same language from a file"
        );
        assert!(matches!(
            choose(&inside[2..], false),
            Choice::Waiting { .. }
        ));
        let picture = [track(1, "eng", "hdmv_pgs_subtitle", None, true)];
        assert!(matches!(choose(&picture, true), Choice::Picture { .. }));
    }

    #[tokio::test]
    async fn writes_a_plain_file_whatever_the_encoding() {
        let dir = tempfile::tempdir().expect("temp dir");
        let from = dir.path().join("old.srt");
        std::fs::write(
            &from,
            b"1\r\n00:00:01,000 --> 00:00:02,000\r\n{\\an8}Caf\xe9\r\n",
        )
        .expect("write");
        let to = dir.path().join("cast").join("1.srt");
        prepare(&from.to_string_lossy(), None, 1.5, &to)
            .await
            .expect("prepared");
        let text = std::fs::read_to_string(&to).expect("utf-8");
        assert!(text.contains("00:00:02,500 --> 00:00:03,500"), "{text}");
        assert!(
            text.contains("Caf\u{e9}") && !text.contains("an8"),
            "{text}"
        );

        std::fs::write(&from, "nothing here").expect("write");
        assert!(
            prepare(&from.to_string_lossy(), None, 0.0, &to)
                .await
                .is_err()
        );
        assert_eq!(decode(&[0xff, 0xfe, b'H', 0, b'i', 0]), "Hi");
    }
}
