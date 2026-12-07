# Market research: how Sajilo beats everything (December 2026)

The bar testers set: *"I'll only install it if it clearly beats Nuvio. Stremio
is already there, so why switch? And I'm not risking my Mac's storage."*

So the plan has three jobs:
1. **Make switching free:** bring your addons, library and history with you
   in a minute.
2. **Remove the fear:** storage you can see and cap, and a VPN guard for
   torrents.
3. **Win on what people feel:** start speed, smoothness, subtitles and
   picture, plus features no one else has.

## 1. What Sajilo already has

This list stops us from planning work that's already done (an earlier draft did).

- **Sources:** Stremio addons (catalogs, meta, streams, subtitles), own
  indexers (Torznab, JSON, RSS) with shareable templates, debrid
  (Real-Debrid, AllDebrid, Premiumize, TorBox) racing P2P, local folders,
  web seeds, and Sajilo as a Torznab server for Sonarr/Radarr.
- **Starting fast:** up to 3 torrents plus debrid race and the first ready
  one wins. Also hover/detail pre-buffering, stall failover and a blocklist,
  quality profiles, Auto-Play, and binge handoff to the same release group.
- **Storage:** download-ahead of the next N episodes, delete-watched, a cache
  limit, a Downloads page (queue, pause, reorder), offline/travel mode with
  expiry, and a free-space warning.
- **Player (mpv):**
  - Auto-skip intro, recap and credits (IntroDB, chapters, your own markers), and a next-episode countdown.
  - Two subtitle tracks, subtitle and audio sync remembered per release, and auto-subtitles (OpenSubtitles and addons) with ASS styling.
  - Loudness levelling, seek thumbnails, the stats overlay, a mini-player that floats on top, and a sleep timer.
  - "Still watching?", media keys and Touch Bar, wake lock, pause when the lid closes, and the keyboard shortcuts overlay.
- **Library and home:**
  - Continue watching cards, Upcoming, Watchlist, Follow series (new episodes fetched as they air), and Remind me.
  - Recommendations, TMDB rows, addon rows you can rearrange, ratings, genre pages, cast and crew, More like this, trailers, hover previews, and Random pick.
  - Shuffle and mark as watched.
- **Household:** profiles with PIN, kids certification filter, per-profile
  tracks and subtitle styles, private session.
- **Elsewhere:** Chromecast, DLNA, phone browser player with QR code, Live TV
  (iptv-org, M3U, liveness checks, fallback), `sajilo://` share links, and in-app
  updates.
- **Built right:** Rust plus egui (no web view), screen-reader labels,
  welcome wizard, single instance.

## 2. The field in 2026

| | Sajilo | Stremio 5 | Nuvio | Plex | Jellyfin | Infuse 8 | Kodi 21 | Seanime |
|---|---|---|---|---|---|---|---|---|
| Stremio addons | ✅ | ✅ | ✅ | – | – | – | – | – |
| Debrid | ✅ 4 | ✅ | ✅ | – | – | – | addons | ✅ 4 |
| Torrent streaming | ✅ race | ✅ | via addons | – | – | – | addons | ✅ |
| Usenet / Easynews | – | ✅ (Nov 2025) | – | – | – | – | addons | – |
| Your files | ✅ | – | – | ✅ | ✅ | ✅ | ✅ | ✅ |
| Media servers (Jellyfin/Emby/Plex) | planned | – | ✅ | own | own | ✅ | addons | – |
| Trakt / Simkl | – | Trakt | ✅ both | Plex sync | plugin | Trakt | addons | – |
| MDBList ratings and lists | – | addon | ✅ | – | plugin | – | addons | – |
| AniList / MAL | – | addon | – | – | plugin | – | addons | ✅ |
| Auto-skip intro and credits | ✅ | – | ✅ | ✅ | plugin | ✅ (8.4) | addons | ✅ |
| Profiles | ✅ | – | ✅ TV | ✅ | ✅ | ✅ (8.2) | ✅ | – |
| Live TV with guide (EPG) | no EPG | ✅ guide (Sep 2026) | – | ✅ | ✅ | – | ✅ | – |
| Casting | ✅ | ✅ | – | ✅ | ✅ | AirPlay | ✅ | – |
| Upscaling / shaders | – | – | – | – | – | AI (8.2) | – | – |
| Storage auto-managed | ✅ | cache grows | downloads | server | server | – | – | seeding |
| Stream sorting and filter rules | profiles | via AIOStreams | via addons | – | – | – | addons | filters |
| Price | free | free + paid tier | free | paid tier | free | paid | free | free |

Sources at the end. Stremio's 2026 releases added media keys, HDR fixes, a
Live TV guide, interface zoom and a VLC option. Infuse added profiles, AI
upscaling, intro skipping and extras. Nuvio's desktop app is still an alpha
that "may stop working".

## 3. Gaps that matter, ranked

Score = demand (how often people cite it when choosing) × fit (how much it
helps Sajilo's case) ÷ effort. Highest first.

| # | Feature | Why people want it | Who has it | Effort |
|---|---|---|---|---|
| 1 | **Switch from Stremio / Nuvio in one minute**: import addons, library, watch history (Stremio account API and Trakt) | Removes the cost of switching, the main objection | nobody | M |
| 2 | **Trakt + Simkl**: scrobble, history, watchlist, ratings, two-way Continue watching | History follows them across apps; top request in every forum | Nuvio, Stremio, Infuse | M |
| 3 | **Jellyfin / Emby / Plex as sources** | Server owners keep their server and get a better client | Nuvio, Infuse | M |
| 4 | **Stream rules** (built-in AIOStreams): sort and filter by resolution, HDR/DV, codec, audio, language, size, group, cached-first, regex; dedupe across addons | AIOStreams is one of the most-installed Stremio addons because the built-in list is chaos | needs a hosted addon elsewhere | M |
| 5 | **MDBList**: IMDb, RT, Metacritic, Letterboxd ratings on cards; lists as home rows | Ratings decide what to watch | Nuvio | S |
| 6 | **Storage you can see**: a meter on Home ("12 GB used of 30 GB cap · 41 GB saved by auto-delete"), "keep at least X GB free" | The tester's stated fear | nobody shows it | S |
| 7 | **VPN guard**: torrents only over a chosen interface or VPN; pause on drop; leak check | Torrent users' first safety worry; desktop streamers ignore it | qBittorrent only | M |
| 8 | **Calendar and OS notifications** for new episodes and reminders | Stremio users list the calendar as a reason to stay | Stremio, Seanime | S |
| 9 | **AniList / MAL**, absolute numbering, AniSkip, sub/dub preference | Anime viewers are a large, loyal group; Seanime proves it | Seanime | M |
| 10 | **Subtitles that just work**: auto-sync to audio, local AI subtitles (Whisper) when none match, translate any subtitle | Wrong timing and missing languages are the most common subtitle complaint | nobody built-in | L |
| 11 | **Upscaling and HDR**: Anime4K/FSR presets, HDR tone-mapping, frame-rate matching | Infuse's selling point; mpv can do it all | Infuse | M |
| 12 | **Live TV guide (EPG/XMLTV)** | Stremio just shipped it; our Live TV lacks it | Stremio, Plex | M |
| 13 | **Usenet / Easynews and RAR streaming** | Stremio added it; power users pay for Usenet | Stremio | L |
| 14 | **Extras**: featurettes and behind-the-scenes from TMDB videos | Infuse 8.4 headline | Infuse | S |
| 15 | **Discord presence** | Cheap, viral (friends see it) | Seanime, Stremio mods | S |
| 16 | **External player** (IINA, VLC, Infuse) | Comfort for people attached to a player | Stremio, Nuvio | S |

## 4. Only in Sajilo: features no competitor has

These are why someone would *prefer* Sajilo, not just accept it.

- **Spoiler shield:** blur stills and hide synopses of unwatched episodes, hide
  the episode count of a final season, and spoiler-free cast pages. People
  ask Netflix and Plex for this every year.
- **"Previously on" card:** coming back after a week? Resume shows what
  happened last (the episode synopsis) and offers the show's own recap.
- **Language-learner mode:** dual subtitles (we have), plus click a word to
  translate, a saved vocabulary list, and auto-pause at the end of each line.
  Language Reactor charges for this in a browser.
- **Command palette (⌘K / Ctrl+K):** play, search, jump to a setting, switch
  profile, all from the keyboard. No media app has one.
- **Ambient mode:** the window glows with the video's colours (YouTube-style),
  and each title page takes its accent colour from the poster.
- **Clip and share:** export the last 10–30 s with subtitles as a video or GIF,
  or copy a `sajilo://` link to that moment.
- **Sync your own devices without an account:** pair two Sajilo installs on
  the same Wi-Fi and their progress and watchlists stay in step.
- **Continue on phone:** the LAN web player becomes a handoff; scan, and it
  resumes where the desktop stopped.
- **Year in review:** your watch stats, top shows and binge streaks, shareable.
- **Honest speed:** a time-to-first-frame figure for each start, and
  published benchmarks against Stremio (Electron/Qt) and Nuvio.

## 5. UI and UX: what "clean, beautiful, smooth" means in practice

- Every screen holds 120 fps on a MacBook Air and 60 fps on a mid-range Windows
  laptop. Any frame over 16 ms is logged (we already log slow frames) and fixed.
- Cold start under 1 s to a usable Home; playback start shown as a number.
- One motion language: shared-element transitions (card → title page →
  player), 150–250 ms easing, no layout jumps when artwork loads.
- Artwork never pops in blank: blurred placeholders (BlurHash-style) from the
  dominant colour, then fade in.
- Empty, loading and error states written in plain words with one clear action.
- Windows looks native-good too: Mica/acrylic title bar, correct DPI scaling,
  and tests on Windows before each release.

## 6. Windows bugs reported (fix first)

1. Posters and thumbnails never load.
2. The player draws its controls twice: a ghost silhouette under the real
   play/pause buttons.
3. Hovering the ✕ at the top of Home/Library crashes the app.

## Sources

[Stremio 2026 guide, zoom and VLC](https://alternativeto.net/news/2026/9/stremio-brings-live-tv-guide-interface-zoom-enhanced-video-player-and-windows-vlc-option/),
[Stremio media keys and HDR](https://alternativeto.net/news/2026/4/stremio-v5-adds-media-key-support-subtitle-options-and-hdr-improvements/),
[Stremio Usenet and archives](https://alternativeto.net/news/2025/11/stremio-v5-launches-on-macos-intel-and-arm-adds-usenet-and-archive-streaming-and-more),
[Infuse 8.4](https://alternativeto.net/news/2026/3/infuse-8-4-introduces-extras-intro-skipping-home-screen-favorites-and-improved-playback),
[Infuse 8.2](https://alternativeto.net/news/2025/7/infuse-8-2-adds-multi-user-profiles-icloud-drive-streaming-and-ai-upscaling),
[Seanime](https://github.com/5rahim/seanime),
[AIOStreams](https://github.com/Viren070/AIOStreams),
[Nuvio Desktop](https://github.com/NuvioMedia/NuvioDesktop),
[VideoHelp: Nuvio](https://www.videohelp.com/software/Nuvio),
[NuvioTV 1.1.0](https://newreleases.io/project/github/NuvioMedia/NuvioTV/release/1.1.0),
[Nuvio integrations](https://nuvio-wiki.duckdns.org/integrations/),
[Troypoint: Stremio alternatives](https://troypoint.com/stremio-alternatives/),
[SmartTVs.org](https://smarttvs.org/stremio-alternatives/),
[Cloudwards](https://www.cloudwards.net/stremio-alternative).
