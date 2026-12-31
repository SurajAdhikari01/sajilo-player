//! Video playback through libmpv, embedded in the app window.
//!
//! mpv decodes video and plays audio in-process; the window draws its frames with
//! mpv's render API (see the app's `video` module). One player lives for the whole
//! run. A background thread turns mpv events into [`PlayerEvent`]s for the controller.

use anyhow::Context as _;
use libmpv2::Format;
use libmpv2::events::{Event, PropertyData};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, watch};

pub use libmpv2::Mpv;

use crate::subtitle_switch::{Show, SubtitleLine, fold_copy};

/// Live playback properties published by `mpv-events` so the UI never blocks
/// on synchronous `get_property` calls.
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent mpv property flags"
)]
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PlayerState {
    /// Current playback position in seconds.
    pub position: f64,
    /// Whether `time-pos` is currently valid (false while loading/seeking before first frame).
    pub position_known: bool,
    /// Total length of the current file in seconds.
    pub duration: f64,
    /// Seconds buffered ahead in the demuxer cache.
    pub cached_secs: f64,
    /// Whether playback is paused.
    pub paused: bool,
    /// Current volume (`0.0..=130.0`).
    pub volume: f64,
    /// Whether audio is muted.
    pub muted: bool,
    /// Playback speed (`1.0` is normal).
    pub speed: f64,
    /// True while mpv paused to refill the cache.
    pub paused_for_cache: bool,
    /// Cache refill percentage (`0..=100`), if mpv is buffering.
    pub buffering_pct: i64,
    /// True while a seek is in progress.
    pub seeking: bool,
    /// When that seek began, to log slow ones.
    #[serde(skip)]
    pub seek_began: Option<std::time::Instant>,
    /// When the current file was opened.
    #[serde(skip)]
    pub opened_at: Option<std::time::Instant>,
    /// The current file's first picture is ready and it plays.
    pub shown: bool,
    /// Current subtitle delay in seconds.
    pub sub_delay: f64,
    /// Current audio delay in seconds.
    pub audio_delay: f64,
    /// Selected audio track id, if any.
    pub aid: Option<i64>,
    /// Selected primary subtitle track id, if any.
    pub sid: Option<i64>,
    /// Selected secondary subtitle track id, if any.
    pub secondary_sid: Option<i64>,
    /// Tracks reported by `mpv` for the current file.
    pub tracks: Vec<Track>,
    /// The file's own subtitle tracks and their ids in the copy opened for them
    /// (see `subtitle_switch`).
    pub copies: Vec<(i64, i64)>,
    /// Chapters reported by `mpv` for the current file.
    pub chapters: Vec<Chapter>,
    /// Currently loaded media path/URL, if any.
    pub path: Option<String>,
    /// Detected HDR transfer/format of the current video (`E2`).
    pub hdr: HdrKind,
    /// Raw `video-params/primaries` string.
    pub video_primaries: String,
    /// Raw `video-params/gamma` string.
    pub video_gamma: String,
    /// Raw `video-params/colormatrix` string.
    pub video_colormatrix: String,
    /// Width over height of the picture; 0 until it is known.
    pub aspect: f64,
    /// The subtitle line showing now, without its styling.
    pub sub_text: String,
}

/// Bundled MIT-licensed shader preset (`E1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ShaderPreset {
    /// No user shaders applied.
    #[default]
    Off,
    /// AMD `FidelityFX` Super Resolution (`FSR.glsl`): upscale plus sharpen (MIT).
    Sharp,
    /// AMD Contrast Adaptive Sharpening (`CAS-scaled.glsl`): lighter on the GPU (MIT).
    Light,
    /// `Anime4K` v4 "Mode A (Fast)": restore, then CNN upscale (MIT).
    Anime,
}

impl ShaderPreset {
    /// Every preset, in the order the settings show them.
    pub const ALL: [Self; 4] = [Self::Off, Self::Sharp, Self::Light, Self::Anime];

    /// Short label for settings.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Sharp => "Sharp",
            Self::Light => "Light",
            Self::Anime => "Anime",
        }
    }

    /// The bundled shader files this preset loads, in order, as (file name, source).
    #[must_use]
    pub const fn files(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::Off => &[],
            Self::Sharp => &[("FSR.glsl", SHADER_FSR)],
            Self::Light => &[("CAS-scaled.glsl", SHADER_CAS)],
            Self::Anime => &ANIME4K_MODE_A,
        }
    }
}

/// Detected HDR format for HUD badges (`E2`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub enum HdrKind {
    /// Standard dynamic range (SDR).
    #[default]
    None,
    /// HDR10 / PQ (`bt.2020` / `pq`).
    Hdr10,
    /// Hybrid Log-Gamma (`hlg`).
    Hlg,
    /// Dolby Vision (`dolbyvision`).
    DolbyVision,
}

impl HdrKind {
    /// Short HUD badge label, or `None` for SDR.
    #[must_use]
    pub const fn badge(self) -> Option<&'static str> {
        match self {
            Self::None => None,
            Self::Hdr10 => Some("HDR"),
            Self::Hlg => Some("HLG"),
            Self::DolbyVision => Some("DV"),
        }
    }
}

/// Classifies HDR format from mpv `video-params/*` properties.
#[must_use]
pub fn detect_hdr(primaries: &str, gamma: &str, colormatrix: &str) -> HdrKind {
    let cm = colormatrix.to_ascii_lowercase();
    if cm.contains("dolbyvision") || cm.contains("dovi") {
        return HdrKind::DolbyVision;
    }
    let g = gamma.to_ascii_lowercase();
    if g == "hlg" {
        return HdrKind::Hlg;
    }
    if g == "pq" || primaries.eq_ignore_ascii_case("bt.2020") {
        return HdrKind::Hdr10;
    }
    HdrKind::None
}

/// Joins shader paths with the platform separator (`;` on Windows, `:` on Unix).
#[must_use]
pub fn shader_list_arg(paths: &[std::path::PathBuf]) -> String {
    let sep = if cfg!(windows) { ";" } else { ":" };
    paths
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join(sep)
}

// Upstream sources, unmodified; licenses are in each file and THIRD_PARTY_NOTICES.md.
const SHADER_FSR: &str = include_str!("../shaders/FSR.glsl");
const SHADER_CAS: &str = include_str!("../shaders/CAS-scaled.glsl");

/// `Anime4K` v4.0.1 "Mode A (Fast)", in the order its README gives.
const ANIME4K_MODE_A: [(&str, &str); 6] = [
    (
        "Anime4K_Clamp_Highlights.glsl",
        include_str!("../shaders/Anime4K_Clamp_Highlights.glsl"),
    ),
    (
        "Anime4K_Restore_CNN_M.glsl",
        include_str!("../shaders/Anime4K_Restore_CNN_M.glsl"),
    ),
    (
        "Anime4K_Upscale_CNN_x2_M.glsl",
        include_str!("../shaders/Anime4K_Upscale_CNN_x2_M.glsl"),
    ),
    (
        "Anime4K_AutoDownscalePre_x2.glsl",
        include_str!("../shaders/Anime4K_AutoDownscalePre_x2.glsl"),
    ),
    (
        "Anime4K_AutoDownscalePre_x4.glsl",
        include_str!("../shaders/Anime4K_AutoDownscalePre_x4.glsl"),
    ),
    (
        "Anime4K_Upscale_CNN_x2_S.glsl",
        include_str!("../shaders/Anime4K_Upscale_CNN_x2_S.glsl"),
    ),
];

impl Default for PlayerState {
    fn default() -> Self {
        Self {
            position: 0.0,
            position_known: false,
            duration: 0.0,
            cached_secs: 0.0,
            paused: false,
            volume: 100.0,
            muted: false,
            speed: 1.0,
            paused_for_cache: false,
            buffering_pct: 0,
            seeking: false,
            seek_began: None,
            opened_at: None,
            shown: false,
            sub_delay: 0.0,
            audio_delay: 0.0,
            aid: None,
            sid: None,
            secondary_sid: None,
            tracks: Vec::new(),
            copies: Vec::new(),
            chapters: Vec::new(),
            path: None,
            hdr: HdrKind::None,
            video_primaries: String::new(),
            video_gamma: String::new(),
            video_colormatrix: String::new(),
            aspect: 0.0,
            sub_text: String::new(),
        }
    }
}

impl PlayerState {
    /// The subtitle track mpv names, as the file's own when it is the copy's.
    fn own_subtitle(&self, id: &str) -> Option<i64> {
        let id = id.parse::<i64>().ok()?;
        let own = self.copies.iter().find(|(_, copy)| *copy == id);
        Some(own.map_or(id, |(own, _)| *own))
    }
}

/// Something that happened in the player.
#[derive(Debug, Clone, PartialEq)]
pub enum PlayerEvent {
    /// Playback position changed.
    Position {
        /// Seconds from the start.
        secs: f64,
    },
    /// The length of the current file became known.
    Duration {
        /// Total length in seconds.
        secs: f64,
    },
    /// The first frame of a newly loaded file (or after a seek) is on screen.
    Started,
    /// Playback paused to wait for data, or resumed after waiting.
    Buffering {
        /// True while waiting for data.
        stalled: bool,
    },
    /// The current file played to its end.
    Finished,
    /// Playback was stopped and nothing is loaded.
    Closed,
    /// The file's audio, subtitle and video tracks, or which of them is selected,
    /// changed.
    Tracks(Vec<Track>),
    /// The file's chapters became known.
    Chapters(Vec<Chapter>),
    /// Subtitle timing changed, in seconds.
    SubtitleDelay(f64),
    /// Audio sync changed, in seconds.
    AudioDelay(f64),
    /// Speakers or headphones came or went.
    OutputsChanged,
    /// Playback speed changed (`1.0` is normal).
    Speed(f64),
}

/// A chapter of the file.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Chapter {
    /// Where it starts, in seconds.
    pub start: f64,
    /// Its name; often empty or just "Chapter 2".
    pub title: String,
}

/// The parts of a file worth skipping, found from its chapter names.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
pub struct Marks {
    /// The opening titles, as (start, end) seconds.
    pub intro: Option<(f64, f64)>,
    /// Where the end credits start.
    pub credits: Option<f64>,
    /// The "previously on" recap, as (start, end) seconds.
    pub recap: Option<(f64, f64)>,
}

/// Where the opening's times came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum IntroSource {
    /// The file's own chapters.
    Chapters,
    /// `IntroDB`'s times for this episode.
    IntroDb,
    /// The viewer marked it for the title.
    Marker,
}

impl Marks {
    /// Uses the viewer's own intro marker when nothing else found the
    /// opening. A marker past the end of a shorter file is ignored.
    #[must_use]
    pub fn with_marker(self, marker: Option<(f64, f64)>, duration: f64) -> Self {
        let fits = |(start, end): (f64, f64)| {
            start >= 0.0 && end > start && (duration <= 0.0 || end < duration)
        };
        Self {
            intro: self.intro.or_else(|| marker.filter(|m| fits(*m))),
            ..self
        }
    }
}

/// Longest an opening can run; a longer "intro" chapter is part of the episode.
const MAX_INTRO_SECS: f64 = 300.0;

/// Finds the opening and the end credits among a file's chapters.
///
/// `duration` is the file's length, 0 when not yet known. Releases name these
/// chapters variously: `Intro`, `Opening`, `OP` and `Opening Credits`; `Credits`,
/// `Outro`, `Ending` and `ED`.
#[must_use]
pub fn marks(chapters: &[Chapter], duration: f64) -> Marks {
    let name = |c: &Chapter| c.title.trim().to_lowercase();
    let in_first_half = |t: f64| duration <= 0.0 || t < duration * 0.5;
    let intro = chapters.iter().enumerate().find_map(|(i, chapter)| {
        let title = name(chapter);
        let opening = [
            "op",
            "intro",
            "opening",
            "theme",
            "title sequence",
            "main title",
        ]
        .contains(&title.as_str())
            || title.contains("intro")
            || title.starts_with("opening");
        if !opening || !in_first_half(chapter.start) {
            return None;
        }
        let end = chapters.get(i + 1).map(|next| next.start)?;
        (end > chapter.start && end - chapter.start <= MAX_INTRO_SECS)
            .then_some((chapter.start, end))
    });
    let credits = chapters
        .iter()
        .rev()
        .find(|chapter| {
            let title = name(chapter);
            let closing = ["ed", "end", "ending", "outro"].contains(&title.as_str())
                || title.contains("credit") && !title.contains("opening")
                || title.contains("outro")
                || title.starts_with("ending");
            closing && chapter.start > 0.0 && !in_first_half(chapter.start)
        })
        .map(|chapter| chapter.start);
    let recap = chapters.iter().enumerate().find_map(|(i, chapter)| {
        let title = name(chapter);
        let is_recap = title.contains("recap") || title.starts_with("previously");
        if !is_recap || !in_first_half(chapter.start) {
            return None;
        }
        let end = chapters.get(i + 1).map(|next| next.start)?;
        (end > chapter.start && end - chapter.start <= MAX_INTRO_SECS)
            .then_some((chapter.start, end))
    });
    Marks {
        intro,
        credits,
        recap,
    }
}

/// Reads mpv's `chapter-list`, given as JSON.
#[must_use]
pub fn parse_chapters(json: &str) -> Vec<Chapter> {
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct Raw {
        time: f64,
        title: String,
    }
    let raw: Vec<Raw> = serde_json::from_str(json).unwrap_or_default();
    raw.into_iter()
        .map(|r| Chapter {
            start: r.time,
            title: r.title,
        })
        .collect()
}

/// What a track carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum TrackKind {
    /// Sound.
    Audio,
    /// Subtitles.
    Subtitle,
    /// Picture, or anything else mpv lists.
    Video,
}

/// One track of the file, as mpv lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "mirrors the independent flags in mpv's track list"
)]
pub struct Track {
    /// mpv's id for the track, unique within its kind.
    pub id: i64,
    /// What the track carries.
    pub kind: TrackKind,
    /// Language tag, as the file gives it (`en`, `eng`, `jpn`); may be empty.
    pub lang: String,
    /// The track's own name, such as "Signs & Songs"; may be empty.
    pub title: String,
    /// Codec name, such as `aac` or `ass`.
    pub codec: String,
    /// Marked as forced (subtitles for foreign-language lines only).
    pub forced: bool,
    /// Loaded from a separate file rather than the video.
    pub external: bool,
    /// Local path or URL of an external subtitle track, when `external` is true.
    pub external_filename: Option<String>,
    /// Playing now (as the main track of its kind).
    pub selected: bool,
    /// Showing now as the second subtitle track, at the top of the picture.
    pub secondary: bool,
}

impl Track {
    /// Whether these subtitles are text. The others are pictures of text, which
    /// only the player can show.
    #[must_use]
    pub fn is_text(&self) -> bool {
        self.kind == TrackKind::Subtitle
            && !matches!(
                self.codec.as_str(),
                "hdmv_pgs_subtitle" | "dvd_subtitle" | "dvb_subtitle" | "xsub"
            )
    }
}

/// What a chosen track looks like, so the same track can be found in the next
/// episode, whose track ids may differ.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TrackSignature {
    /// Language tag; empty when the track has none.
    pub lang: String,
    /// The track's own name; empty when it has none or it says nothing.
    pub title: String,
    /// Codec name.
    pub codec: String,
    /// Marked as forced.
    pub forced: bool,
}

/// The viewer's subtitle choice for a title.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SubtitleChoice {
    /// Subtitles turned off.
    Off,
    /// A track like this one.
    Track(TrackSignature),
}

/// The audio and subtitle tracks the viewer picked for a title, applied to each of
/// its episodes. `None` leaves that choice to the language preferences.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TrackMemory {
    /// The audio track.
    pub audio: Option<TrackSignature>,
    /// The subtitle track, or Off.
    pub subtitle: Option<SubtitleChoice>,
    /// The second subtitle track shown at the top, or Off.
    pub second: Option<SubtitleChoice>,
}

impl TrackMemory {
    /// Whether nothing is remembered.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.audio.is_none() && self.subtitle.is_none() && self.second.is_none()
    }

    /// Takes in the viewer's switch from `before` to `after`: only a kind whose
    /// selection changed is remembered, so mpv's own first pick never is. Returns
    /// whether anything changed.
    pub fn learn(&mut self, before: &[Track], after: &[Track]) -> bool {
        let old = self.clone();
        if let Some(Switch::To(track)) = switched(before, after, TrackKind::Audio, Slot::Main)
            && let Some(signature) = TrackSignature::of(track)
        {
            self.audio = Some(signature);
        }
        let learn = |choice: &mut Option<SubtitleChoice>, slot| match switched(
            before,
            after,
            TrackKind::Subtitle,
            slot,
        ) {
            Some(Switch::Off) => *choice = Some(SubtitleChoice::Off),
            Some(Switch::To(track)) => {
                if let Some(signature) = TrackSignature::of(track) {
                    *choice = Some(SubtitleChoice::Track(signature));
                }
            }
            None => {}
        };
        learn(&mut self.subtitle, Slot::Main);
        learn(&mut self.second, Slot::Second);
        *self != old
    }

    /// The track ids to select in a newly loaded file, for each kind whose remembered
    /// choice differs from what mpv picked.
    #[must_use]
    pub fn selection(&self, tracks: &[Track]) -> Selection {
        let current = |kind| {
            tracks
                .iter()
                .find(|t| t.kind == kind && t.selected)
                .map(|t| t.id)
        };
        let audio = self
            .audio
            .as_ref()
            .and_then(|want| best_match(tracks, TrackKind::Audio, want))
            .filter(|&id| current(TrackKind::Audio) != Some(id));
        let pick = |choice: &Option<SubtitleChoice>| match choice {
            None => None,
            Some(SubtitleChoice::Off) => Some(SubtitleSwitch::Off),
            Some(SubtitleChoice::Track(want)) => {
                best_match(tracks, TrackKind::Subtitle, want).map(SubtitleSwitch::To)
            }
        };
        let subtitle =
            pick(&self.subtitle).filter(|switch| current(TrackKind::Subtitle) != switch.id());
        // The main subtitle as it will be, which the second one can't repeat.
        let main = subtitle.map_or_else(|| current(TrackKind::Subtitle), SubtitleSwitch::id);
        let showing_second = tracks
            .iter()
            .find(|t| t.kind == TrackKind::Subtitle && t.secondary)
            .map(|t| t.id);
        let second = pick(&self.second)
            .filter(|switch| switch.id().is_none() || switch.id() != main)
            .filter(|switch| showing_second != switch.id());
        Selection {
            audio,
            subtitle,
            second,
        }
    }
}

/// Tracks to switch to; `None` leaves a kind as it is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Selection {
    /// The audio track id.
    pub audio: Option<i64>,
    /// The subtitle track, or Off.
    pub subtitle: Option<SubtitleSwitch>,
    /// The second subtitle track, or Off.
    pub second: Option<SubtitleSwitch>,
}

/// A subtitle track to switch to, or none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubtitleSwitch {
    /// Turn subtitles off.
    Off,
    /// The track with this id.
    To(i64),
}

impl SubtitleSwitch {
    /// The track id, or `None` for Off.
    #[must_use]
    pub const fn id(self) -> Option<i64> {
        match self {
            Self::Off => None,
            Self::To(id) => Some(id),
        }
    }
}

/// Which of a kind's selections: the main one, or the second subtitle.
#[derive(Clone, Copy)]
enum Slot {
    Main,
    Second,
}

impl Slot {
    const fn holds(self, track: &Track) -> bool {
        match self {
            Self::Main => track.selected,
            Self::Second => track.secondary,
        }
    }
}

/// How the selected track of one kind changed.
enum Switch<'a> {
    Off,
    To(&'a Track),
}

impl Selection {
    /// Marks the switched tracks selected in `tracks`, as mpv will soon report them.
    pub fn apply_to(self, tracks: &mut [Track]) {
        let mut switch = |kind, id: Option<i64>| {
            for track in tracks.iter_mut().filter(|t| t.kind == kind) {
                track.selected = Some(track.id) == id;
            }
        };
        if let Some(id) = self.audio {
            switch(TrackKind::Audio, Some(id));
        }
        if let Some(subtitle) = self.subtitle {
            switch(TrackKind::Subtitle, subtitle.id());
        }
        if let Some(second) = self.second {
            for track in tracks.iter_mut().filter(|t| t.kind == TrackKind::Subtitle) {
                track.secondary = Some(track.id) == second.id();
            }
        }
    }
}

impl TrackSignature {
    /// The signature of a track, or `None` when nothing could find it again: an
    /// external file with no language (its name is the episode's file name).
    #[must_use]
    pub fn of(track: &Track) -> Option<Self> {
        let title = if track.external || !meaningful_title(&track.title) {
            String::new()
        } else {
            track.title.trim().to_owned()
        };
        let lang = track.lang.trim().to_ascii_lowercase();
        if lang.is_empty() && title.is_empty() {
            return None;
        }
        Some(Self {
            lang,
            title,
            codec: track.codec.clone(),
            forced: track.forced,
        })
    }
}

/// How the selected track of `kind` changed between the two lists, if it did.
fn switched<'a>(
    before: &[Track],
    after: &'a [Track],
    kind: TrackKind,
    slot: Slot,
) -> Option<Switch<'a>> {
    let selected = |list: &[Track]| {
        list.iter()
            .find(|t| t.kind == kind && slot.holds(t))
            .map(|t| t.id)
    };
    let (was, now) = (selected(before), selected(after));
    if was == now || after.iter().all(|t| t.kind != kind) {
        return None;
    }
    Some(
        now.and_then(|id| after.iter().find(|t| t.kind == kind && t.id == id))
            .map_or(Switch::Off, Switch::To),
    )
}

/// The track of `kind` most like `want`. Its language must match (when `want` has
/// one); then a forced flag, name and codec that match count, in that order.
fn best_match(tracks: &[Track], kind: TrackKind, want: &TrackSignature) -> Option<i64> {
    tracks
        .iter()
        .filter(|t| t.kind == kind)
        .filter_map(|t| {
            let have = TrackSignature::of(t)?;
            if !same_language(&have.lang, &want.lang) {
                return None;
            }
            let named = !want.title.is_empty() && have.title.eq_ignore_ascii_case(&want.title);
            if want.lang.is_empty() && !named {
                return None;
            }
            let score = u8::from(have.forced == want.forced) * 4
                + u8::from(named) * 2
                + u8::from(have.codec == want.codec);
            Some((score, t.id))
        })
        // The first of equally good tracks wins: files list the main one first.
        .fold(None, |best: Option<(u8, i64)>, (score, id)| match best {
            Some((top, _)) if top >= score => best,
            _ => Some((score, id)),
        })
        .map(|(_, id)| id)
}

/// Whether two language tags name the same language: `en`, `eng` and `en-US`
/// are all English.
fn same_language(a: &str, b: &str) -> bool {
    language_key(a) == language_key(b)
}

/// Two-letter codes and the other ways files write each, its name last.
const LANGUAGES: &[(&str, &[&str])] = &[
    ("ar", &["ara", "arabic"]),
    ("bg", &["bul", "bulgarian"]),
    ("bn", &["ben", "bengali"]),
    ("bs", &["bos", "bosnian"]),
    ("ca", &["cat", "catalan"]),
    ("cs", &["cze", "ces", "czech"]),
    ("da", &["dan", "danish"]),
    ("de", &["ger", "deu", "german"]),
    ("el", &["gre", "ell", "greek"]),
    ("en", &["eng", "english"]),
    ("es", &["spa", "spn", "spanish"]),
    ("et", &["est", "estonian"]),
    ("eu", &["baq", "eus", "basque"]),
    ("fa", &["per", "fas", "persian", "farsi"]),
    ("fi", &["fin", "finnish"]),
    ("fr", &["fre", "fra", "french"]),
    ("gl", &["glg", "galician"]),
    ("he", &["heb", "iw", "hebrew"]),
    ("hi", &["hin", "hindi"]),
    ("hr", &["hrv", "scr", "croatian"]),
    ("hu", &["hun", "hungarian"]),
    ("id", &["ind", "in", "indonesian"]),
    ("is", &["ice", "isl", "icelandic"]),
    ("it", &["ita", "italian"]),
    ("ja", &["jpn", "japanese"]),
    ("ka", &["geo", "kat", "georgian"]),
    ("ko", &["kor", "korean"]),
    ("lt", &["lit", "lithuanian"]),
    ("lv", &["lav", "latvian"]),
    ("mk", &["mac", "mkd", "macedonian"]),
    ("ml", &["mal", "malayalam"]),
    ("mr", &["mar", "marathi"]),
    ("ms", &["may", "msa", "malay"]),
    ("ne", &["nep", "nepali"]),
    ("nl", &["dut", "nld", "dutch"]),
    ("no", &["nor", "nob", "nb", "nn", "nno", "norwegian"]),
    ("pl", &["pol", "polish"]),
    ("pt", &["por", "pob", "pb", "portuguese"]),
    ("ro", &["rum", "ron", "mo", "romanian"]),
    ("ru", &["rus", "russian"]),
    ("sk", &["slo", "slk", "slovak"]),
    ("sl", &["slv", "slovenian"]),
    ("sq", &["alb", "sqi", "albanian"]),
    ("sr", &["srp", "scc", "serbian"]),
    ("sv", &["swe", "swedish"]),
    ("ta", &["tam", "tamil"]),
    ("te", &["tel", "telugu"]),
    ("th", &["tha", "thai"]),
    ("tl", &["tgl", "fil", "tagalog", "filipino"]),
    ("tr", &["tur", "turkish"]),
    ("uk", &["ukr", "ukrainian"]),
    ("ur", &["urd", "urdu"]),
    ("vi", &["vie", "vietnamese"]),
    ("zh", &["cn", "chi", "zho", "zht", "zhs", "ze", "chinese"]),
];

/// Every way files write the language `code`, as a list for mpv.
#[must_use]
pub(crate) fn language_tags(code: &str) -> String {
    let code = language_key(code);
    let others = LANGUAGES.iter().find(|(two, _)| *two == code);
    let mut tags = vec![code.as_str()];
    tags.extend(others.into_iter().flat_map(|(_, names)| names.iter()));
    tags.join(",")
}

/// The English name of the language `code`, when known.
#[must_use]
pub fn language_name(code: &str) -> Option<&'static str> {
    let code = language_key(code);
    let (_, names) = LANGUAGES.iter().find(|(two, _)| *two == code)?;
    names.last().copied()
}

/// [`language_name`] as it is written on its own: `Spanish`.
#[must_use]
pub fn language_title(code: &str) -> Option<String> {
    let name = language_name(code)?;
    let (first, rest) = name.split_at_checked(1)?;
    Some(format!("{}{rest}", first.to_ascii_uppercase()))
}

/// The two-letter code of a language however it is written: `spa`, `Spanish`
/// and `es-419` are all `es`. Unknown ones come back in lower case.
#[must_use]
pub fn language_key(tag: &str) -> String {
    let tag = tag.trim().to_ascii_lowercase();
    let base = tag.split(['-', '_', ' ']).next().unwrap_or_default();
    LANGUAGES
        .iter()
        .find(|(_, names)| names.contains(&base))
        .map_or_else(|| base.to_owned(), |(two, _)| (*two).to_owned())
}

/// Whether a track's name says something: files often name tracks after their
/// language or extension, which another episode may not repeat.
fn meaningful_title(title: &str) -> bool {
    let title = title.trim().to_ascii_lowercase();
    !title.is_empty()
        && !["sub", "srt", "idx", "ass", "subtitle", "subtitles"].contains(&title.as_str())
}

/// Reads mpv's `track-list`, given as JSON.
#[must_use]
pub fn parse_tracks(json: &str) -> Vec<Track> {
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct Raw {
        id: i64,
        #[serde(rename = "type")]
        kind: String,
        lang: String,
        title: String,
        codec: String,
        forced: bool,
        external: bool,
        #[serde(rename = "external-filename")]
        external_filename: Option<String>,
        selected: bool,
        /// 0 for the main selection, 1 for the second subtitle (mpv 0.37+).
        #[serde(rename = "main-selection")]
        main_selection: Option<i64>,
    }
    let raw: Vec<Raw> = serde_json::from_str(json).unwrap_or_default();
    raw.into_iter()
        .map(|r| Track {
            id: r.id,
            kind: match r.kind.as_str() {
                "audio" => TrackKind::Audio,
                "sub" => TrackKind::Subtitle,
                _ => TrackKind::Video,
            },
            lang: r.lang,
            title: r.title,
            codec: r.codec,
            forced: r.forced,
            external: r.external,
            external_filename: r.external_filename,
            selected: r.selected && r.main_selection != Some(1),
            secondary: r.selected && r.main_selection == Some(1),
        })
        .collect()
}

/// mpv options: render through the app (`vo=libmpv`), keep the last frame at the end
/// of a file so the app decides what comes next, and buffer generously for torrents.
const OPTIONS: &[(&str, &str)] = &[
    ("vo", "libmpv"),
    ("hwdec", "auto-safe"),
    // Draw frames without waiting for their display time: mpv renders on the UI
    // thread, and its default 50 ms wait made scrolling stutter during playback.
    ("video-timing-offset", "0"),
    ("idle", "yes"),
    ("keep-open", "yes"),
    ("ytdl", "no"),
    ("cache", "yes"),
    // With the cache on, mpv reads ahead for hours unless told otherwise, so every
    // film filled the whole 256 MB and lent what it didn't use to the past.
    // 90 s is well past what `planner::falls_behind` waits for, and a heavy 4K
    // film can still use all of it.
    ("demuxer-max-bytes", "256MiB"),
    ("cache-secs", "90"),
    ("demuxer-readahead-secs", "60"),
    ("demuxer-max-back-bytes", "32MiB"),
    ("demuxer-donate-buffer", "no"),
    // A deeper audio buffer than mpv's 0.2 s: when the Mac is short of memory the
    // app can stall for a moment, and an empty buffer replays a blip of sound.
    ("audio-buffer", "0.5"),
    ("input-default-bindings", "no"),
    // One clean subtitle look for every file: white text, thin dark outline, soft
    // shadow. "force" also restyles styled (ASS) tracks that ship odd colours.
    ("sub-ass-override", "force"),
    ("sub-font", "Helvetica Neue"),
    ("sub-font-size", "46"),
    ("sub-bold", "no"),
    ("sub-color", "#FFFFFFFF"),
    ("sub-border-style", "outline-and-shadow"),
    ("sub-outline-size", "2.2"),
    ("sub-outline-color", "#E6000000"),
    ("sub-shadow-offset", "1.5"),
    ("sub-shadow-color", "#99000000"),
    ("sub-spacing", "0.3"),
    ("osc", "no"),
    ("terminal", "no"),
];

/// What libmpv before 0.39 called an option; empty if it had nothing like it, or
/// was built without scripts, as on phones, and so has nothing to turn off.
fn older_name(option: &str) -> Option<&'static str> {
    match option {
        "sub-outline-size" => Some("sub-border-size"),
        "sub-outline-color" => Some("sub-border-color"),
        "sub-border-style" | "ytdl" | "osc" => Some(""),
        _ => None,
    }
}

/// HDR to SDR tone-mapping (`E2`). Set best-effort: an older libmpv that lacks one
/// of these must still play.
const HDR_OPTIONS: &[(&str, &str)] = &[
    ("tone-mapping", "bt.2446a"),
    ("hdr-compute-peak", "yes"),
    ("gamut-mapping-mode", "perceptual"),
];

/// How subtitles look: a global default in Settings, which a title can override.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SubtitleStyle {
    /// Text size, percent of the normal size (50–200).
    pub size: u32,
    /// Height on screen: 100 sits at the bottom, 50 halfway up.
    pub position: u32,
    /// Opacity of a box behind the text, percent; 0 draws only an outline and
    /// shadow.
    pub background: u32,
    /// Keep the look styled (ASS) subtitles ship with, instead of restyling them.
    pub native_ass: bool,
    /// Text colour, `0xRRGGBB`.
    pub color: u32,
    /// Outline thickness in tenths of a pixel (0–60); 0 draws none.
    pub outline: u32,
    /// Outline colour, `0xRRGGBB`.
    pub outline_color: u32,
}

impl Default for SubtitleStyle {
    fn default() -> Self {
        Self {
            size: 100,
            position: 100,
            background: 0,
            native_ass: false,
            color: 0x00FF_FFFF,
            outline: 22,
            outline_color: 0,
        }
    }
}

/// The text colours offered for subtitles, with their names.
pub const SUBTITLE_COLORS: [(u32, &str); 5] = [
    (0x00FF_FFFF, "White"),
    (0x00FF_EB3B, "Yellow"),
    (0x0080_E5FF, "Cyan"),
    (0x0076_FF03, "Green"),
    (0x00FF_C0CB, "Pink"),
];

/// The outline colours offered for subtitles, with their names.
pub const OUTLINE_COLORS: [(u32, &str); 3] = [
    (0x0000_0000, "Black"),
    (0x0040_4040, "Grey"),
    (0x0000_2B5C, "Navy"),
];

/// The mpv properties that give subtitles `style`.
#[must_use]
pub fn subtitle_properties(style: &SubtitleStyle) -> Vec<(&'static str, String)> {
    let size = style.size.clamp(50, 200);
    let alpha = style.background.min(100) * 255 / 100;
    vec![
        ("sub-scale", format!("{}.{:02}", size / 100, size % 100)),
        ("sub-pos", style.position.clamp(50, 100).to_string()),
        (
            "sub-ass-override",
            if style.native_ass { "scale" } else { "force" }.to_owned(),
        ),
        (
            "sub-border-style",
            if alpha > 0 {
                "background-box"
            } else {
                "outline-and-shadow"
            }
            .to_owned(),
        ),
        ("sub-back-color", format!("#{alpha:02X}000000")),
        ("sub-color", format!("#{:06X}", style.color & 0x00FF_FFFF)),
        (
            "sub-outline-size",
            format!(
                "{}.{}",
                style.outline.min(60) / 10,
                style.outline.min(60) % 10
            ),
        ),
        (
            "sub-outline-color",
            format!("#E6{:06X}", style.outline_color & 0x00FF_FFFF),
        ),
    ]
}

/// The label of the loudness filter, to remove it again.
const LOUDNESS_LABEL: &str = "@sajilo-loudness";
/// ffmpeg's dynamic normaliser: half-second frames, smoothed over 25 of them, with
/// a peak target a little under full scale so it never clips.
const LOUDNESS_FILTER: &str = "@sajilo-loudness:lavfi=[dynaudnorm=f=500:g=25:p=0.9]";

/// Property observations: (name, format, id).
const OBSERVED: &[(&str, Format, u64)] = &[
    ("time-pos", Format::Double, 1),
    ("duration", Format::Double, 2),
    ("paused-for-cache", Format::Flag, 3),
    ("eof-reached", Format::Flag, 4),
    ("idle-active", Format::Flag, 5),
    // Node properties arrive as JSON when observed as strings.
    ("track-list", Format::String, 6),
    ("chapter-list", Format::String, 7),
    ("sub-delay", Format::Double, 8),
    ("audio-delay", Format::Double, 9),
    ("pause", Format::Flag, 10),
    ("volume", Format::Double, 11),
    ("mute", Format::Flag, 12),
    ("speed", Format::Double, 13),
    ("demuxer-cache-duration", Format::Double, 14),
    ("cache-buffering-state", Format::Int64, 15),
    ("seeking", Format::Flag, 16),
    ("aid", Format::String, 17),
    ("sid", Format::String, 18),
    ("secondary-sid", Format::String, 19),
    ("path", Format::String, 20),
    ("video-params/primaries", Format::String, 21),
    ("video-params/gamma", Format::String, 22),
    ("video-params/colormatrix", Format::String, 23),
    ("video-params/aspect", Format::Double, 24),
    ("sub-text", Format::String, 25),
    ("audio-device-list", Format::String, 26),
    ("cache-pause", Format::Flag, 27),
];

/// Keeps the video going through a track switch.
///
/// mpv then reads the file again from a little earlier and takes its cache for
/// empty, so it would stop, though what was loaded is still there.
/// `forward_events` undoes this afterwards.
pub fn hold_on(mpv: &Mpv) {
    if let Err(e) = mpv.set_property("cache-pause", false) {
        tracing::debug!(error = %e, "cache-pause");
    }
}

/// Whether mpv may stop for an empty cache again, `off` after a track switch: once
/// it has caught up, or in any case after a while.
fn may_pause_again(off: Duration, state: &PlayerState) -> bool {
    let to_the_end = state.duration - state.position;
    off >= Duration::from_secs(20)
        || (off >= Duration::from_secs(1)
            && (state.cached_secs >= 5.0 || state.cached_secs + 1.0 >= to_the_end))
}

/// Preferred track languages, as mpv language lists (`en,eng`).
pub struct Languages<'a> {
    /// Subtitle languages in order of preference.
    pub subtitles: &'a str,
    /// Audio languages in order of preference; empty keeps the default track.
    pub audio: &'a str,
}

/// The embedded mpv instance.
pub struct Player {
    mpv: &'static Mpv,
    state_rx: watch::Receiver<PlayerState>,
    subtitles: SubtitleLine,
}

impl Player {
    /// Starts libmpv and a thread that reports its events on `events`.
    ///
    /// The mpv handle lives until the process exits: the window keeps a render
    /// context that borrows it for the whole run.
    ///
    /// # Errors
    /// Fails when libmpv cannot be initialised.
    pub fn new(events: mpsc::Sender<PlayerEvent>) -> anyhow::Result<Self> {
        let mpv = Mpv::with_initializer(|init| {
            for (name, value) in OPTIONS {
                if let Err(e) = init.set_option(name, *value) {
                    // An older libmpv, as on phones, knows it by another name.
                    match older_name(name) {
                        Some("") => {}
                        Some(name) => init.set_option(name, *value)?,
                        None => {
                            tracing::error!(option = name, error = %e, "mpv option");
                            return Err(e);
                        }
                    }
                }
            }
            for (name, value) in HDR_OPTIONS {
                if let Err(e) = init.set_option(name, *value) {
                    tracing::warn!(option = name, error = %e, "mpv lacks an HDR option");
                }
            }
            Ok(())
        })
        .map_err(|e| anyhow::anyhow!("starting libmpv: {e}"))?;
        let mpv: &'static Mpv = Box::leak(Box::new(mpv));

        let client = mpv
            .create_client(Some("sajilo-events"))
            .map_err(|e| anyhow::anyhow!("creating mpv client: {e}"))?;
        for (name, format, id) in OBSERVED {
            client
                .observe_property(name, *format, *id)
                .map_err(|e| anyhow::anyhow!("observing {name}: {e}"))?;
        }
        let (state_tx, state_rx) = watch::channel(PlayerState::default());
        std::thread::Builder::new()
            .name("mpv-events".into())
            .spawn(move || forward_events(&client, &events, &state_tx))
            .context("starting mpv event thread")?;
        Ok(Self {
            mpv,
            state_rx,
            subtitles: SubtitleLine::new(mpv)?,
        })
    }

    /// Where every choice of subtitles goes.
    #[must_use]
    pub const fn subtitles(&self) -> &SubtitleLine {
        &self.subtitles
    }

    /// The mpv handle, for the window's renderer and transport controls.
    #[must_use]
    pub const fn mpv(&self) -> &'static Mpv {
        self.mpv
    }

    /// Live playback state updated by the `mpv-events` thread without blocking.
    #[must_use]
    pub fn state(&self) -> watch::Receiver<PlayerState> {
        self.state_rx.clone()
    }

    /// Plays `url`, starting `start_secs` in, titled `title`, with the given external
    /// subtitle files and language preferences.
    ///
    /// # Errors
    /// Fails when mpv rejects the command.
    pub fn load(
        &self,
        url: &str,
        start_secs: f64,
        title: &str,
        subtitles: &[String],
        languages: &Languages<'_>,
    ) -> anyhow::Result<()> {
        let mpv = self.mpv;
        mpv.set_property("start", format!("{start_secs:.1}"))
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        mpv.set_property("force-media-title", title)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        mpv.set_property("slang", languages.subtitles)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        mpv.set_property("alang", languages.audio)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        // No subtitles in a language the viewer didn't ask for, even when the
        // file marks that track as default. Forced tracks (signs, foreign
        // lines) still show. Older mpv lacks the option; that's fine.
        let _ignored = mpv.set_property("subs-fallback", "no");
        // Reset any Live TV headers so they never leak onto normal playback.
        mpv.set_property("referrer", "")
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        mpv.set_property("user-agent", "libmpv")
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        // The app's own stream server waits for pieces, sometimes for a while:
        // the controller's watchdog decides when to give up on it, not ffmpeg.
        // 0 means ffmpeg's default, which never times out.
        let local = url.starts_with("http://127.0.0.1:");
        mpv.set_property("network-timeout", if local { 0_i64 } else { 60 })
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        mpv.set_property("cache-pause-wait", crate::planner::PAUSE_WAIT_MIN_SECS)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        // `sub-files` applies to the next file loaded; `change-list ... append` takes one
        // item verbatim, so URLs with ':' are safe.
        mpv.command("change-list", &["sub-files", "clr", ""])
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        for subtitle in subtitles {
            mpv.command("change-list", &["sub-files", "append", subtitle])
                .map_err(|e| anyhow::anyhow!("{e}"))?;
        }
        mpv.command("loadfile", &[url, "replace"])
            .map_err(|e| anyhow::anyhow!("loading video: {e}"))?;
        mpv.set_property("pause", false)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        Ok(())
    }

    /// Loads a Live TV stream with optional `Referer` and `User-Agent` headers.
    ///
    /// # Errors
    /// Fails when mpv rejects a property or the `loadfile` command.
    pub fn load_live(
        &self,
        url: &str,
        title: &str,
        referrer: Option<&str>,
        user_agent: Option<&str>,
    ) -> anyhow::Result<()> {
        let mpv = self.mpv;
        mpv.set_property("start", "0")
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        mpv.set_property("force-media-title", title)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        mpv.set_property("referrer", referrer.unwrap_or(""))
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        mpv.set_property("user-agent", user_agent.unwrap_or("libmpv"))
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        mpv.set_property("network-timeout", 60_i64)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        mpv.set_property("cache-pause-wait", crate::planner::PAUSE_WAIT_MIN_SECS)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        mpv.command("change-list", &["sub-files", "clr", ""])
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        mpv.command("loadfile", &[url, "replace"])
            .map_err(|e| anyhow::anyhow!("loading live stream: {e}"))?;
        mpv.set_property("pause", false)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        Ok(())
    }

    /// Adds a subtitle file to what is playing and switches to it, without
    /// interrupting playback.
    ///
    /// # Errors
    /// Fails when mpv cannot read the file.
    pub fn add_subtitle(&self, path: &str) -> anyhow::Result<()> {
        self.mpv
            .command("sub-add", &[path, "select"])
            .map_err(|e| anyhow::anyhow!("adding subtitle: {e}"))
    }

    /// Switches tracks; see [`Selection`].
    ///
    /// # Errors
    /// Fails when mpv rejects a track.
    pub fn select(&self, selection: Selection) -> anyhow::Result<()> {
        if let Some(id) = selection.audio {
            hold_on(self.mpv);
            self.mpv
                .set_property("aid", id)
                .map_err(|e| anyhow::anyhow!("choosing audio track {id}: {e}"))?;
        }
        for (property, switch) in [
            ("sid", selection.subtitle),
            ("secondary-sid", selection.second),
        ] {
            match switch {
                None => {}
                Some(SubtitleSwitch::Off) => {
                    self.subtitles.set(property, Show::Word("no".to_owned()));
                }
                Some(SubtitleSwitch::To(id)) => self.subtitles.set(property, Show::Track(id)),
            }
        }
        Ok(())
    }

    /// Turns loudness leveling on or off; it applies to what is playing at once.
    /// Safe to repeat: the filter is never added twice.
    ///
    /// # Errors
    /// Fails when mpv rejects the filter.
    pub fn level_loudness(&self, on: bool) -> anyhow::Result<()> {
        // Removing a filter that isn't there fails harmlessly.
        let _ignored = self.mpv.command("af", &["remove", LOUDNESS_LABEL]);
        if !on {
            return Ok(());
        }
        self.mpv
            .command("af", &["add", LOUDNESS_FILTER])
            .map_err(|e| anyhow::anyhow!("setting loudness leveling: {e}"))
    }

    /// Sets the playback speed (`1.0` is normal).
    ///
    /// # Errors
    /// Fails when mpv rejects the speed.
    pub fn set_speed(&self, speed: f64) -> anyhow::Result<()> {
        self.mpv
            .set_property("speed", speed)
            .map_err(|e| anyhow::anyhow!("setting speed: {e}"))
    }

    /// Sets subtitle timing and audio sync.
    ///
    /// # Errors
    /// Fails when mpv rejects a property.
    pub fn set_sync(&self, subtitle: f64, audio: f64) -> anyhow::Result<()> {
        self.mpv
            .set_property("sub-delay", subtitle)
            .map_err(|e| anyhow::anyhow!("setting subtitle timing: {e}"))?;
        self.mpv
            .set_property("audio-delay", audio)
            .map_err(|e| anyhow::anyhow!("setting audio sync: {e}"))
    }

    /// Sets subtitle delay (`sub-delay`) in seconds without touching audio delay.
    ///
    /// # Errors
    /// Fails when mpv rejects `sub-delay`.
    pub fn set_sub_delay(&self, secs: f64) -> anyhow::Result<()> {
        self.mpv
            .set_property("sub-delay", secs)
            .map_err(|e| anyhow::anyhow!("setting subtitle timing: {e}"))
    }

    /// Materializes bundled MIT shaders into `shader_dir` and applies `preset` live (`E1`).
    ///
    /// # Errors
    /// Fails when shader files cannot be written or mpv rejects `glsl-shaders`.
    pub fn set_shader_preset(
        &self,
        preset: ShaderPreset,
        shader_dir: &std::path::Path,
    ) -> anyhow::Result<()> {
        if preset == ShaderPreset::Off {
            return self
                .mpv
                .command("change-list", &["glsl-shaders", "clr", ""])
                .map_err(|e| anyhow::anyhow!("clearing shaders: {e}"));
        }
        std::fs::create_dir_all(shader_dir)?;
        let mut paths = Vec::new();
        for (name, source) in preset.files() {
            let path = shader_dir.join(name);
            // Rewrite only when missing or changed, so each start doesn't touch the disk.
            if std::fs::read_to_string(&path).ok().as_deref() != Some(*source) {
                std::fs::write(&path, source)?;
            }
            paths.push(path);
        }
        let joined = shader_list_arg(&paths);
        self.mpv
            .command("change-list", &["glsl-shaders", "set", &joined])
            .map_err(|e| anyhow::anyhow!("setting shaders: {e}"))
    }

    /// Applies Smooth Motion (`video-sync=display-resample` + optional `interpolation`) (`E3`).
    ///
    /// # Errors
    /// Fails when mpv rejects the properties.
    pub fn set_smooth_motion(&self, enabled: bool, interpolate: bool) -> anyhow::Result<()> {
        let sync = if enabled { "display-resample" } else { "audio" };
        self.mpv
            .set_property("video-sync", sync)
            .map_err(|e| anyhow::anyhow!("setting video-sync: {e}"))?;
        let interp = if enabled && interpolate { "yes" } else { "no" };
        self.mpv
            .set_property("interpolation", interp)
            .map_err(|e| anyhow::anyhow!("setting interpolation: {e}"))
    }

    /// Sets the volume (0–130) and mute.
    ///
    /// # Errors
    /// Fails when mpv rejects a property.
    pub fn set_volume(&self, volume: f64, muted: bool) -> anyhow::Result<()> {
        self.mpv
            .set_property("volume", volume.clamp(0.0, 130.0))
            .and_then(|()| self.mpv.set_property("mute", muted))
            .map_err(|e| anyhow::anyhow!("setting volume: {e}"))
    }

    /// Styles subtitles; it applies to what is playing at once.
    ///
    /// # Errors
    /// Fails when mpv rejects a property.
    pub fn style_subtitles(&self, style: &SubtitleStyle) -> anyhow::Result<()> {
        for (name, value) in subtitle_properties(style) {
            let set = self.mpv.set_property(name, value.as_str());
            match (set, older_name(name)) {
                (Ok(()), _) | (Err(_), Some("")) => Ok(()),
                (Err(_), Some(name)) => self.mpv.set_property(name, value.as_str()),
                (Err(e), None) => Err(e),
            }
            .map_err(|e| anyhow::anyhow!("setting {name}: {e}"))?;
        }
        Ok(())
    }

    /// Stops playback and unloads the file.
    ///
    /// # Errors
    /// Fails when mpv rejects the command.
    pub fn stop(&self) -> anyhow::Result<()> {
        self.mpv
            .command("stop", &[])
            .map_err(|e| anyhow::anyhow!("stopping video: {e}"))
    }

    /// Sets how many seconds mpv buffers before it resumes after running dry.
    ///
    /// # Errors
    /// Fails when mpv rejects the property.
    pub fn set_cache_pause_wait(&self, secs: f64) -> anyhow::Result<()> {
        self.mpv
            .set_property("cache-pause-wait", secs)
            .map_err(|e| anyhow::anyhow!("setting cache-pause-wait: {e}"))
    }

    /// Pauses or unpauses playback.
    ///
    /// # Errors
    /// Fails when mpv rejects the property change.
    pub fn set_paused(&self, paused: bool) -> anyhow::Result<()> {
        self.mpv
            .set_property("pause", paused)
            .map_err(|e| anyhow::anyhow!("setting pause: {e}"))
    }

    /// Seeks to `secs` from the start of the file.
    ///
    /// # Errors
    /// Fails when mpv rejects the seek command.
    pub fn seek_to(&self, secs: f64) -> anyhow::Result<()> {
        let target = format!("{secs:.3}");
        self.mpv
            .command("seek", &[target.as_str(), "absolute"])
            .map_err(|e| anyhow::anyhow!("seeking to {target}: {e}"))
    }

    /// Current playback position in seconds, if known.
    #[must_use]
    pub fn time_pos(&self) -> Option<f64> {
        let state = self.state_rx.borrow();
        state.position_known.then_some(state.position)
    }
}

fn forward_events(
    client: &Mpv,
    events: &mpsc::Sender<PlayerEvent>,
    state: &watch::Sender<PlayerState>,
) {
    let mut pause_off: Option<Instant> = None;
    loop {
        if pause_off.is_some_and(|at| may_pause_again(at.elapsed(), &state.borrow())) {
            pause_off = None;
            if let Err(e) = client.set_property("cache-pause", true) {
                tracing::debug!(error = %e, "cache-pause");
            }
        }
        let Some(result) = client.wait_event(1.0) else {
            continue;
        };
        if let Ok(Event::PropertyChange {
            name: "cache-pause",
            change: PropertyData::Flag(on),
            ..
        }) = &result
        {
            pause_off = (!on).then(Instant::now);
        }
        let event = match result {
            Ok(Event::Shutdown) => {
                let _closed_receiver_is_fine = events.blocking_send(PlayerEvent::Closed);
                return;
            }
            Ok(event) => {
                state.send_modify(|s| apply_state_event(s, &event));
                match map_event(&event) {
                    // As the viewer sees them: without the subtitles' copy.
                    Some(PlayerEvent::Tracks(_)) => {
                        Some(PlayerEvent::Tracks(state.borrow().tracks.clone()))
                    }
                    other => other,
                }
            }
            Err(e) => {
                tracing::debug!(error = %e, "mpv event");
                None
            }
        };
        if let Some(event) = event
            && events.blocking_send(event).is_err()
        {
            return;
        }
    }
}

impl PlayerState {
    /// Takes the player's list of tracks, those of the second open of the file
    /// standing for its own.
    fn take_tracks(&mut self, listed: Vec<Track>) {
        let (tracks, copies) = fold_copy(listed, self.path.as_deref());
        if !copies.is_empty() {
            let showing = |on: fn(&Track) -> bool| {
                tracks
                    .iter()
                    .find(|t| t.kind == TrackKind::Subtitle && on(t))
                    .map(|t| t.id)
            };
            self.sid = showing(|t| t.selected);
            self.secondary_sid = showing(|t| t.secondary);
        }
        self.tracks = tracks;
        self.copies = copies;
    }
}

/// Seeks slower than this are logged.
const SLOW_SEEK_MS: u128 = 400;

fn apply_state_event(state: &mut PlayerState, event: &Event<'_>) {
    match event {
        Event::StartFile => {
            state.position = 0.0;
            state.position_known = false;
            state.seeking = false;
            state.buffering_pct = 0;
            state.opened_at = Some(std::time::Instant::now());
            state.shown = false;
        }
        Event::PlaybackRestart => state.shown = state.opened_at.is_some(),
        Event::PropertyChange { name, change, .. } => match (*name, change) {
            ("time-pos", PropertyData::Double(secs)) => {
                state.position = *secs;
                state.position_known = true;
            }
            ("time-pos", PropertyData::None) => state.position_known = false,
            ("duration", PropertyData::Double(secs)) => state.duration = *secs,
            ("duration", PropertyData::None) => state.duration = 0.0,
            ("video-params/aspect", PropertyData::Double(aspect)) => state.aspect = *aspect,
            ("video-params/aspect", PropertyData::None) => state.aspect = 0.0,
            ("demuxer-cache-duration", PropertyData::Double(secs)) => state.cached_secs = *secs,
            ("demuxer-cache-duration", PropertyData::None) => state.cached_secs = 0.0,
            ("pause", PropertyData::Flag(paused)) => state.paused = *paused,
            ("volume", PropertyData::Double(vol)) => state.volume = *vol,
            ("mute", PropertyData::Flag(muted)) => state.muted = *muted,
            ("speed", PropertyData::Double(speed)) => state.speed = *speed,
            ("paused-for-cache", PropertyData::Flag(stalled)) => {
                state.paused_for_cache = *stalled;
            }
            ("cache-buffering-state", PropertyData::Int64(pct)) => {
                state.buffering_pct = (*pct).clamp(0, 100);
            }
            ("cache-buffering-state", PropertyData::None) => state.buffering_pct = 0,
            ("seeking", PropertyData::Flag(seeking)) => {
                state.seeking = *seeking;
                if *seeking {
                    state.seek_began.get_or_insert_with(std::time::Instant::now);
                } else if let Some(began) = state.seek_began.take() {
                    let ms = began.elapsed().as_millis();
                    // Those within what is loaded take a few frames.
                    if state.position_known && ms >= SLOW_SEEK_MS {
                        tracing::info!(ms, to = state.position, "a slow seek");
                    }
                }
            }
            ("sub-delay", PropertyData::Double(secs)) => state.sub_delay = *secs,
            ("audio-delay", PropertyData::Double(secs)) => state.audio_delay = *secs,
            ("aid", PropertyData::Str(val)) => state.aid = val.parse::<i64>().ok(),
            ("sid", PropertyData::Str(val)) => state.sid = state.own_subtitle(val),
            ("secondary-sid", PropertyData::Str(val)) => {
                state.secondary_sid = state.own_subtitle(val);
            }
            ("track-list", PropertyData::Str(json)) => {
                state.take_tracks(parse_tracks(json));
            }
            ("chapter-list", PropertyData::Str(json)) => state.chapters = parse_chapters(json),
            ("path", PropertyData::Str(path)) => {
                state.path = (!path.is_empty()).then(|| (*path).to_owned());
            }
            ("path", PropertyData::None) => state.path = None,
            ("sub-text", PropertyData::Str(text)) => (*text).clone_into(&mut state.sub_text),
            ("sub-text", PropertyData::None) => state.sub_text.clear(),
            ("video-params/primaries", PropertyData::Str(v)) => {
                (*v).clone_into(&mut state.video_primaries);
                state.hdr = detect_hdr(
                    &state.video_primaries,
                    &state.video_gamma,
                    &state.video_colormatrix,
                );
            }
            ("video-params/gamma", PropertyData::Str(v)) => {
                (*v).clone_into(&mut state.video_gamma);
                state.hdr = detect_hdr(
                    &state.video_primaries,
                    &state.video_gamma,
                    &state.video_colormatrix,
                );
            }
            ("video-params/colormatrix", PropertyData::Str(v)) => {
                (*v).clone_into(&mut state.video_colormatrix);
                state.hdr = detect_hdr(
                    &state.video_primaries,
                    &state.video_gamma,
                    &state.video_colormatrix,
                );
            }
            ("idle-active", PropertyData::Flag(true)) => {
                *state = PlayerState {
                    volume: state.volume,
                    muted: state.muted,
                    speed: state.speed,
                    ..PlayerState::default()
                };
            }
            _ => {}
        },
        _ => {}
    }
}

/// Turns an mpv event into a player event, ignoring the rest.
fn map_event(event: &Event<'_>) -> Option<PlayerEvent> {
    match event {
        Event::PlaybackRestart => Some(PlayerEvent::Started),
        Event::PropertyChange { name, change, .. } => match (*name, change) {
            ("time-pos", PropertyData::Double(secs)) => Some(PlayerEvent::Position { secs: *secs }),
            ("duration", PropertyData::Double(secs)) => Some(PlayerEvent::Duration { secs: *secs }),
            ("paused-for-cache", PropertyData::Flag(stalled)) => {
                Some(PlayerEvent::Buffering { stalled: *stalled })
            }
            ("eof-reached", PropertyData::Flag(true)) => Some(PlayerEvent::Finished),
            ("idle-active", PropertyData::Flag(true)) => Some(PlayerEvent::Closed),
            ("track-list", PropertyData::Str(json)) => {
                Some(PlayerEvent::Tracks(parse_tracks(json)))
            }
            ("chapter-list", PropertyData::Str(json)) => {
                Some(PlayerEvent::Chapters(parse_chapters(json)))
            }
            ("sub-delay", PropertyData::Double(secs)) => Some(PlayerEvent::SubtitleDelay(*secs)),
            ("audio-delay", PropertyData::Double(secs)) => Some(PlayerEvent::AudioDelay(*secs)),
            ("audio-device-list", PropertyData::Str(_)) => Some(PlayerEvent::OutputsChanged),
            ("speed", PropertyData::Double(speed)) => Some(PlayerEvent::Speed(*speed)),
            _ => None,
        },
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change<'a>(name: &'a str, change: PropertyData<'a>) -> Event<'a> {
        Event::PropertyChange {
            name,
            change,
            reply_userdata: 0,
        }
    }

    #[test]
    fn a_track_switch_never_stops_the_video_and_a_real_wait_still_does() {
        let caught_up = |secs, cached_secs, position| {
            let state = PlayerState {
                cached_secs,
                position,
                duration: 100.0,
                ..PlayerState::default()
            };
            may_pause_again(Duration::from_secs(secs), &state)
        };
        assert!(!caught_up(0, 30.0, 10.0), "mpv hasn't begun reading again");
        assert!(!caught_up(2, 0.3, 10.0), "still reading again");
        assert!(caught_up(2, 5.0, 10.0));
        assert!(caught_up(2, 3.0, 97.0), "nothing more to load");
        assert!(caught_up(20, 0.0, 10.0), "a real wait after all");
    }

    #[test]
    fn a_file_is_shown_once_its_first_picture_is_ready() {
        let mut state = PlayerState::default();
        apply_state_event(&mut state, &Event::StartFile);
        assert!(state.opened_at.is_some() && !state.shown);
        apply_state_event(&mut state, &Event::PlaybackRestart);
        assert!(state.shown);
        apply_state_event(&mut state, &Event::StartFile);
        assert!(!state.shown, "the next file starts over");
    }

    #[test]
    fn updates_live_player_state_without_blocking() {
        let mut state = PlayerState::default();
        apply_state_event(&mut state, &change("pause", PropertyData::Flag(true)));
        apply_state_event(&mut state, &change("volume", PropertyData::Double(72.0)));
        apply_state_event(&mut state, &change("mute", PropertyData::Flag(true)));
        apply_state_event(&mut state, &change("speed", PropertyData::Double(1.5)));
        apply_state_event(&mut state, &change("time-pos", PropertyData::Double(42.0)));
        apply_state_event(&mut state, &change("sid", PropertyData::Str("2")));
        assert!(state.paused);
        assert!((state.volume - 72.0).abs() < f64::EPSILON);
        assert!(state.muted);
        assert!((state.speed - 1.5).abs() < f64::EPSILON);
        assert!(state.position_known);
        assert_eq!(state.sid, Some(2));

        apply_state_event(&mut state, &change("idle-active", PropertyData::Flag(true)));
        assert!(!state.position_known);
        assert_eq!(state.sid, None);
        // User mixer preferences survive idle reset.
        assert!((state.volume - 72.0).abs() < f64::EPSILON);
        assert!(state.muted);
        assert!((state.speed - 1.5).abs() < f64::EPSILON);
    }

    #[test]
    fn maps_properties() {
        assert_eq!(
            map_event(&change("time-pos", PropertyData::Double(12.5))),
            Some(PlayerEvent::Position { secs: 12.5 })
        );
        assert_eq!(
            map_event(&change("duration", PropertyData::Double(1500.0))),
            Some(PlayerEvent::Duration { secs: 1500.0 })
        );
        assert_eq!(
            map_event(&change("paused-for-cache", PropertyData::Flag(true))),
            Some(PlayerEvent::Buffering { stalled: true })
        );
        assert_eq!(map_event(&change("time-pos", PropertyData::None)), None);
        assert_eq!(
            map_event(&change("sub-delay", PropertyData::Double(-0.5))),
            Some(PlayerEvent::SubtitleDelay(-0.5))
        );
        assert_eq!(
            map_event(&change("audio-delay", PropertyData::Double(0.2))),
            Some(PlayerEvent::AudioDelay(0.2))
        );
        assert_eq!(
            map_event(&change("speed", PropertyData::Double(1.25))),
            Some(PlayerEvent::Speed(1.25))
        );
    }

    #[test]
    fn end_of_file_and_idle() {
        assert_eq!(
            map_event(&change("eof-reached", PropertyData::Flag(true))),
            Some(PlayerEvent::Finished)
        );
        assert_eq!(
            map_event(&change("eof-reached", PropertyData::Flag(false))),
            None
        );
        assert_eq!(
            map_event(&change("idle-active", PropertyData::Flag(true))),
            Some(PlayerEvent::Closed)
        );
        assert_eq!(
            map_event(&Event::EndFile(libmpv2::mpv_end_file_reason::Eof)),
            None
        );
        assert_eq!(
            map_event(&Event::PlaybackRestart),
            Some(PlayerEvent::Started)
        );
    }

    fn track(id: i64, kind: TrackKind, lang: &str, title: &str, selected: bool) -> Track {
        Track {
            id,
            kind,
            lang: lang.to_owned(),
            title: title.to_owned(),
            codec: if kind == TrackKind::Audio {
                "aac"
            } else {
                "ass"
            }
            .to_owned(),
            forced: false,
            external: false,
            external_filename: None,
            selected,
            secondary: false,
        }
    }

    /// A dual-audio anime episode: Japanese is mpv's pick, English the alternative;
    /// full subtitles and Signs & Songs.
    fn anime(audio: i64, sub: Option<i64>) -> Vec<Track> {
        vec![
            track(1, TrackKind::Video, "", "", true),
            track(1, TrackKind::Audio, "jpn", "", audio == 1),
            track(2, TrackKind::Audio, "eng", "", audio == 2),
            track(
                1,
                TrackKind::Subtitle,
                "eng",
                "Full Subtitles",
                sub == Some(1),
            ),
            track(
                2,
                TrackKind::Subtitle,
                "eng",
                "Signs & Songs",
                sub == Some(2),
            ),
        ]
    }

    #[test]
    fn reads_the_track_list() {
        let json = r#"[{"id":1,"type":"video","codec":"h264","selected":true},
            {"id":1,"type":"audio","lang":"jpn","codec":"aac","selected":true,"default":true},
            {"id":2,"type":"sub","lang":"eng","title":"Signs","codec":"ass","forced":true,"external":false,"selected":false}]"#;
        let tracks = parse_tracks(json);
        assert_eq!(tracks.len(), 3);
        assert_eq!(tracks[1].kind, TrackKind::Audio);
        assert!(tracks[1].selected);
        assert_eq!(tracks[2].title, "Signs");
        assert!(tracks[2].forced);
        assert_eq!(parse_tracks("not json"), Vec::new());
        assert_eq!(
            map_event(&change("track-list", PropertyData::Str("[]"))),
            Some(PlayerEvent::Tracks(Vec::new()))
        );
    }

    #[test]
    fn remembers_only_what_the_viewer_switched() {
        let mut memory = TrackMemory::default();
        // A new file: mpv's own pick is not learned.
        assert!(!memory.learn(&[], &[]));
        assert!(!memory.learn(&anime(1, Some(1)), &anime(1, Some(1))));
        assert!(memory.is_empty());
        // Switching to English audio remembers only the audio.
        assert!(memory.learn(&anime(1, Some(1)), &anime(2, Some(1))));
        assert_eq!(memory.audio.as_ref().map(|a| a.lang.as_str()), Some("eng"));
        assert_eq!(memory.subtitle, None);
        // Then Signs & Songs.
        assert!(memory.learn(&anime(2, Some(1)), &anime(2, Some(2))));
        assert!(matches!(
            &memory.subtitle,
            Some(SubtitleChoice::Track(sub)) if sub.title == "Signs & Songs"
        ));
        // And off.
        assert!(memory.learn(&anime(2, Some(2)), &anime(2, None)));
        assert_eq!(memory.subtitle, Some(SubtitleChoice::Off));
    }

    #[test]
    fn picks_the_remembered_tracks_in_the_next_episode() {
        let mut memory = TrackMemory::default();
        memory.learn(&anime(1, Some(1)), &anime(2, Some(1)));
        memory.learn(&anime(2, Some(1)), &anime(2, Some(2)));
        // The next episode lists its tracks in another order, with other ids.
        let mut next = anime(1, Some(1));
        next.swap(3, 4);
        next[3].id = 7;
        assert_eq!(
            memory.selection(&next),
            Selection {
                audio: Some(2),
                subtitle: Some(SubtitleSwitch::To(7)),
                second: None,
            }
        );
        // Nothing to switch when mpv already picked them.
        assert_eq!(memory.selection(&anime(2, Some(2))), Selection::default());
        // Once applied, mpv's report of the switch teaches nothing new.
        let mut applied = next.clone();
        memory.selection(&next).apply_to(&mut applied);
        let before = memory.clone();
        assert!(!memory.learn(&applied, &applied));
        assert_eq!(memory, before);
        // Off is applied as off.
        memory.subtitle = Some(SubtitleChoice::Off);
        assert_eq!(
            memory.selection(&anime(2, Some(1))).subtitle,
            Some(SubtitleSwitch::Off)
        );
        assert_eq!(memory.selection(&anime(2, None)).subtitle, None);
    }

    /// `anime` with Japanese subtitles added and `second` showing at the top.
    fn with_second(audio: i64, sub: Option<i64>, second: Option<i64>) -> Vec<Track> {
        let mut tracks = anime(audio, sub);
        tracks.push(track(3, TrackKind::Subtitle, "jpn", "", sub == Some(3)));
        for t in tracks.iter_mut().filter(|t| t.kind == TrackKind::Subtitle) {
            t.secondary = Some(t.id) == second;
        }
        tracks
    }

    #[test]
    fn reads_the_second_subtitle_apart_from_the_first() {
        let json = r#"[{"id":1,"type":"sub","lang":"eng","selected":true,"main-selection":0},
            {"id":2,"type":"sub","lang":"jpn","selected":true,"main-selection":1},
            {"id":3,"type":"sub","lang":"spa","selected":false}]"#;
        let tracks = parse_tracks(json);
        assert!(tracks[0].selected && !tracks[0].secondary);
        assert!(!tracks[1].selected && tracks[1].secondary);
        assert!(!tracks[2].selected && !tracks[2].secondary);
    }

    #[test]
    fn remembers_and_restores_the_second_subtitle() {
        let mut memory = TrackMemory::default();
        assert!(memory.learn(
            &with_second(1, Some(1), None),
            &with_second(1, Some(1), Some(3))
        ));
        assert_eq!(memory.subtitle, None);
        assert!(matches!(
            &memory.second,
            Some(SubtitleChoice::Track(sub)) if sub.lang == "jpn"
        ));
        // The next episode shows it again, leaving the rest alone.
        let next = memory.selection(&with_second(1, Some(1), None));
        assert_eq!(next.second, Some(SubtitleSwitch::To(3)));
        assert_eq!(next.subtitle, None);
        // Already showing: nothing to do.
        assert_eq!(
            memory.selection(&with_second(1, Some(1), Some(3))).second,
            None
        );
        // Never the same track as the main subtitle.
        assert_eq!(
            memory.selection(&with_second(1, Some(3), None)).second,
            None
        );
        // Turned off, and remembered as off.
        assert!(memory.learn(
            &with_second(1, Some(1), Some(3)),
            &with_second(1, Some(1), None)
        ));
        assert_eq!(memory.second, Some(SubtitleChoice::Off));
        assert_eq!(
            memory.selection(&with_second(1, Some(1), Some(2))).second,
            Some(SubtitleSwitch::Off)
        );
    }

    #[test]
    fn matches_languages_loosely_and_prefers_the_same_kind_of_track() {
        assert!(same_language("en", "eng"));
        assert!(same_language("en-US", "ENG"));
        assert!(same_language("fre", "fra"));
        assert!(!same_language("en", "ja"));
        let want = TrackSignature {
            lang: "eng".into(),
            title: String::new(),
            codec: "ass".into(),
            forced: true,
        };
        let mut tracks = vec![
            track(1, TrackKind::Subtitle, "en", "Full", false),
            track(2, TrackKind::Subtitle, "en", "Forced", false),
            track(3, TrackKind::Subtitle, "es", "", false),
        ];
        tracks[1].forced = true;
        assert_eq!(best_match(&tracks, TrackKind::Subtitle, &want), Some(2));
        // No English at all: leave it to the language preferences.
        tracks.retain(|t| t.lang == "es");
        assert_eq!(best_match(&tracks, TrackKind::Subtitle, &want), None);
    }

    #[test]
    fn external_tracks_without_a_language_are_not_remembered() {
        let mut external = track(5, TrackKind::Subtitle, "", "Show.S01E02.srt", true);
        external.external = true;
        assert_eq!(TrackSignature::of(&external), None);
        external.lang = "en".into();
        assert_eq!(
            TrackSignature::of(&external).map(|s| s.title),
            Some(String::new())
        );
    }

    fn chapters(list: &[(f64, &str)]) -> Vec<Chapter> {
        list.iter()
            .map(|&(start, title)| Chapter {
                start,
                title: title.to_owned(),
            })
            .collect()
    }

    #[test]
    fn reads_the_chapter_list() {
        let json = r#"[{"title":"Intro","time":0.0},{"title":"Part A","time":90.5}]"#;
        assert_eq!(
            parse_chapters(json),
            chapters(&[(0.0, "Intro"), (90.5, "Part A")])
        );
        assert_eq!(
            map_event(&change("chapter-list", PropertyData::Str("[]"))),
            Some(PlayerEvent::Chapters(Vec::new()))
        );
    }

    #[test]
    fn finds_anime_openings_and_endings() {
        let list = chapters(&[
            (0.0, "Prologue"),
            (95.0, "OP"),
            (185.0, "Part A"),
            (700.0, "Part B"),
            (1290.0, "ED"),
            (1380.0, "Preview"),
        ]);
        assert_eq!(
            marks(&list, 1420.0),
            Marks {
                intro: Some((95.0, 185.0)),
                credits: Some(1290.0),
                recap: None,
            }
        );
    }

    #[test]
    fn finds_western_intros_and_credits() {
        let list = chapters(&[
            (0.0, "Recap"),
            (40.0, "Opening Credits"),
            (100.0, "Episode"),
            (2500.0, "End Credits"),
        ]);
        assert_eq!(
            marks(&list, 2600.0),
            Marks {
                intro: Some((40.0, 100.0)),
                credits: Some(2500.0),
                recap: Some((0.0, 40.0)),
            }
        );
    }

    #[test]
    fn falls_back_to_the_viewers_own_intro_marker() {
        let none = Marks::default();
        assert_eq!(
            none.with_marker(Some((30.0, 110.0)), 1400.0).intro,
            Some((30.0, 110.0))
        );
        // Chapters win.
        let chaptered = Marks {
            intro: Some((5.0, 60.0)),
            ..Marks::default()
        };
        assert_eq!(
            chaptered.with_marker(Some((30.0, 110.0)), 1400.0).intro,
            Some((5.0, 60.0))
        );
        // A marker that doesn't fit this file.
        assert_eq!(none.with_marker(Some((30.0, 110.0)), 100.0).intro, None);
        assert_eq!(none.with_marker(Some((50.0, 20.0)), 1400.0).intro, None);
    }

    #[test]
    fn ignores_chapters_that_say_nothing_or_sit_in_the_wrong_place() {
        let numbered = chapters(&[(0.0, "Chapter 1"), (600.0, "Chapter 2")]);
        assert_eq!(marks(&numbered, 1200.0), Marks::default());
        // An "intro" that runs 20 minutes is the episode, and one that is the last
        // chapter has no end.
        let long = chapters(&[(0.0, "Intro"), (1200.0, "Credits")]);
        assert_eq!(marks(&long, 1300.0).intro, None);
        assert_eq!(marks(&long, 1300.0).credits, Some(1200.0));
        // Credits in the first half are opening credits, not the end.
        let early = chapters(&[(0.0, "Cold open"), (60.0, "Credits"), (120.0, "Story")]);
        assert_eq!(marks(&early, 2400.0).credits, None);
    }

    #[test]
    fn subtitle_styles_become_mpv_properties() {
        let props = |style| {
            subtitle_properties(&style)
                .into_iter()
                .collect::<std::collections::HashMap<_, _>>()
        };
        let plain = props(SubtitleStyle::default());
        assert_eq!(plain["sub-scale"], "1.00");
        assert_eq!(plain["sub-pos"], "100");
        assert_eq!(plain["sub-ass-override"], "force");
        assert_eq!(plain["sub-border-style"], "outline-and-shadow");
        assert_eq!(plain["sub-color"], "#FFFFFF");
        assert_eq!(plain["sub-outline-size"], "2.2");
        let styled = props(SubtitleStyle {
            size: 135,
            position: 20,
            background: 60,
            native_ass: true,
            color: 0x00FF_EB3B,
            outline: 35,
            outline_color: 0x0000_2B5C,
        });
        assert_eq!(styled["sub-color"], "#FFEB3B");
        assert_eq!(styled["sub-outline-size"], "3.5");
        assert_eq!(styled["sub-outline-color"], "#E6002B5C");
        assert_eq!(styled["sub-scale"], "1.35");
        assert_eq!(styled["sub-pos"], "50", "never off the top half");
        assert_eq!(styled["sub-ass-override"], "scale");
        assert_eq!(styled["sub-border-style"], "background-box");
        assert_eq!(styled["sub-back-color"], "#99000000");
        assert_eq!(
            props(SubtitleStyle {
                size: 10,
                ..SubtitleStyle::default()
            })["sub-scale"],
            "0.50"
        );
    }

    #[test]
    fn detects_hdr_and_dolby_vision_formats() {
        assert_eq!(detect_hdr("bt.709", "bt.1886", "bt.709"), HdrKind::None);
        assert_eq!(detect_hdr("bt.2020", "pq", "bt.2020-ncl"), HdrKind::Hdr10);
        assert_eq!(detect_hdr("bt.2020", "hlg", "bt.2020-ncl"), HdrKind::Hlg);
        assert_eq!(
            detect_hdr("bt.2020", "pq", "dolbyvision"),
            HdrKind::DolbyVision
        );
        assert_eq!(HdrKind::DolbyVision.badge(), Some("DV"));
        assert_eq!(HdrKind::Hdr10.badge(), Some("HDR"));
        assert_eq!(HdrKind::Hlg.badge(), Some("HLG"));
        assert_eq!(HdrKind::None.badge(), None);
    }

    #[test]
    fn shader_presets_load_the_bundled_files() {
        assert_eq!(ShaderPreset::Off.files().len(), 0);
        assert_eq!(ShaderPreset::Sharp.files()[0].0, "FSR.glsl");
        assert_eq!(ShaderPreset::Light.files()[0].0, "CAS-scaled.glsl");
        assert_eq!(ShaderPreset::Anime.files().len(), 6);
        for preset in ShaderPreset::ALL {
            for (name, source) in preset.files() {
                assert!(source.contains("//!HOOK"), "{name} is an mpv hook");
                assert!(
                    source.contains("Permission is hereby granted")
                        || source.contains("released into the public domain"),
                    "{name} keeps its MIT or Unlicense notice"
                );
            }
        }
    }

    #[test]
    fn video_settings_round_trip_and_default_when_missing() {
        let settings = crate::library::Settings {
            shader_preset: ShaderPreset::Anime,
            smooth_motion: true,
            smooth_motion_interpolation: true,
            ..Default::default()
        };
        let json = serde_json::to_string(&settings).unwrap_or_default();
        let back: crate::library::Settings = serde_json::from_str(&json).unwrap_or_default();
        assert_eq!(back.shader_preset, ShaderPreset::Anime);
        assert!(back.smooth_motion && back.smooth_motion_interpolation);
        let old: crate::library::Settings = serde_json::from_str("{}").unwrap_or_default();
        assert_eq!(old.shader_preset, ShaderPreset::Off);
        assert!(!old.smooth_motion);
    }

    #[test]
    fn joins_shader_paths_with_platform_separator() {
        let joined = shader_list_arg(&[
            std::path::PathBuf::from("/tmp/FSR.glsl"),
            std::path::PathBuf::from("/tmp/CAS-scaled.glsl"),
        ]);
        if cfg!(windows) {
            assert_eq!(joined, "/tmp/FSR.glsl;/tmp/CAS-scaled.glsl");
        } else {
            assert_eq!(joined, "/tmp/FSR.glsl:/tmp/CAS-scaled.glsl");
        }
    }
}
