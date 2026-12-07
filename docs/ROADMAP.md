# Roadmap: 0.2 → 0.9

Each minor version has one theme and ends with a release. The goal for 0.9 is
a feature-complete beta that a non-technical person can install, understand
and trust. 1.0 then only fixes bugs.

Priorities come from what users of similar players (Plex, Jellyfin, Stremio,
Infuse, IINA) ask for most:
- **Reliability over new features.** About a third of viewers have cancelled a
  streaming service over a poor app experience, and Plex's 2026 redesign was
  criticised for unreliable resume and scrubbing.
- **Automatic skip intro and credits**, using community databases.
- **Watch-history sync** with Trakt and Simkl.
- **Quick player settings:** speed, subtitle and audio sync without leaving the
  video.
- **Your own files and servers**, not only online sources.

## 0.3: The player feels finished
- Audio & subtitles and Settings menus rebuilt as one consistent design (done
  in this cycle). Adds audio sync and a 0.25× speed.
- Automatic skip intro, recap and credits from community timestamps
  (IntroDB / TheIntroDB, by IMDb id), with your own markers as a fallback.
- Two subtitle tracks at once (for language learners), and keeping subtitles
  in sync after seeking.
- Resume and seek reliability pass: test every resume path.
- Customisable skip lengths (5/10/30 s) and a "Next episode" countdown setting.

## 0.4: Your own library
- Local folders as a source: scan, match to TMDB, and show them with posters,
  like any other title.
- Network shares (SMB, WebDAV) and Jellyfin/Plex servers as sources.
- Import and export your library and settings (one file) for backup or moving
  computers.

## 0.5: Tracking and sync
- Trakt and Simkl: sign in, scrobble while watching, import watched history and
  watchlists.
- AniList for anime, with absolute episode numbering.
- Calendar view of upcoming episodes for everything you follow.

## 0.6: Live TV grows up
- XMLTV guide: Now/Next on channel cards and a timeline grid. Playlists
  already carry `tvg-id` and `url-tvg`, and the XML parser is already a
  dependency.
- Favourite channels, channel numbers, and up/down to zap.
- Live TV off by default; turn it on in Settings.

## 0.7: The living room
- TV mode: a 10-foot interface driven by arrow keys, a game pad or a remote.
- Phone as a remote over the LAN, reusing the web player.
- Chromecast polish: picking an audio track, and handling formats the device
  can't play.

## 0.8: Trust and reach
- Signed and notarized builds on macOS and Windows.
- Homebrew cask, winget and Flathub.
- Translations: Nepali, Hindi and Spanish first.
- Opt-in crash reports (off by default, no tracking).
- Accessibility audit with VoiceOver and NVDA.

## 0.9: Beta
- Feature freeze. Bug bash with outside testers.
- A docs site with a getting-started guide and an FAQ.
- Performance budget: cold start under 1 s, idle memory under 200 MB.

## Not planned
- Bundled indexers or add-ons, or any built-in content source.
- Watch parties (dropped after the design review).
- Accounts or cloud servers run by the project.
