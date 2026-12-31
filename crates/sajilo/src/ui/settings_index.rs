//! Every setting, declared once: which tab shows it, whether it sits under
//! that tab's Advanced heading, and the words that find it. The Settings page
//! draws its rows from this table, and Settings search matches against it.

use crate::ui::i18n::t;
use torrent::library::Settings;

/// A Settings tab.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Playback,
    Sources,
    Downloads,
    General,
}

impl Tab {
    /// Tabs in the order they're shown.
    pub const ALL: [Self; 4] = [
        Self::Playback,
        Self::Sources,
        Self::Downloads,
        Self::General,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Playback => "Playback",
            Self::Sources => "Sources",
            Self::Downloads => "Downloads",
            Self::General => "General",
        }
    }
}

/// One setting, or one block of related settings drawn together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Id {
    // Playback.
    Languages,
    Autoplay,
    SkipIntros,
    Spoilers,
    FindSubtitles,
    IntroLookup,
    JumpLength,
    StillWatching,
    WheelVolume,
    AmbientLight,
    FullscreenScreen,
    SubtitleLook,
    LevelLoudness,
    PictureEnhancement,
    Anime4k,
    SmoothMotion,
    PictureFit,
    SubtitleTiming,
    AudioSync,
    Speed,
    // Sources.
    Folders,
    MediaServers,
    Addons,
    LiveTv,
    Debrid,
    Trackers,
    Discord,
    Anime,
    Indexers,
    TorznabServer,
    OpenSubtitlesKey,
    SubdlKey,
    MdblistKey,
    TmdbKey,
    // Downloads.
    SpaceUsed,
    Ahead,
    DeleteWatched,
    DownloadFolder,
    DownloadsAtOnce,
    KeepFree,
    ScheduleSeeding,
    VpnGuard,
    // General.
    Household,
    QualityProfiles,
    Blocklist,
    Language,
    InterfaceSize,
    BigScreen,
    ReduceMotion,
    Notifications,
    Updates,
    BackupSync,
    About,
    LanStreaming,
    LinkedDevices,
    HomeSharing,
    Speech,
}

/// Where a setting is changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// On the Settings page.
    Settings,
    /// Only in the player's menu, at this path. Search still lists it, saying
    /// where to find it.
    Player(&'static str),
}

#[derive(Debug)]
pub struct Entry {
    pub id: Id,
    pub tab: Tab,
    pub title: &'static str,
    pub description: &'static str,
    /// Other words people use for it, and the names of rows inside a block.
    pub synonyms: &'static [&'static str],
    pub advanced: bool,
    pub place: Place,
}

const fn basic(
    id: Id,
    tab: Tab,
    title: &'static str,
    description: &'static str,
    synonyms: &'static [&'static str],
) -> Entry {
    Entry {
        id,
        tab,
        title,
        description,
        synonyms,
        advanced: false,
        place: Place::Settings,
    }
}

const fn advanced(
    id: Id,
    tab: Tab,
    title: &'static str,
    description: &'static str,
    synonyms: &'static [&'static str],
) -> Entry {
    Entry {
        advanced: true,
        ..basic(id, tab, title, description, synonyms)
    }
}

const fn in_player(
    id: Id,
    title: &'static str,
    description: &'static str,
    path: &'static str,
    synonyms: &'static [&'static str],
) -> Entry {
    Entry {
        place: Place::Player(path),
        ..basic(id, Tab::Playback, title, description, synonyms)
    }
}

/// Every setting, in the order each tab shows them.
pub const ENTRIES: &[Entry] = &[
    // Playback.
    basic(
        Id::Languages,
        Tab::Playback,
        "Languages",
        "Subtitles and audio in these languages are chosen first, as codes such as en, es, ne.",
        &[
            "subtitles",
            "subs",
            "captions",
            "cc",
            "audio",
            "dub",
            "language",
            "track",
        ],
    ),
    basic(
        Id::Autoplay,
        Tab::Playback,
        "Play next episode",
        "When an episode ends, or counting down from the credits. Click the video to stay.",
        &[
            "autoplay",
            "auto play",
            "binge",
            "countdown",
            "next up",
            "continuous",
        ],
    ),
    basic(
        Id::SkipIntros,
        Tab::Playback,
        "Skip intros",
        "Over intros and recaps: play them, show a Skip button, or jump past them on their own.",
        &[
            "intro",
            "recap",
            "credits",
            "opening",
            "auto skip",
            "skip button",
        ],
    ),
    basic(
        Id::Spoilers,
        Tab::Playback,
        "Hide spoilers",
        "For episodes you haven't watched: dim their pictures and hide their synopses, and optionally their titles.",
        &[
            "spoiler shield",
            "thumbnails",
            "stills",
            "synopsis",
            "episode titles",
        ],
    ),
    advanced(
        Id::FindSubtitles,
        Tab::Playback,
        "Find missing subtitles",
        "When a video has none in your languages, load the best match from OpenSubtitles (with a key) or a subtitles add-on.",
        &[
            "subtitles",
            "subs",
            "captions",
            "cc",
            "download subtitles",
            "opensubtitles",
        ],
    ),
    advanced(
        Id::IntroLookup,
        Tab::Playback,
        "Look up intros online",
        "Find intro, recap and credits times on IntroDB, a free community database, for files that don't mark them. Sends the episode's IMDb id.",
        &["introdb", "intro", "skip", "privacy"],
    ),
    advanced(
        Id::JumpLength,
        Tab::Playback,
        "Jump length",
        "How far J, L and the round arrow buttons move. The arrow keys always move 5 seconds.",
        &["seek", "skip forward", "rewind", "seconds"],
    ),
    advanced(
        Id::StillWatching,
        Tab::Playback,
        "Ask \"Still watching?\"",
        "After this many episodes play on their own with nobody touching anything. 0 never asks.",
        &["still there", "are you still watching", "idle", "sleep"],
    ),
    advanced(
        Id::WheelVolume,
        Tab::Playback,
        "Scroll for volume",
        "Scroll over the video to turn the volume up or down.",
        &["mouse wheel", "trackpad", "volume"],
    ),
    advanced(
        Id::AmbientLight,
        Tab::Playback,
        "Ambient light",
        "The black bars around a video glow softly with its colours.",
        &["ambient", "ambilight", "glow", "black bars", "letterbox"],
    ),
    advanced(
        Id::FullscreenScreen,
        Tab::Playback,
        "Full screen on",
        "With more than one screen: the one the window is on, or the main one.",
        &["fullscreen", "monitor", "display", "screen"],
    ),
    advanced(
        Id::SubtitleLook,
        Tab::Playback,
        "Subtitle look",
        "Size, position, backdrop, colour and outline for every title. A title can have its own from the player's subtitle menu.",
        &[
            "subtitle style",
            "font",
            "size",
            "colour",
            "color",
            "outline",
            "backdrop",
            "position",
        ],
    ),
    in_player(
        Id::LevelLoudness,
        "Level loudness",
        "Even out quiet dialogue and loud scenes.",
        "Player menu → Audio & subtitles → Audio",
        &[
            "volume",
            "dialogue",
            "night mode",
            "normalize",
            "compressor",
            "sound",
        ],
    ),
    in_player(
        Id::PictureEnhancement,
        "Picture enhancement",
        "Sharp upscales with AMD FSR, Light sharpens with less GPU, Anime uses Anime4K for drawn shows.",
        "Player menu → Picture",
        &["shader", "upscale", "fsr", "sharpen", "quality", "video"],
    ),
    advanced(
        Id::Anime4k,
        Tab::Playback,
        "Anime4K for anime",
        "Use the Anime picture preset for anime when Picture enhancement is Off. Needs a recent GPU.",
        &["anime", "upscale", "shader"],
    ),
    in_player(
        Id::SmoothMotion,
        "Smooth motion",
        "Match the video to your screen's refresh rate so pans don't judder. Blend frames for even smoother motion.",
        "Player menu → Picture",
        &[
            "judder",
            "refresh rate",
            "interpolation",
            "blend frames",
            "frame rate",
            "fps",
        ],
    ),
    in_player(
        Id::PictureFit,
        "Picture fit",
        "Fit, fill or stretch the picture to the screen.",
        "Player menu → Picture",
        &["aspect", "zoom", "crop", "stretch", "fill", "black bars"],
    ),
    in_player(
        Id::SubtitleTiming,
        "Subtitle timing",
        "Move subtitles earlier or later, or sync them to speech.",
        "Player menu → Audio & subtitles → Timing",
        &["subtitle delay", "out of sync", "subs early", "subs late"],
    ),
    in_player(
        Id::AudioSync,
        "Audio sync",
        "Move the sound earlier or later than the picture.",
        "Player menu → Audio & subtitles → Audio",
        &["audio delay", "lip sync", "out of sync"],
    ),
    in_player(
        Id::Speed,
        "Playback speed",
        "Play faster or slower.",
        "Player menu → Speed",
        &["speed", "faster", "slower", "1.5x"],
    ),
    // Sources.
    basic(
        Id::Folders,
        Tab::Sources,
        "Your folders",
        "Folders on this computer or a drive that Sajilo watches for videos.",
        &["local files", "drive", "disk", "library folder", "import"],
    ),
    basic(
        Id::MediaServers,
        Tab::Sources,
        "Media servers and shares",
        "Jellyfin, Emby and WebDAV or network shares.",
        &[
            "jellyfin",
            "emby",
            "webdav",
            "nas",
            "smb",
            "network share",
            "server",
        ],
    ),
    basic(
        Id::Addons,
        Tab::Sources,
        "Add-ons",
        "Stremio add-ons for catalogs, streams and subtitles. Import them from your Stremio account.",
        &[
            "stremio",
            "addon",
            "plugins",
            "catalog",
            "streams",
            "torrentio",
        ],
    ),
    basic(
        Id::LiveTv,
        Tab::Sources,
        "Live TV",
        "The free public channel directory, or your own M3U playlists.",
        &[
            "iptv", "m3u", "m3u8", "channels", "tv", "nsfw", "guide", "epg", "xmltv",
        ],
    ),
    basic(
        Id::Debrid,
        Tab::Sources,
        "Debrid",
        "Real-Debrid, AllDebrid, Premiumize or TorBox accounts, raced against torrents.",
        &[
            "real-debrid",
            "realdebrid",
            "alldebrid",
            "premiumize",
            "torbox",
            "cached",
        ],
    ),
    advanced(
        Id::Trackers,
        Tab::Sources,
        "Watch history sync",
        "Trakt and Simkl: send what you watch and bring your history in.",
        &["trakt", "simkl", "scrobble", "history", "trackers"],
    ),
    advanced(
        Id::Discord,
        Tab::Sources,
        "Show on Discord",
        "Friends see what you're watching on your profile. Never in a private session or a Kids profile.",
        &["discord", "presence", "status", "friends", "watching"],
    ),
    advanced(
        Id::Anime,
        Tab::Sources,
        "Anime lists",
        "AniList and MyAnimeList progress.",
        &["anilist", "myanimelist", "mal", "anime"],
    ),
    advanced(
        Id::Indexers,
        Tab::Sources,
        "Indexers and JSON templates",
        "Torznab and JSON indexers searched for streams, including a Prowlarr import.",
        &["torznab", "prowlarr", "jackett", "json template", "search"],
    ),
    advanced(
        Id::TorznabServer,
        Tab::Sources,
        "Torznab server",
        "Serve Sajilo's sources as a Torznab API for other apps.",
        &["torznab", "api", "port", "sonarr", "radarr"],
    ),
    advanced(
        Id::OpenSubtitlesKey,
        Tab::Sources,
        "OpenSubtitles",
        "Search and download subtitles while watching.",
        &["api key", "subtitles", "subs"],
    ),
    advanced(
        Id::SubdlKey,
        Tab::Sources,
        "SubDL",
        "Optional free SubDL API key (2,000 requests/day) searched alongside OpenSubtitles.",
        &["api key", "subtitles", "subs"],
    ),
    advanced(
        Id::MdblistKey,
        Tab::Sources,
        "MDBList",
        "Aggregated IMDb, Rotten Tomatoes, Metacritic, Letterboxd and Trakt ratings (cached 7 days) plus custom Home lists.",
        &["api key", "ratings", "imdb", "rotten tomatoes", "lists"],
    ),
    advanced(
        Id::TmdbKey,
        Tab::Sources,
        "TMDB",
        "Posters, backdrops, episode names and pictures. Release builds include a key; add your own to use it instead.",
        &["api key", "posters", "metadata", "artwork", "themoviedb"],
    ),
    // Downloads.
    basic(
        Id::SpaceUsed,
        Tab::Downloads,
        "Space limit",
        "What Sajilo keeps on disk, how much is free, and the most it may use.",
        &[
            "storage",
            "disk",
            "usage",
            "cache size",
            "quota",
            "space used",
            "free up space",
        ],
    ),
    basic(
        Id::Ahead,
        Tab::Downloads,
        "Download ahead",
        "Episodes to fetch after the one you're on, or the whole show. Each show can override this from its ⋯ menu.",
        &[
            "prefetch",
            "lookahead",
            "offline",
            "whole show",
            "next episodes",
        ],
    ),
    basic(
        Id::DeleteWatched,
        Tab::Downloads,
        "Clean up watched episodes",
        "Delete an episode's file once you have watched it.",
        &["delete", "remove", "cleanup", "storage"],
    ),
    basic(
        Id::DownloadFolder,
        Tab::Downloads,
        "Download folder",
        "Where downloads are saved. Takes effect after Sajilo restarts.",
        &["save to", "location", "path", "directory"],
    ),
    advanced(
        Id::DownloadsAtOnce,
        Tab::Downloads,
        "Downloads at once",
        "How many downloads run together, first on the Downloads page first. 0 runs them all.",
        &["parallel", "concurrent", "queue"],
    ),
    advanced(
        Id::KeepFree,
        Tab::Downloads,
        "Keep free on disk",
        "Pause background downloads if free disk space would drop below this.",
        &["free space", "disk", "storage"],
    ),
    advanced(
        Id::ScheduleSeeding,
        Tab::Downloads,
        "Schedule and seeding",
        "When background downloads run, metered connections, and how long to share finished files.",
        &[
            "download schedule",
            "night",
            "metered",
            "seeding policy",
            "ratio",
            "upload",
        ],
    ),
    advanced(
        Id::VpnGuard,
        Tab::Downloads,
        "VPN guard",
        "Only download over your VPN, a SOCKS5 proxy, public trackers and an IP leak check. Restart Sajilo after changing the VPN or proxy.",
        &[
            "vpn",
            "proxy",
            "socks5",
            "ip leak",
            "privacy",
            "public trackers",
            "peers",
        ],
    ),
    // General.
    basic(
        Id::Household,
        Tab::General,
        "Household profiles",
        "Separate history, Continue watching and kids' profiles for everyone at home.",
        &["users", "kids", "family", "accounts", "pin"],
    ),
    basic(
        Id::QualityProfiles,
        Tab::Sources,
        "Quality profiles",
        "Which streams win: resolution, file size, seeders, and words to prefer or reject.",
        &[
            "resolution",
            "4k",
            "1080p",
            "file size",
            "seeders",
            "stream rules",
            "quality",
        ],
    ),
    advanced(
        Id::Blocklist,
        Tab::Sources,
        "Blocked releases",
        "Releases you chose never to play again.",
        &["blocklist", "ban", "hidden", "never"],
    ),
    basic(
        Id::Language,
        Tab::General,
        "Language",
        "The language of Sajilo's own texts. What isn't translated yet stays in English.",
        &[
            "language",
            "nepali",
            "नेपाली",
            "english",
            "translation",
            "भाषा",
        ],
    ),
    basic(
        Id::InterfaceSize,
        Tab::General,
        "Interface size",
        "Scales text, posters and controls together. Compact keeps 100% with tighter spacing.",
        &[
            "zoom",
            "text size",
            "font size",
            "scale",
            "bigger",
            "smaller",
            "compact",
            "density",
            "spacing",
        ],
    ),
    basic(
        Id::BigScreen,
        Tab::General,
        "Big-screen mode",
        "For a TV across the room: full screen, larger, and moved with the arrow keys or a game controller.",
        &[
            "tv mode",
            "ten foot",
            "10-foot",
            "gamepad",
            "controller",
            "couch",
            "sofa",
            "living room",
        ],
    ),
    basic(
        Id::ReduceMotion,
        Tab::General,
        "Reduce motion",
        "Pages, posters and the player switch at once instead of sliding and fading.",
        &[
            "animation",
            "motion",
            "fade",
            "transitions",
            "accessibility",
            "slide",
        ],
    ),
    basic(
        Id::Notifications,
        Tab::General,
        "Notifications",
        "System notifications for new episodes, finished downloads and reminders.",
        &["alerts", "new episode", "reminders", "downloads"],
    ),
    basic(
        Id::Updates,
        Tab::General,
        "Updates",
        "Look for a new version when Sajilo starts and offer to install it.",
        &["version", "upgrade", "check for updates"],
    ),
    basic(
        Id::BackupSync,
        Tab::General,
        "Backup and sync",
        "Save or restore your library, sync it through a private GitHub Gist, or with devices on your Wi-Fi.",
        &[
            "backup", "restore", "export", "import", "gist", "cloud", "lan sync",
        ],
    ),
    advanced(
        Id::About,
        Tab::General,
        "About",
        "Logs, crash reports and credits.",
        &[
            "diagnostics",
            "logs",
            "crash",
            "licenses",
            "credits",
            "version",
        ],
    ),
    basic(
        Id::LinkedDevices,
        Tab::General,
        "Linked devices",
        "Your own phones and computers, kept the same as this one while both are open: add-ons, settings, subtitles, lists and where you are in a video. Start on one and carry on with the other.",
        &[
            "phone", "mobile", "sync", "link", "pair", "qr", "scan", "devices", "continue",
            "handoff",
        ],
    ),
    basic(
        Id::HomeSharing,
        Tab::General,
        "Home sharing",
        "Watch your library on phones, tablets and TVs in the house, in their browser. Choose who can sign in and what each person sees.",
        &[
            "phone", "iphone", "android", "tablet", "tv", "plex", "server", "guest", "devices",
            "share", "qr", "sessions", "family",
        ],
    ),
    advanced(
        Id::LanStreaming,
        Tab::General,
        "LAN streaming",
        "Allow TVs and phones on your local network to stream from Sajilo. Casting turns it on while it lasts.",
        &["phone", "tv", "network", "lan", "cast"],
    ),
    advanced(
        Id::Speech,
        Tab::General,
        "Subtitles from speech",
        "Make subtitles from a video's audio with Whisper, and translate them.",
        &[
            "whisper",
            "transcribe",
            "translate",
            "speech to text",
            "model",
        ],
    ),
];

/// Copies the values `tab`'s "Reset this tab" puts back from `from` into
/// `to`: defaults to reset, the values from before to undo. Sources, accounts,
/// the download folder and privacy settings (VPN guard, proxy) are never
/// touched. Returns false for a tab with nothing to reset.
pub fn copy_tab(tab: Tab, from: &Settings, to: &mut Settings) -> bool {
    match tab {
        Tab::Playback => {
            to.subtitle_languages.clone_from(&from.subtitle_languages);
            to.audio_languages.clone_from(&from.audio_languages);
            to.autoplay_next = from.autoplay_next;
            to.next_countdown = from.next_countdown;
            to.skip_lookup = from.skip_lookup;
            to.auto_skip = from.auto_skip;
            to.skip_button = from.skip_button;
            to.spoiler_shield = from.spoiler_shield;
            to.spoiler_hide_titles = from.spoiler_hide_titles;
            to.auto_subtitles = from.auto_subtitles;
            to.jump_secs = from.jump_secs;
            to.still_there_after = from.still_there_after;
            to.wheel_volume = from.wheel_volume;
            to.ambient_light = from.ambient_light;
            to.fullscreen_screen = from.fullscreen_screen;
            to.subtitle_style.clone_from(&from.subtitle_style);
            to.anime_upscale = from.anime_upscale;
            true
        }
        Tab::Downloads => {
            to.lookahead = from.lookahead;
            to.prefetch_whole_show = from.prefetch_whole_show;
            to.delete_watched = from.delete_watched;
            to.cache_limit_gb = from.cache_limit_gb;
            to.downloads_at_once = from.downloads_at_once;
            to.min_free_gb = from.min_free_gb;
            to.download_schedule.clone_from(&from.download_schedule);
            to.pause_on_metered = from.pause_on_metered;
            to.seeding_policy.clone_from(&from.seeding_policy);
            true
        }
        Tab::General => {
            to.ui_scale = from.ui_scale;
            to.compact = from.compact;
            to.reduce_motion = from.reduce_motion;
            to.big_screen = from.big_screen;
            to.language.clone_from(&from.language);
            to.notify_new_episode = from.notify_new_episode;
            to.notify_ready_download = from.notify_ready_download;
            to.notify_reminders = from.notify_reminders;
            to.check_updates = from.check_updates;
            to.lan_streaming = from.lan_streaming;
            true
        }
        Tab::Sources => false,
    }
}

/// The entry for `id`.
pub fn entry(id: Id) -> Option<&'static Entry> {
    ENTRIES.iter().find(|e| e.id == id)
}

/// Lowercased, with common Latin accents removed, so "Sous-titres" and
/// "sous titres" match.
fn fold(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            'à' | 'á' | 'â' | 'ä' | 'ã' | 'å' | 'À' | 'Á' | 'Â' | 'Ä' | 'Ã' | 'Å' => {
                'a'
            }
            'è' | 'é' | 'ê' | 'ë' | 'È' | 'É' | 'Ê' | 'Ë' => 'e',
            'ì' | 'í' | 'î' | 'ï' | 'Ì' | 'Í' | 'Î' | 'Ï' => 'i',
            'ò' | 'ó' | 'ô' | 'ö' | 'õ' | 'Ò' | 'Ó' | 'Ô' | 'Ö' | 'Õ' => 'o',
            'ù' | 'ú' | 'û' | 'ü' | 'Ù' | 'Ú' | 'Û' | 'Ü' => 'u',
            'ç' | 'Ç' => 'c',
            'ñ' | 'Ñ' => 'n',
            '-' | '_' | '"' | '\'' | '?' => ' ',
            c => c.to_ascii_lowercase(),
        })
        .collect()
}

/// How well `word` matches `entry`, or `None` when it doesn't.
fn word_score(word: &str, entry: &Entry) -> Option<u32> {
    let title = fold(entry.title);
    if title.split_whitespace().any(|w| w.starts_with(word)) {
        return Some(4);
    }
    if title.contains(word) {
        return Some(3);
    }
    if entry
        .synonyms
        .iter()
        .any(|s| fold(s).split_whitespace().any(|w| w.starts_with(word)))
    {
        return Some(2);
    }
    let rest = fold(&format!("{} {}", entry.description, entry.tab.label()));
    rest.split_whitespace()
        .any(|w| w.starts_with(word))
        .then_some(1)
}

/// The settings matching `query`, best first. Every word must match
/// somewhere; a match in the title ranks above one in the synonyms, and that
/// above one in the description.
pub fn search(query: &str) -> Vec<&'static Entry> {
    let words: Vec<String> = fold(query).split_whitespace().map(str::to_owned).collect();
    if words.is_empty() {
        return shown_as(query, t);
    }
    let mut hits: Vec<(u32, usize, &Entry)> = ENTRIES
        .iter()
        .enumerate()
        .filter_map(|(order, entry)| {
            words
                .iter()
                .map(|w| word_score(w, entry))
                .sum::<Option<u32>>()
                .map(|score| (score, order, entry))
        })
        .collect();
    hits.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    if hits.is_empty() {
        return shown_as(query, t);
    }
    hits.into_iter().map(|(_, _, entry)| entry).collect()
}

/// The settings whose words, as `translate` shows them, hold `query`: for a
/// search in the interface's own language.
fn shown_as(query: &str, translate: impl Fn(&'static str) -> &'static str) -> Vec<&'static Entry> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return Vec::new();
    }
    let holds = |text| translate(text).to_lowercase().contains(&query);
    ENTRIES
        .iter()
        .filter(|e| holds(e.title) || holds(e.description))
        .collect()
}

/// The title closest to `query` by edit distance, for "Did you mean …?",
/// when it is close enough to be a typo.
pub fn did_you_mean(query: &str) -> Option<&'static str> {
    let query = fold(query.trim());
    if query.len() < 3 {
        return None;
    }
    let limit = query.len() / 3 + 1;
    ENTRIES
        .iter()
        .flat_map(|e| {
            std::iter::once(e.title)
                .chain(e.synonyms.iter().copied())
                .map(move |word| (e.title, word))
        })
        .map(|(title, word)| (torrent::search::edit_distance(&query, &fold(word)), title))
        .filter(|(distance, _)| *distance <= limit)
        .min_by_key(|(distance, _)| *distance)
        .map(|(_, title)| title)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(query: &str) -> Vec<Id> {
        search(query).iter().map(|e| e.id).collect()
    }

    #[test]
    fn every_setting_has_words_and_a_unique_id() {
        for (i, e) in ENTRIES.iter().enumerate() {
            assert!(!e.title.is_empty() && !e.description.is_empty(), "{e:?}");
            assert!(!e.synonyms.is_empty(), "{:?} has no synonyms", e.id);
            assert!(
                ENTRIES[..i].iter().all(|other| other.id != e.id),
                "{:?} is listed twice",
                e.id
            );
        }
    }

    #[test]
    fn every_setting_is_found_by_its_title_and_a_synonym() {
        for e in ENTRIES {
            assert!(ids(e.title).contains(&e.id), "title finds {:?}", e.id);
            let synonym = e.synonyms.first().copied().unwrap_or_default();
            assert!(ids(synonym).contains(&e.id), "{synonym:?} finds {:?}", e.id);
        }
    }

    #[test]
    fn synonyms_find_settings_named_otherwise() {
        assert_eq!(ids("captions").first(), Some(&Id::Languages));
        assert!(ids("vpn").contains(&Id::VpnGuard));
        assert!(ids("disk").contains(&Id::SpaceUsed));
        assert_eq!(ids("compact").first(), Some(&Id::InterfaceSize));
        assert!(ids("jellyfin").contains(&Id::MediaServers));
    }

    #[test]
    fn every_word_must_match_and_titles_rank_first() {
        assert_eq!(ids("subtitle look").first(), Some(&Id::SubtitleLook));
        assert_eq!(ids("subtitle zebra"), []);
        // "Subtitle look" is a title match; Languages only has it as a synonym.
        let found = ids("subtitle");
        let look = found.iter().position(|id| *id == Id::SubtitleLook);
        let languages = found.iter().position(|id| *id == Id::Languages);
        assert!(look < languages, "{found:?}");
    }

    #[test]
    fn ignores_case_accents_and_dashes() {
        assert_eq!(ids("LÀNGUAGES").first(), Some(&Id::Languages));
        assert!(ids("real-debrid").contains(&Id::Debrid));
        assert_eq!(ids(""), []);
    }

    /// Internal and protocol names that mean nothing to most viewers. They may
    /// appear under Advanced and as search words, never in a row shown by
    /// default.
    const JARGON: [&str; 10] = [
        "torznab", "newznab", "socks", "librqbit", "mpv", "dht", "utp", "upnp", "json", "regex",
    ];

    #[test]
    fn rows_shown_by_default_use_plain_words() {
        for e in ENTRIES.iter().filter(|e| !e.advanced) {
            let text = fold(&format!("{} {}", e.title, e.description));
            for word in JARGON {
                assert!(
                    !text
                        .split(|c: char| !c.is_alphanumeric())
                        .any(|w| w == word),
                    "{:?} says {word:?} outside Advanced",
                    e.id
                );
            }
        }
    }

    #[test]
    fn finds_settings_by_their_translated_words() {
        let first = ENTRIES[0].title;
        let found = shown_as(" भाषा ", |text| {
            if text == first {
                "मेरो भाषा"
            } else {
                text
            }
        });
        assert_eq!(found.first().map(|e| e.title), Some(first));
        assert!(shown_as("  ", |text| text).is_empty());
    }

    #[test]
    fn titles_are_sentence_case() {
        for e in ENTRIES {
            let mut words = e.title.split_whitespace().skip(1);
            assert!(
                words.all(|w| {
                    // Names (TMDB, IntroDB, Live TV) keep their capitals.
                    let lower_rest = w.chars().skip(1).all(|c| !c.is_uppercase());
                    !(w.chars().next().is_some_and(char::is_uppercase) && lower_rest)
                        || PROPER.contains(&w)
                }),
                "{:?}: {:?} isn't sentence case",
                e.id,
                e.title
            );
        }
    }

    /// Words that stay capitalised inside a title.
    const PROPER: [&str; 13] = [
        "Discord",
        "TV",
        "Live",
        "Stremio",
        "Jellyfin",
        "Plex",
        "Emby",
        "Trakt",
        "Simkl",
        "AniList",
        "MyAnimeList",
        "OpenSubtitles",
        "Anime4K",
    ];

    #[test]
    fn player_settings_say_where_they_are() {
        let fit = search("aspect");
        assert!(
            fit.iter()
                .any(|e| e.id == Id::PictureFit && matches!(e.place, Place::Player(_)))
        );
    }

    #[test]
    fn reset_puts_back_defaults_and_undo_restores_only_that_tab() {
        let mut changed = Settings {
            jump_secs: 30,
            auto_skip: true,
            cache_limit_gb: 50,
            ui_scale: 1.5,
            tmdb_api_key: "mine".to_owned(),
            vpn_interface: Some("utun3".to_owned()),
            ..Settings::default()
        };
        let before = changed.clone();
        let defaults = Settings::default();
        assert!(copy_tab(Tab::Playback, &defaults, &mut changed));
        assert_eq!(changed.jump_secs, defaults.jump_secs);
        assert!(!changed.auto_skip);
        // Other tabs, keys and privacy settings are left alone.
        assert_eq!(changed.cache_limit_gb, 50);
        assert_eq!(changed.tmdb_api_key, "mine");
        assert!(copy_tab(Tab::Downloads, &defaults, &mut changed));
        assert_eq!(changed.cache_limit_gb, defaults.cache_limit_gb);
        assert_eq!(changed.vpn_interface.as_deref(), Some("utun3"));
        // Undo.
        copy_tab(Tab::Playback, &before, &mut changed);
        copy_tab(Tab::Downloads, &before, &mut changed);
        assert_eq!(changed, before);
        assert!(!copy_tab(Tab::Sources, &defaults, &mut changed));
    }

    #[test]
    fn suggests_close_titles_for_typos() {
        assert_eq!(did_you_mean("langauges"), Some("Languages"));
        assert_eq!(did_you_mean("qwertyuiop"), None);
    }
}
