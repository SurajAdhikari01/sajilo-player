# Roadmap: 0.4 → 1.0

Goal: the app people choose over Stremio and Nuvio. The evidence and the
full feature list are in docs/market-research.md, which also lists everything
already built, so nothing here repeats it.

Rules: each version has one theme and ends in a release. Bugs that testers
report jump the queue. Every version must add at least one feature no
competitor has (marked ★).

Done: 0.2 streaming core, 0.3 finished player.

## 0.4.1: Windows fixes (first)
- Posters and thumbnails never load on Windows.
- Player controls drawn twice (a ghost layer under the real buttons).
- Crash when hovering the ✕ at the top of Home/Library.
- A Windows CI job and a Windows smoke test before every release.

## 0.4: Every source, one library, and switching is free
- ✅ Debrid racing P2P, local folders, Mark as watched, Shuffle.
- Fix match UI and a "Needs a match" list.
- Jellyfin, Emby and Plex servers as sources, with progress sync.
- WebDAV and network shares.
- One library: source badges, a filter, and the best copy picked automatically.
- ★ **Switch in one minute:** import Stremio addons, library and progress
  (Stremio account) and Trakt history. Offered in the welcome wizard.
- ★ **Storage meter on Home:** used vs cap, "saved by auto-delete", and
  "keep at least X GB free".
- Backup and move. Remove the ~2 s freeze when playback starts.

## 0.5: Your history everywhere
- Trakt and Simkl: device-code sign-in, scrobble, history, watchlist,
  ratings, two-way Continue watching.
- MDBList: multi-ratings on cards and title pages, and lists as home rows.
- Calendar page for followed shows and films; OS notifications for new
  episodes and reminders.
- Discord presence (opt-in).
- ★ **Spoiler shield** and ★ **"Previously on" card** on resume after a break.

## 0.6: Smartest sources
- ★ **Stream rules** (AIOStreams built in): sort and filter by resolution,
  HDR/DV, codec, audio, language, size, release group, cached-first and regex,
  with duplicates folded across addons. Presets for "best quality",
  "smallest", and "data saver".
- ★ **VPN guard:** torrents only over a chosen VPN or interface, paused when
  it drops, with a leak check.
- Usenet/Easynews and RAR streaming.
- Download scheduler (overnight, metered-connection pause) and a seeding
  policy.

## 0.7: Anime
- AniList and MyAnimeList sync, absolute numbering and season mapping.
- AniSkip, sub/dub preference per show, airing schedule.
- Anime sources in the race, and Anime4K presets on by default for anime.

## 0.8: Smooth, polished, and on Android
Plan: docs/v0.8-plan.md. The picture and subtitle work below was built early.
- **Smoothness first:** no freezes, torrents that play on few seeders, waits
  that explain themselves, and one finish on every page.
- Saving, publishing and planning cost what changed, not the library's size;
  no work when idle.
- ★ **Android app, phone preview:** the same Rust core, libmpv for playback,
  sideloaded APK.
- ★ **Command palette** (⌘K / Ctrl+K).
- ★ **Ambient mode** and accent colour from each poster.
- ★ **Year in review** and a stats page. ★ **Clip and share** with subtitles.
- ★ **Language-learner mode:** click a word to translate, a vocabulary list,
  and pause at each line.
- Live TV guide (EPG/XMLTV); quality badges; external player option; extras.
- 10-foot TV mode for keyboard and controller, then **Android TV**.

### Built early: best picture, sound and subtitles
- Upscaling presets (Anime4K, FSR), HDR tone-mapping, frame-rate matching.
- ★ **Subtitles that just work:** auto-sync to audio, local AI subtitles
  (Whisper) when none match, and translate any subtitle.

## 0.9: Polish
- Shared-element transitions, blurred artwork placeholders, 120 fps
  everywhere; published benchmarks.

## 0.10: Everywhere you are
- ★ **Continue on phone** (handoff to the LAN web player) and phone as a remote.
- ★ **Sync between your own devices** on the same Wi-Fi, no account.

## 0.11: Beta
- Signed and notarised builds (macOS, Windows, Linux), crash reports
  (opt-in), localisation, accessibility pass.
- A website with the comparison table and benchmarks.

## 1.0
Bugs only. Mobile and TV apps follow as their own track.

## Not planned
- A plugin system of our own: Stremio addons already fill that role.
- Paid tiers: everything stays free.
