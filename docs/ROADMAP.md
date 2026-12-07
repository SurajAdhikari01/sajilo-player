# Roadmap: 0.4 → 1.0

Goal: be the app people pick over Stremio and Nuvio, not just a match for
them. See docs/market-research.md for the evidence. Each version has one theme
and ends in a release. Bugs that testers report jump the queue.

Done: 0.2 (streaming core), 0.3 (finished player: auto-skip, dual subs,
Continue watching cards).

## 0.4.1: Windows fixes (next, before anything else)
- Posters and thumbnails never load on Windows: check the image loader's
  HTTPS/TLS backend and cache path on Windows.
- Player controls draw twice (a ghost layer under the real buttons): check
  the overlay is painted once per frame and that the mpv window sits behind it.
- Hovering the ✕ at the top of Home/Library crashes: get the panic message
  from the log and add a test.
- Set up a Windows CI job, so these are caught before release.

## 0.4: Every source, one library (in progress; docs/v0.4-plan.md)
- ✅ Mark as watched, Shuffle, Debrid (Real-Debrid, AllDebrid, Premiumize,
  TorBox) racing P2P, local folders.
- Fix match UI and a "Needs a match" list.
- Jellyfin and Emby (and Plex) servers as sources, with progress sync.
- WebDAV / network shares.
- One library: source badges, filter, and the best copy picked automatically.
- **Storage guard:** a disk meter, a hard cap in GB and "never fill below X GB
  free". Shown on Home, and the headline for the "my Mac storage" worry.
- Backup and move (export/import).
- Remove the ~2 s freeze when playback starts.

## 0.5: Your history everywhere
- Trakt and Simkl: device-code sign-in, scrobble, history, watchlist, ratings,
  and Continue watching shared with other apps.
- MDBList: ratings (IMDb, RT, Metacritic, Letterboxd, TMDB) on cards and
  detail, and MDBList/Trakt lists as home rows.
- Release calendar for followed shows and movies, with "new episode"
  notifications.
- Profiles: each person gets their own progress and Continue watching, plus
  a kids mode with a PIN.

## 0.6: Anime first-class
- AniList and MyAnimeList sync, absolute episode numbers and season mapping.
- AniSkip for openings and endings, and sub/dub preference per show.
- Airing schedule, and nyaa-style anime sources racing with debrid.

## 0.7: Best picture and sound
- Subtitle auto-sync (audio-aligned) and AI subtitles (local Whisper) when no
  language matches.
- HDR/Dolby Vision tone-mapping, frame-rate matching and Anime4K/upscaling
  presets.
- Audio: normalisation/night mode and per-show audio language memory.
- Quality badges on releases (4K, HDR, DV, Atmos) and in the player.
- External player option (IINA, VLC, Infuse).

## 0.8: Home that feels alive
- A customisable home (drag rows, add lists, hide rows), and trailers that
  autoplay on hover.
- Discovery: "because you watched", mood and genre browsing, and where
  something is streaming legally (JustWatch-style).
- Year in review and watch stats.
- Discord Rich Presence.
- Motion and polish: shared-element transitions, 120 fps everywhere, under 1 s
  cold start, measured and published.

## 0.9: Together and in the living room
- Watch together (synced play, pause and seek with friends, plus chat).
- Phone as a remote (local web page plus QR code) and casting.
- 10-foot TV mode (controller and keyboard navigation).
- Download for offline: keep a title on purpose, within the storage cap.

## 0.10: Trust and reach (beta)
- Signed and notarised builds for macOS, Windows and Linux, with auto-update.
- Crash reporting (opt-in), a privacy page, localisation and accessibility.
- A website with the comparison table against Stremio and Nuvio.

## 1.0
Bugs only. Then mobile and TV apps as a separate track.

## Not planned
- A plugin system of our own: Stremio-compatible addons already cover this.
- Paid tiers: everything stays free.
