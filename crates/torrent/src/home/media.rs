//! The library as devices see it, and how a file becomes something a phone
//! browser plays.
//!
//! Phone browsers can't open MKV (iPhone), often can't decode HEVC (most
//! Android phones), never 10-bit H.264, and never AC3, E-AC3 or DTS sound. So
//! every video goes out as HLS, which both play: ffmpeg copies the picture
//! when the device says it can decode it, converts it to 8-bit H.264 when it
//! can't (with the Mac's hardware encoder when there is one), and always
//! turns the sound into stereo AAC. Text subtitles come out alongside as
//! `WebVTT`.

use std::path::Path;

use serde::{Deserialize, Serialize};

/// One video a device can play.
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct MediaItem {
    /// Stable, URL-safe id (see [`item_key`]).
    pub key: String,
    /// The title it belongs to.
    pub title_id: String,
    /// The title's name.
    pub title: String,
    /// The episode's label ("S01E04 · Name"), or empty for a film.
    pub episode: String,
    /// Season number, when the label has one.
    pub season: Option<u32>,
    /// Episode number, when the label has one.
    pub number: Option<u32>,
    /// Poster image URL, if known.
    pub poster: Option<String>,
    /// Wide background image URL, if known.
    pub backdrop: Option<String>,
    /// What it's about, if known.
    pub overview: Option<String>,
    /// Release year, if known.
    pub year: Option<u32>,
    /// The video's key within its title, for progress.
    #[serde(skip)]
    pub video_key: String,
    /// The torrent and file it comes from, when it is a torrent's.
    #[serde(skip)]
    pub download: Option<(String, usize)>,
    /// What ffmpeg reads: a local stream URL or a file path.
    #[serde(skip)]
    pub source: String,
    /// Subtitle files that came with it: their names, and where to read them.
    #[serde(skip)]
    pub subtitle_files: Vec<(String, String)>,
}

impl MediaItem {
    /// The name its subtitles are kept under: the same as in the computer's
    /// own player, so what was found on one is there on the other.
    #[must_use]
    pub fn token(&self) -> String {
        self.download.as_ref().map_or_else(
            || format!("{}#{}", self.title_id, self.video_key),
            |(download, file)| format!("{download}#{file}"),
        )
    }

    /// "Title · S01E04 · Name", or the title alone for a film.
    #[must_use]
    pub fn label(&self) -> String {
        if self.episode.is_empty() {
            self.title.clone()
        } else {
            format!("{} · {}", self.title, self.episode)
        }
    }
}

/// Where someone is in a video, as devices see it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
pub struct ItemProgress {
    /// Where they stopped, in seconds.
    pub position_secs: f64,
    /// Length in seconds, when known.
    pub duration_secs: f64,
    /// Watched to the end.
    pub watched: bool,
    /// When it was last watched (Unix seconds).
    pub last_watched_at: u64,
}

/// A short URL-safe id for `part` of `source`: FNV-1a in hex, so it never
/// carries characters a URL would need to escape.
#[must_use]
pub fn item_key(source: &str, part: usize) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in source.bytes().chain(*b":").chain(part.to_string().bytes()) {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// Whether `key` looks like an [`item_key`] (16 hex digits), so it can go
/// into an address as it is.
#[must_use]
pub fn is_key(key: &str) -> bool {
    key.len() == 16 && key.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Season and episode numbers from a label such as "S02E07 · Name".
#[must_use]
pub fn season_episode(label: &str) -> Option<(u32, u32)> {
    let bytes = label.as_bytes();
    for start in 0..bytes.len() {
        if !bytes[start].eq_ignore_ascii_case(&b's') {
            continue;
        }
        let digits = |from: usize| {
            let end = bytes[from..]
                .iter()
                .position(|b| !b.is_ascii_digit())
                .map_or(bytes.len(), |n| from + n);
            (end > from).then(|| (label[from..end].parse::<u32>().ok(), end))
        };
        let Some((Some(season), after)) = digits(start + 1) else {
            continue;
        };
        if after < bytes.len()
            && bytes[after].eq_ignore_ascii_case(&b'e')
            && let Some((Some(episode), _)) = digits(after + 1)
        {
            return Some((season, episode));
        }
    }
    None
}

/// By title, then season and episode.
pub fn sort_items(items: &mut [MediaItem]) {
    items.sort_by(|a, b| {
        a.title
            .to_lowercase()
            .cmp(&b.title.to_lowercase())
            .then_with(|| a.title_id.cmp(&b.title_id))
            .then_with(|| a.season.cmp(&b.season))
            .then_with(|| a.number.cmp(&b.number))
            .then_with(|| a.episode.cmp(&b.episode))
    });
}

/// What a device says it can play, sent when it starts a video.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Caps {
    /// Decodes 8-bit HEVC.
    pub hevc: bool,
    /// Decodes 10-bit HEVC.
    pub hevc10: bool,
    /// Asked for a smaller picture to save data or weak Wi-Fi.
    pub saver: bool,
}

/// A sound or subtitle track.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Track {
    /// Its number among tracks of its kind (`0:a:N`, `0:s:N`).
    pub index: usize,
    /// "English", "eng" or "", as the file says.
    pub language: String,
    /// Its own name, if the file gives one.
    pub title: String,
    /// The file marks it as the default.
    pub default: bool,
    /// What a menu shows for it (see [`Track::describe`]).
    pub label: String,
    /// Its codec.
    #[serde(skip)]
    pub codec: String,
}

impl Track {
    /// What a menu shows for it: language and name, as far as known.
    #[must_use]
    pub fn describe(&self) -> String {
        let language = language_name(&self.language);
        match (language.is_empty(), self.title.trim().is_empty()) {
            (false, false) if !self.title.to_lowercase().contains(&language.to_lowercase()) => {
                format!("{language} · {}", self.title.trim())
            }
            (false, _) => language,
            (true, false) => self.title.trim().to_owned(),
            (true, true) => format!("Track {}", self.index + 1),
        }
    }
}

/// A readable name for an ISO 639 code; anything else comes back as given.
#[must_use]
pub fn language_name(code: &str) -> String {
    let code = code.trim();
    if code.eq_ignore_ascii_case("und") {
        return String::new();
    }
    crate::player::language_title(code).unwrap_or_else(|| code.to_ascii_lowercase())
}

/// What ffprobe found.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Probe {
    /// The first video stream's codec (`h264`, `hevc`…).
    pub video_codec: String,
    /// Its pixel format; 10-bit ones contain "10".
    pub pix_fmt: String,
    /// Its height in pixels.
    pub height: u32,
    /// The video's length, in seconds.
    pub duration_secs: f64,
    /// Sound tracks.
    pub audio: Vec<Track>,
    /// Subtitle tracks that are text (pictures can't become `WebVTT`).
    pub subtitles: Vec<Track>,
}

impl Probe {
    /// The sound track to play: the default one, else the first.
    #[must_use]
    pub fn default_audio(&self) -> usize {
        self.audio.iter().find(|t| t.default).map_or(0, |t| t.index)
    }
}

/// What ffmpeg does with the picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoPlan {
    /// Copy it as it is; `hvc1` tags HEVC so iPhones accept it.
    Copy {
        /// Tag it `hvc1`.
        hvc1: bool,
    },
    /// Convert to 8-bit H.264 no taller than this.
    Encode {
        /// Most lines of picture.
        max_height: u32,
    },
}

/// Lines of picture when converting normally, and to save data.
const FULL_HEIGHT: u32 = 1080;
const SAVER_HEIGHT: u32 = 720;

/// The plan for `probe`'s picture on a device that can do `caps`.
#[must_use]
pub fn video_plan(probe: &Probe, caps: Caps) -> VideoPlan {
    let ten_bit = probe.pix_fmt.contains("10") || probe.pix_fmt.contains("12");
    let codec = probe.video_codec.trim().to_ascii_lowercase();
    if caps.saver && probe.height > SAVER_HEIGHT {
        return VideoPlan::Encode {
            max_height: SAVER_HEIGHT,
        };
    }
    match codec.as_str() {
        "h264" if !ten_bit => VideoPlan::Copy { hvc1: false },
        "hevc" if (ten_bit && caps.hevc10) || (!ten_bit && caps.hevc) => {
            VideoPlan::Copy { hvc1: true }
        }
        _ => VideoPlan::Encode {
            max_height: FULL_HEIGHT,
        },
    }
}

/// Which H.264 encoder converts pictures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoder {
    /// The Mac's hardware encoder: fast and cool.
    VideoToolbox,
    /// Windows' own encoder (Media Foundation), in the LGPL ffmpeg Sajilo
    /// ships there, which has no x264.
    MediaFoundation,
    /// The software encoder, in an ffmpeg the viewer installed.
    X264,
}

impl Encoder {
    /// The best encoder in `ffmpeg -encoders` output: hardware first, then
    /// x264, then Windows' own. x264 when the list says nothing useful.
    #[must_use]
    pub fn pick(encoders: &str, macos: bool) -> Self {
        let has = |name: &str| encoders.split_whitespace().any(|word| word == name);
        if macos && has("h264_videotoolbox") {
            Self::VideoToolbox
        } else if has("libx264") {
            Self::X264
        } else if has("h264_mf") {
            Self::MediaFoundation
        } else {
            Self::X264
        }
    }
}

/// The `-c:v …` arguments for `encoder`; `saver` asks for a smaller stream.
fn encoder_args(encoder: Encoder, saver: bool) -> Vec<String> {
    match encoder {
        Encoder::VideoToolbox => strings(&[
            "-c:v",
            "h264_videotoolbox",
            "-realtime",
            "1",
            "-allow_sw",
            "1",
            "-profile:v",
            "high",
            "-b:v",
            if saver { "2500k" } else { "6M" },
        ])
        .collect(),
        Encoder::MediaFoundation => strings(&[
            "-c:v",
            "h264_mf",
            "-rate_control",
            "u_vbr",
            "-b:v",
            if saver { "2500k" } else { "6M" },
        ])
        .collect(),
        Encoder::X264 => strings(&[
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-profile:v",
            "high",
            "-crf",
            if saver { "26" } else { "22" },
            "-maxrate",
            if saver { "2500k" } else { "8M" },
            "-bufsize",
            if saver { "5M" } else { "16M" },
        ])
        .collect(),
    }
}

/// Length of each HLS piece, in seconds.
pub const SEGMENT_SECS: u32 = 4;

/// Codecs whose subtitles are text, so they can become `WebVTT`.
const TEXT_SUBTITLES: [&str; 6] = ["subrip", "ass", "ssa", "webvtt", "mov_text", "text"];

/// Subtitle tracks written alongside, at most.
pub const MAX_SUBTITLES: usize = 40;

/// One conversion's choices.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job<'a> {
    /// What ffmpeg reads.
    pub input: &'a str,
    /// The picture plan.
    pub plan: VideoPlan,
    /// The encoder, when converting.
    pub encoder: Encoder,
    /// The sound track (`0:a:N`), if the file has sound.
    pub audio: Option<usize>,
    /// Subtitle tracks (`0:s:N`) to write as `subN.vtt`.
    pub subtitles: &'a [usize],
}

fn strings(items: &[&str]) -> impl Iterator<Item = String> {
    items.iter().map(|s| (*s).to_owned())
}

/// ffmpeg's arguments for `job`, starting `start_secs` in, writing into
/// `out_dir`. The playlist grows as pieces are made (`event`), so a device
/// can start as soon as the first piece is ready.
#[must_use]
pub fn ffmpeg_args(job: &Job<'_>, start_secs: f64, out_dir: &Path) -> Vec<String> {
    let mut args: Vec<String> =
        strings(&["-hide_banner", "-loglevel", "error", "-nostdin"]).collect();
    if start_secs > 0.5 {
        args.extend(["-ss".to_owned(), format!("{start_secs:.3}")]);
    }
    args.extend(["-i".to_owned(), job.input.to_owned()]);
    args.extend(strings(&["-map", "0:v:0"]));
    match job.audio {
        Some(index) => args.extend(["-map".to_owned(), format!("0:a:{index}")]),
        None => args.push("-an".to_owned()),
    }
    args.extend(strings(&["-sn", "-dn", "-max_muxing_queue_size", "2048"]));
    match job.plan {
        VideoPlan::Copy { hvc1 } => {
            args.extend(strings(&["-c:v", "copy"]));
            if hvc1 {
                args.extend(strings(&["-tag:v", "hvc1"]));
            }
        }
        VideoPlan::Encode { max_height } => {
            let saver = max_height <= SAVER_HEIGHT;
            args.extend([
                "-vf".to_owned(),
                format!("scale=-2:'min(ih,{max_height})',format=yuv420p"),
            ]);
            args.extend(encoder_args(job.encoder, saver));
            args.extend([
                "-force_key_frames".to_owned(),
                format!("expr:gte(t,n_forced*{SEGMENT_SECS})"),
            ]);
        }
    }
    if job.audio.is_some() {
        args.extend(strings(&["-c:a", "aac", "-ac", "2", "-b:a", "160k"]));
    }
    args.extend(strings(&["-f", "hls", "-hls_time"]));
    args.push(SEGMENT_SECS.to_string());
    args.extend(strings(&[
        "-hls_list_size",
        "0",
        "-hls_playlist_type",
        "event",
        "-hls_segment_type",
        "fmp4",
        "-hls_flags",
        "independent_segments+temp_file",
        "-hls_segment_filename",
    ]));
    args.push(out_dir.join("seg%05d.m4s").to_string_lossy().into_owned());
    args.push(out_dir.join("index.m3u8").to_string_lossy().into_owned());
    for &index in job.subtitles {
        args.extend(["-map".to_owned(), format!("0:s:{index}")]);
        args.extend(strings(&[
            "-c:s",
            "webvtt",
            // Times stay as they are, counted from where the conversion starts;
            // else the first line's would become 0.
            "-avoid_negative_ts",
            "disabled",
            "-flush_packets",
            "1",
            "-f",
            "webvtt",
        ]));
        args.push(
            out_dir
                .join(format!("sub{index}.vtt"))
                .to_string_lossy()
                .into_owned(),
        );
    }
    args
}

/// ffprobe's arguments to find the picture that a copy from `at` has to start
/// with: the last whole one before it.
#[must_use]
pub fn keyframe_args(input: &str, at: f64) -> Vec<String> {
    let mut args: Vec<String> = strings(&[
        "-v",
        "error",
        "-select_streams",
        "v:0",
        "-show_entries",
        "packet=pts_time:format=start_time",
        "-of",
        "json",
        "-read_intervals",
    ])
    .collect();
    args.push(format!("{at:.3}%+#1"));
    args.push(input.to_owned());
    args
}

/// Where that picture is, in seconds from the video's start, from ffprobe's
/// JSON. `None` when it isn't before `at`.
#[must_use]
pub fn parse_keyframe(text: &str, at: f64) -> Option<f64> {
    #[derive(Deserialize)]
    struct Packet {
        pts_time: String,
    }
    #[derive(Deserialize)]
    struct Start {
        #[serde(default)]
        start_time: String,
    }
    #[derive(Deserialize)]
    struct Found {
        packets: Vec<Packet>,
        format: Option<Start>,
    }
    let found: Found = serde_json::from_str(text).ok()?;
    let pts: f64 = found.packets.first()?.pts_time.trim().parse().ok()?;
    let start = found
        .format
        .and_then(|f| f.start_time.trim().parse::<f64>().ok())
        .unwrap_or(0.0);
    let secs = pts - start;
    (secs >= 0.0 && secs <= at + 0.5).then_some(secs)
}

/// ffprobe's arguments to read the streams and length of `input` as JSON.
#[must_use]
pub fn ffprobe_args(input: &str) -> Vec<String> {
    let mut args: Vec<String> = strings(&[
        "-v",
        "error",
        "-show_entries",
        "stream=codec_type,codec_name,pix_fmt,height:stream_tags=language,title:stream_disposition=default:format=duration",
        "-of",
        "json",
    ])
    .collect();
    args.push(input.to_owned());
    args
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawProbe {
    streams: Vec<RawStream>,
    format: RawFormat,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawStream {
    codec_type: String,
    codec_name: String,
    pix_fmt: String,
    height: u32,
    tags: RawTags,
    disposition: RawDisposition,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawTags {
    language: String,
    title: String,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawDisposition {
    default: u8,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawFormat {
    duration: String,
}

/// Reads ffprobe's JSON. `None` when it isn't JSON or has no video.
#[must_use]
pub fn parse_probe(text: &str) -> Option<Probe> {
    let raw: RawProbe = serde_json::from_str(text).ok()?;
    let mut probe = Probe {
        duration_secs: raw.format.duration.trim().parse().unwrap_or(0.0),
        ..Probe::default()
    };
    let (mut audio, mut subs) = (0, 0);
    for stream in raw.streams {
        let track = |index| {
            let mut track = Track {
                index,
                language: stream.tags.language.clone(),
                title: stream.tags.title.clone(),
                default: stream.disposition.default == 1,
                label: String::new(),
                codec: stream.codec_name.clone(),
            };
            track.label = track.describe();
            track
        };
        match stream.codec_type.as_str() {
            "video"
                if probe.video_codec.is_empty()
                    && stream.codec_name != "mjpeg"
                    && stream.codec_name != "png" =>
            {
                probe.video_codec.clone_from(&stream.codec_name);
                probe.pix_fmt.clone_from(&stream.pix_fmt);
                probe.height = stream.height;
            }
            "audio" => {
                probe.audio.push(track(audio));
                audio += 1;
            }
            "subtitle" => {
                if TEXT_SUBTITLES.contains(&stream.codec_name.as_str()) {
                    probe.subtitles.push(track(subs));
                }
                subs += 1;
            }
            _ => {}
        }
    }
    (!probe.video_codec.is_empty()).then_some(probe)
}

/// A file name is safe to serve from a conversion's folder: only what ffmpeg
/// writes there.
#[must_use]
pub fn is_hls_file(name: &str) -> bool {
    let numbered = |prefix: &str, suffix: &str| {
        name.strip_prefix(prefix)
            .and_then(|rest| rest.strip_suffix(suffix))
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    };
    name == "index.m3u8" || name == "init.mp4" || numbered("seg", ".m4s") || numbered("sub", ".vtt")
}

/// The content type for a conversion file `name` (already checked with
/// [`is_hls_file`]).
#[must_use]
pub fn content_type(name: &str) -> &'static str {
    match name.rsplit('.').next() {
        Some("m3u8") => "application/vnd.apple.mpegurl",
        Some("vtt") => "text/vtt; charset=utf-8",
        Some("mp4" | "m4s") => "video/mp4",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
#[expect(clippy::expect_used, reason = "test fixtures and assertions")]
mod tests {
    use std::path::Path;

    use super::*;

    fn probe(codec: &str, pix_fmt: &str, height: u32) -> Probe {
        Probe {
            video_codec: codec.to_owned(),
            pix_fmt: pix_fmt.to_owned(),
            height,
            ..Probe::default()
        }
    }

    #[test]
    fn keys_are_stable_and_url_safe() {
        let a = item_key("e629d2aa430e4f28895112501920709041d67971", 153);
        assert_eq!(a, item_key("e629d2aa430e4f28895112501920709041d67971", 153));
        assert_ne!(a, item_key("e629d2aa430e4f28895112501920709041d67971", 154));
        assert_eq!(a.len(), 16);
        assert!(is_key(&a));
        assert!(!is_key("../../etc/passwd"));
    }

    #[test]
    fn seasons_and_episodes_come_from_labels() {
        assert_eq!(season_episode("S02E07 · The Dark Defender"), Some((2, 7)));
        assert_eq!(season_episode("Boss s1e10"), Some((1, 10)));
        assert_eq!(season_episode("Special"), None);
        assert_eq!(season_episode("Season 2"), None);
    }

    #[test]
    fn the_picture_is_copied_only_when_the_device_decodes_it() {
        let hevc10 = probe("hevc", "yuv420p10le", 1080);
        let none = Caps::default();
        let iphone = Caps {
            hevc: true,
            hevc10: true,
            saver: false,
        };
        assert_eq!(video_plan(&hevc10, iphone), VideoPlan::Copy { hvc1: true });
        assert_eq!(
            video_plan(&hevc10, none),
            VideoPlan::Encode { max_height: 1080 }
        );
        let main_only = Caps {
            hevc: true,
            ..Caps::default()
        };
        assert_eq!(
            video_plan(&hevc10, main_only),
            VideoPlan::Encode { max_height: 1080 }
        );
        assert_eq!(
            video_plan(&probe("h264", "yuv420p", 1080), none),
            VideoPlan::Copy { hvc1: false }
        );
        assert_eq!(
            video_plan(&probe("h264", "yuv420p10le", 1080), iphone),
            VideoPlan::Encode { max_height: 1080 }
        );
        assert_eq!(
            video_plan(&probe("av1", "yuv420p", 720), iphone),
            VideoPlan::Encode { max_height: 1080 }
        );
        let saver = Caps {
            saver: true,
            ..iphone
        };
        assert_eq!(
            video_plan(&probe("h264", "yuv420p", 1080), saver),
            VideoPlan::Encode { max_height: 720 }
        );
        assert_eq!(
            video_plan(&probe("h264", "yuv420p", 480), saver),
            VideoPlan::Copy { hvc1: false }
        );
    }

    #[test]
    fn ffmpeg_copies_hevc_with_the_iphone_tag_and_converts_sound() {
        let job = Job {
            input: "http://127.0.0.1:1/x.mkv",
            plan: VideoPlan::Copy { hvc1: true },
            encoder: Encoder::X264,
            audio: Some(1),
            subtitles: &[0, 2],
        };
        let args = ffmpeg_args(&job, 90.0, Path::new("/tmp/job"));
        let joined = args.join(" ");
        assert!(joined.contains("-ss 90.000 -i http://127.0.0.1:1/x.mkv"));
        assert!(joined.contains("-map 0:a:1"));
        assert!(joined.contains("-c:v copy -tag:v hvc1"));
        assert!(joined.contains("-c:a aac -ac 2"));
        assert!(joined.contains("-hls_segment_type fmp4"));
        assert!(joined.contains("-map 0:s:2 -c:s webvtt"));
        assert!(args.iter().any(|a| a.ends_with("sub2.vtt")));
        let index = args.iter().position(|a| a.ends_with("index.m3u8"));
        let first_sub = args.iter().position(|a| a == "0:s:0");
        assert!(index < first_sub, "subtitles are their own outputs");
    }

    #[test]
    fn converting_scales_down_and_uses_the_chosen_encoder() {
        let job = Job {
            input: "/v.mkv",
            plan: VideoPlan::Encode { max_height: 720 },
            encoder: Encoder::VideoToolbox,
            audio: None,
            subtitles: &[],
        };
        let joined = ffmpeg_args(&job, 0.0, Path::new("/tmp/j")).join(" ");
        assert!(!joined.contains("-ss"));
        assert!(joined.contains("scale=-2:'min(ih,720)',format=yuv420p"));
        assert!(joined.contains("h264_videotoolbox"));
        assert!(joined.contains("-b:v 2500k"));
        assert!(joined.contains("-an"));
        assert!(!joined.contains("-c:a"));
        assert!(joined.contains("expr:gte(t,n_forced*4)"));
    }

    #[test]
    fn the_encoder_is_hardware_then_x264_then_windows_own() {
        let mac = " V....D h264_videotoolbox    VideoToolbox H.264 Encoder\n V....D libx264 x264";
        assert_eq!(Encoder::pick(mac, true), Encoder::VideoToolbox);
        assert_eq!(Encoder::pick(mac, false), Encoder::X264);
        let lgpl_windows = " V....D h264_mf              H264 via MediaFoundation";
        assert_eq!(Encoder::pick(lgpl_windows, false), Encoder::MediaFoundation);
        let both = " V....D libx264 x264\n V....D h264_mf MF";
        assert_eq!(Encoder::pick(both, false), Encoder::X264);
        assert_eq!(Encoder::pick("", false), Encoder::X264);
        let job = Job {
            input: "/v.mkv",
            plan: VideoPlan::Encode { max_height: 1080 },
            encoder: Encoder::MediaFoundation,
            audio: None,
            subtitles: &[],
        };
        let joined = ffmpeg_args(&job, 0.0, Path::new("/tmp/j")).join(" ");
        assert!(joined.contains("-c:v h264_mf"));
        assert!(joined.contains("-b:v 6M"));
    }

    #[test]
    fn a_copy_starts_at_the_whole_picture_before() {
        let json = r#"{"packets":[{"pts_time":"50.100000"}],"format":{"start_time":"0.100000"}}"#;
        let at = parse_keyframe(json, 57.0).expect("keyframe");
        assert!((at - 50.0).abs() < 1e-6);
        assert_eq!(parse_keyframe(json, 20.0), None, "after what was asked for");
        assert_eq!(parse_keyframe(r#"{"packets":[]}"#, 57.0), None);
        assert!(keyframe_args("/v.mkv", 57.0).contains(&"57.000%+#1".to_owned()));
    }

    #[test]
    fn ffprobe_json_lists_sound_and_text_subtitles() {
        let json = r#"{"streams":[
            {"codec_type":"video","codec_name":"hevc","pix_fmt":"yuv420p10le","height":1080,"disposition":{"default":1}},
            {"codec_type":"audio","codec_name":"eac3","tags":{"language":"eng","title":"Surround 5.1"},"disposition":{"default":0}},
            {"codec_type":"audio","codec_name":"aac","tags":{"language":"jpn"},"disposition":{"default":1}},
            {"codec_type":"subtitle","codec_name":"hdmv_pgs_subtitle","tags":{"language":"eng"}},
            {"codec_type":"subtitle","codec_name":"subrip","tags":{"language":"eng","title":"SDH"}}
        ],"format":{"duration":"3194.25"}}"#;
        let probe = parse_probe(json).expect("probe");
        assert_eq!(probe.video_codec, "hevc");
        assert_eq!(probe.height, 1080);
        assert!((probe.duration_secs - 3194.25).abs() < 1e-9);
        assert_eq!(probe.audio.len(), 2);
        assert_eq!(probe.default_audio(), 1);
        assert_eq!(probe.audio[0].label, "English · Surround 5.1");
        assert_eq!(probe.subtitles.len(), 1);
        assert_eq!(probe.subtitles[0].index, 1, "numbered among all subtitles");
        assert_eq!(probe.subtitles[0].label, "English · SDH");
        assert_eq!(parse_probe("not json"), None);
        assert_eq!(parse_probe(r#"{"streams":[]}"#), None);
    }

    #[test]
    fn only_ffmpegs_own_files_are_served() {
        for ok in ["index.m3u8", "init.mp4", "seg00012.m4s", "sub3.vtt"] {
            assert!(is_hls_file(ok), "{ok}");
        }
        for bad in [
            "../x",
            "ffmpeg.log",
            "seg.m4s",
            "sub.vtt",
            "seg1.m4s.tmp",
            "a/b",
        ] {
            assert!(!is_hls_file(bad), "{bad}");
        }
        assert_eq!(content_type("sub1.vtt"), "text/vtt; charset=utf-8");
        assert_eq!(content_type("seg00001.m4s"), "video/mp4");
    }
}
