//! Every setting, declared once: which tab shows it, whether it sits under
//! that tab's Advanced heading, and the words that find it. The Settings page
//! draws its rows from this table, and Settings search matches against it.

/// A Settings tab.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Playback,
    Sources,
    Downloads,
    Profiles,
    App,
}

impl Tab {
    /// Tabs in the order they're shown.
    pub const ALL: [Self; 5] = [
        Self::Playback,
        Self::Sources,
        Self::Downloads,
        Self::Profiles,
        Self::App,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Playback => "Playback",
            Self::Sources => "Sources",
            Self::Downloads => "Downloads",
            Self::Profiles => "Profiles",
            Self::App => "App",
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
    SpaceLimit,
    DownloadFolder,
    DownloadsAtOnce,
    KeepFree,
    ScheduleSeeding,
    VpnGuard,
    // Profiles.
    Household,
    QualityProfiles,
    Blocklist,
    // App.
    InterfaceSize,
    Notifications,
    Updates,
    BackupSync,
    About,
    Compact,
    LanStreaming,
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
        "Show a Skip button over intros and recaps, or jump past them on their own.",
        &["intro", "recap", "credits", "opening", "auto skip"],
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
    basic(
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
        "Player menu → Sound",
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
        "Player menu → Sound",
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
        &["iptv", "m3u", "m3u8", "channels", "tv", "nsfw"],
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
        "Space used",
        "What Sajilo keeps on disk, and how much is free.",
        &["storage", "disk", "usage", "cache"],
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
        Id::SpaceLimit,
        Tab::Downloads,
        "Space limit",
        "When downloads pass this, the ones you used least recently are deleted. Saved offline titles are never touched; progress is always kept.",
        &["storage", "disk", "cache size", "quota"],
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
        "Only download over your VPN, a SOCKS5 proxy, public trackers and an IP leak check.",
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
    // Profiles.
    basic(
        Id::Household,
        Tab::Profiles,
        "Household profiles",
        "Separate history, Continue watching and kids' profiles for everyone at home.",
        &["users", "kids", "family", "accounts", "pin"],
    ),
    advanced(
        Id::QualityProfiles,
        Tab::Profiles,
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
        Tab::Profiles,
        "Blocked releases",
        "Releases you chose never to play again.",
        &["blocklist", "ban", "hidden", "never"],
    ),
    // App.
    basic(
        Id::InterfaceSize,
        Tab::App,
        "Interface size",
        "Scales text, posters and controls together.",
        &[
            "zoom",
            "text size",
            "font size",
            "scale",
            "bigger",
            "smaller",
        ],
    ),
    basic(
        Id::Notifications,
        Tab::App,
        "Notifications",
        "System notifications for new episodes, finished downloads and reminders.",
        &["alerts", "new episode", "reminders", "downloads"],
    ),
    basic(
        Id::Updates,
        Tab::App,
        "Updates",
        "Look for a new version when Sajilo starts and offer to install it.",
        &["version", "upgrade", "check for updates"],
    ),
    basic(
        Id::BackupSync,
        Tab::App,
        "Backup and sync",
        "Save or restore your library, sync it through a private GitHub Gist, or with devices on your Wi-Fi.",
        &[
            "backup", "restore", "export", "import", "gist", "cloud", "lan sync",
        ],
    ),
    basic(
        Id::About,
        Tab::App,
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
    advanced(
        Id::Compact,
        Tab::App,
        "Compact",
        "Tighter spacing, to fit more on screen.",
        &["density", "spacing"],
    ),
    advanced(
        Id::LanStreaming,
        Tab::App,
        "LAN streaming",
        "Allow TVs and phones on your local network to stream from Sajilo. Casting turns it on while it lasts.",
        &["phone", "tv", "network", "lan", "cast"],
    ),
    advanced(
        Id::Speech,
        Tab::App,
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
        return Vec::new();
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
    hits.into_iter().map(|(_, _, entry)| entry).collect()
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
        .map(|(title, word)| (super::search::edit_distance(&query, &fold(word)), title))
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
        assert!(ids("disk").contains(&Id::SpaceLimit));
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

    #[test]
    fn player_settings_say_where_they_are() {
        let fit = search("aspect");
        assert!(
            fit.iter()
                .any(|e| e.id == Id::PictureFit && matches!(e.place, Place::Player(_)))
        );
    }

    #[test]
    fn suggests_close_titles_for_typos() {
        assert_eq!(did_you_mean("langauges"), Some("Languages"));
        assert_eq!(did_you_mean("qwertyuiop"), None);
    }
}
