//! Switches between a video's subtitles without stopping it.
//!
//! mpv reads only the subtitles that are showing. To show others inside the same
//! file, it reads the file again from a little earlier, and the video waits
//! meanwhile: seconds, for a torrent. So the file is opened a second time just for
//! its subtitles. The video plays on, the old subtitles stay until the new ones
//! are in, and the next switch is immediate. `PlayerState` shows such a copy's
//! tracks as the file's own.

use std::collections::BTreeMap;
use std::sync::mpsc::{Receiver, Sender, channel};

use anyhow::Context as _;
use libmpv2::Mpv;

use crate::player::{Track, TrackKind, hold_on, parse_tracks};

/// What to set `sid` or `secondary-sid` to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Show {
    /// The track with this id.
    Track(i64),
    /// One of mpv's words: `no` or `auto`.
    Word(String),
}

/// Passes subtitle switches on to a thread of their own.
#[derive(Debug, Clone)]
pub struct SubtitleLine {
    orders: Sender<(String, Show)>,
}

impl SubtitleLine {
    /// Starts the thread.
    ///
    /// # Errors
    /// Fails when the system can't start one.
    pub fn new(mpv: &'static Mpv) -> anyhow::Result<Self> {
        let (orders, inbox) = channel();
        std::thread::Builder::new()
            .name("mpv-subtitles".into())
            .spawn(move || run(mpv, &inbox))
            .context("starting the subtitle thread")?;
        Ok(Self { orders })
    }

    /// Whether `property` picks subtitles, and so belongs here.
    #[must_use]
    pub fn handles(property: &str) -> bool {
        matches!(property, "sid" | "secondary-sid")
    }

    /// Sets `property` (`sid` or `secondary-sid`), once its subtitles can show.
    pub fn set(&self, property: &str, to: Show) {
        if self.orders.send((property.to_owned(), to)).is_err() {
            tracing::warn!("the player's subtitle thread has stopped");
        }
    }
}

/// How to show a track.
#[derive(Debug, PartialEq, Eq)]
enum Way {
    /// Set it as it is.
    Direct,
    /// Through the file's copy, where it has this id.
    Copy(i64),
    /// Open the copy first.
    Open,
}

fn way(tracks: &[Track], path: &str, id: i64) -> Way {
    let inside = tracks
        .iter()
        .any(|t| t.kind == TrackKind::Subtitle && t.id == id && !t.external);
    // A file on this computer is read again in no time.
    if !inside || !path.contains("://") {
        return Way::Direct;
    }
    copies(tracks, path)
        .into_iter()
        .find(|(own, _)| *own == id)
        .map_or(Way::Open, |(_, copy)| Way::Copy(copy))
}

/// The file's own subtitle tracks with their ids in the copy, when there is one.
fn copies(tracks: &[Track], path: &str) -> Vec<(i64, i64)> {
    let subtitles = || tracks.iter().filter(|t| t.kind == TrackKind::Subtitle);
    let own = subtitles().filter(|t| !t.external).map(|t| t.id);
    let copied = subtitles().filter(|t| is_copy(t, path)).map(|t| t.id);
    own.zip(copied).collect()
}

fn is_copy(track: &Track, path: &str) -> bool {
    track.external && track.external_filename.as_deref() == Some(path)
}

/// Leaves the copy's tracks out, marking the file's own as showing in their place.
/// Also returns which id of the copy stands for which of the file's.
#[must_use]
pub fn fold_copy(mut tracks: Vec<Track>, path: Option<&str>) -> (Vec<Track>, Vec<(i64, i64)>) {
    let Some(path) = path else {
        return (tracks, Vec::new());
    };
    let pairs = copies(&tracks, path);
    for (own, copy) in &pairs {
        let showing = tracks
            .iter()
            .find(|t| t.kind == TrackKind::Subtitle && t.id == *copy)
            .map(|t| (t.selected, t.secondary));
        if let Some((selected, secondary)) = showing
            && let Some(track) = tracks
                .iter_mut()
                .find(|t| t.kind == TrackKind::Subtitle && t.id == *own)
        {
            track.selected |= selected;
            track.secondary |= secondary;
        }
    }
    tracks.retain(|t| !is_copy(t, path));
    (tracks, pairs)
}

fn run(mpv: &Mpv, inbox: &Receiver<(String, Show)>) {
    // The newest wish for each property, with the file it was made for.
    let mut wishes: BTreeMap<String, (Show, String)> = BTreeMap::new();
    // The file that couldn't be opened a second time.
    let mut refused = String::new();
    let playing = || mpv.get_property::<String>("path").unwrap_or_default();
    while let Ok((property, to)) = inbox.recv() {
        wishes.insert(property, (to, playing()));
        while let Some((property, (to, path))) = wishes.pop_first() {
            if playing() != path {
                continue;
            }
            if let Err(e) = follow(mpv, &property, &to, &path, &mut refused, |again| {
                // Asked for something else while the copy opened.
                for (property, to) in inbox.try_iter() {
                    wishes.insert(property, (to, playing()));
                }
                if again {
                    wishes
                        .entry(property.clone())
                        .or_insert_with(|| (to.clone(), path.clone()));
                }
            }) {
                tracing::debug!(property, error = %e, "switching subtitles");
            }
        }
    }
}

/// Carries out one wish. Calls `opened(true)` instead when it opened the copy and
/// the wish is to be looked at again.
fn follow(
    mpv: &Mpv,
    property: &str,
    to: &Show,
    path: &str,
    refused: &mut String,
    opened: impl FnOnce(bool),
) -> Result<(), libmpv2::Error> {
    let id = match to {
        Show::Word(word) => return mpv.set_property(property, word.as_str()),
        Show::Track(id) => *id,
    };
    let tracks = parse_tracks(&mpv.get_property::<String>("track-list")?);
    match way(&tracks, path, id) {
        Way::Copy(copy) => {
            refused.clear();
            mpv.set_property(property, copy)
        }
        Way::Open if refused != path => {
            // The tracks may still not be there afterwards: then not again.
            path.clone_into(refused);
            let began = std::time::Instant::now();
            let done = mpv.command("sub-add", &[path, "auto"]);
            tracing::info!(
                ms = began.elapsed().as_millis(),
                ok = done.is_ok(),
                "opened the video again for its subtitles"
            );
            opened(true);
            Ok(())
        }
        Way::Open | Way::Direct => {
            hold_on(mpv);
            mpv.set_property(property, id)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PATH: &str = "http://127.0.0.1:1/7/0/film.mkv";

    fn track(id: i64, file: Option<&str>) -> Track {
        Track {
            id,
            kind: TrackKind::Subtitle,
            lang: String::new(),
            title: String::new(),
            codec: "subrip".to_owned(),
            forced: false,
            external: file.is_some(),
            external_filename: file.map(str::to_owned),
            selected: false,
            secondary: false,
        }
    }

    #[test]
    fn a_track_inside_a_streamed_file_goes_through_a_copy() {
        let mut tracks = vec![track(1, None), track(2, None), track(3, Some("/a.srt"))];
        assert_eq!(way(&tracks, PATH, 2), Way::Open);
        assert_eq!(way(&tracks, PATH, 3), Way::Direct, "a file of its own");
        assert_eq!(way(&tracks, "/films/film.mkv", 2), Way::Direct);
        tracks.extend([track(4, Some(PATH)), track(5, Some(PATH))]);
        assert_eq!(way(&tracks, PATH, 1), Way::Copy(4));
        assert_eq!(way(&tracks, PATH, 2), Way::Copy(5));
        assert_eq!(way(&tracks, PATH, 3), Way::Direct);
    }

    #[test]
    fn the_viewer_never_sees_the_copy() {
        let mut tracks = vec![
            track(1, None),
            track(2, None),
            track(3, Some("/a.srt")),
            track(4, Some(PATH)),
            track(5, Some(PATH)),
        ];
        tracks[4].selected = true;
        tracks[3].secondary = true;
        let (seen, pairs) = fold_copy(tracks, Some(PATH));
        assert_eq!(seen.iter().map(|t| t.id).collect::<Vec<_>>(), [1, 2, 3]);
        assert!(seen[1].selected && seen[0].secondary && !seen[2].selected);
        assert_eq!(pairs, [(1, 4), (2, 5)]);
        assert_eq!(fold_copy(vec![track(1, None)], None).1, []);
    }
}
