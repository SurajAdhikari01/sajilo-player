# Market research: what Sajilo must beat (December 2026)

The bar set by testers: *"I'll only install it if it beats Nuvio. Stremio is
already there, so why switch?"* Being as good is not enough. Sajilo has to be
clearly better on the things people notice in the first ten minutes, and it
must not waste disk space.

## The field

| App | What people like | What people complain about |
|---|---|---|
| **Stremio** | Addons, one library, debrid, every platform | P2P buffering, heavy cache on disk, dated UI, features moved behind a paid tier, small official addon list, no local files |
| **Nuvio** (desktop alpha, TV/mobile beta) | Reads Stremio addon manifests, so users keep their addons. Trakt and Simkl sync, MDBList ratings, IntroDB skips, Jellyfin and Emby, subtitle search, clean look | Desktop is alpha ("may stop working"), and the desktop build lacks features the TV/mobile builds have |
| **Plex** | Polished clients, server libraries, Watch Together, Plexamp | 2026 redesign criticised for unreliable resume and scrubbing; remote play and transcoding paywalled |
| **Jellyfin / Emby** | Free, own server, plugins (Intro Skipper, Jellyseerr) | Clients are uneven; setup is work |
| **Infuse** | Best picture: HDR/Dolby Vision, frame-rate matching, trakt, beautiful library | Apple only, paid, no torrents or addons |
| **Kodi** | Does everything with addons | Complex, ugly by default, addons break |
| **Seanime / Hayase** | Anime: AniList/MAL sync, torrent and debrid streaming, AniSkip, schedule | Anime only |
| **Popcorn Time forks** | One click to stream a torrent | Unmaintained, no library |
| **IINA / VLC / mpv** | Great playback | No library, sources or tracking |

## What Sajilo already does better

- **Disk use:** prefetches only the next episodes and **deletes watched ones**.
  Stremio keeps a growing cache, and no other app manages disk like this. This answers
  "I'm not risking my Mac storage". It needs to be the first thing on the
  landing page, with a visible **storage cap** in Settings.
- **Stream race:** up to three torrents plus debrid race, and the first ready
  one wins. Others try one source at a time.
- **mpv engine:** plays every format, with two subtitle tracks at once.
- Your own files, debrid and torrents in one library (0.4).
- Stremio addon support, so people keep the addons they use.
- Free, open source, Rust, small.

## What Sajilo still lacks (ranked by demand)

Demand comes from competitors' changelogs, alternative-app guides and the
complaints above. ★★★ means people cite it as a reason to choose an app.

| Feature | Who has it | Demand |
|---|---|---|
| **Trakt + Simkl sync** (scrobble, history, watchlist, Continue watching from any device) | Nuvio, Stremio, Infuse, Kodi | ★★★ |
| **Jellyfin / Emby / Plex servers** as sources | Nuvio, Infuse | ★★★ |
| **Multi-ratings** (IMDb, RT, Metacritic, Letterboxd via MDBList) on cards and detail | Nuvio | ★★★ |
| **Release calendar** of followed shows | Stremio, Seanime | ★★★ |
| **Profiles** (per person: progress, kids mode, PIN) | Plex, Netflix-style apps, Nuvio TV | ★★★ |
| **Anime done right:** AniList/MAL sync, absolute episode numbers, AniSkip, dub/sub choice | Seanime, Hayase | ★★★ |
| **Download for offline** (keep a file deliberately, with a size cap) | Nuvio, Plex | ★★ |
| **Watch together** (synced playback with friends) | Plex, Syncplay | ★★ |
| **External player** (IINA, VLC, Infuse) | Nuvio unofficial, Stremio | ★★ |
| **MDBList / Trakt lists as home rows** and a customisable home | Nuvio, Stremio | ★★ |
| **Subtitle auto-sync** (ffsubsync-style) and AI subtitles (Whisper) for missing languages | none built-in | ★★ (a chance to lead) |
| **HDR, frame-rate matching, Anime4K/shaders** | Infuse, mpv users | ★★ |
| **Phone as a remote** and casting | Plex, Stremio | ★★ |
| **Mobile and TV apps** | all major apps | ★★ (later) |
| **Discord Rich Presence** | Stremio community, Seanime | ★ |
| **Year in review / stats** | Plex, Trakt | ★ |

## Where Sajilo can win outright

1. **Zero-waste storage.** A storage meter, a hard cap and auto-delete. No other
   app has this, and it answers the main objection.
2. **Instant start:** race plus debrid plus prefetch, so the next episode is
   already on disk. Target: under 2 s to first frame, and show the number.
3. **One library across every source:** files, servers, debrid, torrents and
   addons, with the best copy picked automatically.
4. **Best-in-class player:** mpv quality with Infuse-level polish, auto-skip,
   dual subs, auto-sync and AI subs.
5. **Smooth UI:** 120 fps egui, no web view, fast cold start. Measure it and
   publish the numbers against Stremio and Nuvio, which are Electron/Tauri apps.

## Windows bugs reported (fix first)

1. Thumbnails/posters never load on Windows.
2. Player: a ghost "silhouette" of the controls draws under the real controls,
   so play/pause etc. overlap.
3. Hovering the ✕ (close) button at the top of Home/Library crashes the app.

Sources: [Nuvio Desktop repo](https://github.com/NuvioMedia/NuvioDesktop),
[VideoHelp: Nuvio](https://www.videohelp.com/software/Nuvio),
[NuvioTV 1.1.0 notes](https://newreleases.io/project/github/NuvioMedia/NuvioTV/release/1.1.0),
[Nuvio integrations wiki](https://nuvio-wiki.duckdns.org/integrations/),
[Medium: Nuvio as a Stremio alternative](https://medium.com/@divitia/why-you-should-consider-nuvio-as-a-stremio-alternative-0b5b51ea7e86),
[Troypoint: Stremio alternatives](https://troypoint.com/stremio-alternatives/),
[SmartTVs.org: Stremio alternatives](https://smarttvs.org/stremio-alternatives/),
[Cloudwards: Stremio alternative](https://www.cloudwards.net/stremio-alternative),
[AlternativeTo: Stremio](https://alternativeto.net/software/stremio/).
