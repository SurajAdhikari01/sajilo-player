# Roadmap: 0.2 → 0.10

Each minor version has one theme and ends with a release. The goal for the
beta (0.10) is a feature-complete app that a non-technical person can install,
understand and trust. 1.0 then only fixes bugs.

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
- **Instant starts.** Debrid is why Stremio and Nuvio users accept their
  apps; unreliable P2P is Stremio's top buffering complaint.
- **Free.** Stremio moved long-requested features to a $40/year tier.

## 0.3: The player feels finished
- Audio & subtitles and Settings menus rebuilt as one consistent design (done
  in this cycle). Adds audio sync and a 0.25× speed.
- Automatic skip intro, recap and credits from community timestamps
  (IntroDB / TheIntroDB, by IMDb id), with your own markers as a fallback.
- Two subtitle tracks at once (for language learners), and keeping subtitles
  in sync after seeking.
- Resume and seek reliability pass: test every resume path.
- Customisable skip lengths (5/10/30 s) and a "Next episode" countdown setting.

## 0.4: Every source, one library (see docs/v0.4-plan.md)
- Debrid (Real-Debrid, AllDebrid, Premiumize, TorBox) racing P2P: whichever
  starts first plays.
- Local folders and mounted shares, with matching you can trust and fix
  (ids in names, Needs a match, Fix match).
- WebDAV, and Jellyfin/Emby servers with two-way progress.
- One title across sources, playing the best copy; backup and move.
- Mark as watched from Continue watching; shuffle episodes.

## 0.5: Tracking, anime and discovery
- Trakt, Simkl and MDBList: sign in, scrobble, import history, watchlists and
  lists as Home rows.
- AniList and MyAnimeList; AniSkip and Anime-Skip for anime openings;
  absolute ↔ season numbering remapped automatically.
- Calendar of upcoming episodes for everything you follow and track.
- Ratings from several sources (IMDb, Rotten Tomatoes, Metacritic via
  MDBList), episode ratings with standout episodes marked.
- "Your year in Sajilo": a local-only watch summary, never uploaded.

## 0.6: Best picture and sound
- Subtitle auto-sync: line up a downloaded subtitle against the file's own
  track or its audio.
- Upscaling and sharpening presets (mpv shaders, including Anime4K for
  anime), chosen per title.
- HDR: correct tone-mapping on SDR screens, HDR badges and a separate
  subtitle style for HDR.
- Frame-rate matching (`display-resample`), dialogue boost, LFE level for
  downmixing, true-black letterbox.
- Player badges: resolution, HDR, audio format.

## 0.7: Live TV grows up
- XMLTV guide: Now/Next on channel cards and a timeline grid.
- Favourite channels, channel numbers, up/down to zap.
- Live TV off by default; turn it on in Settings.

## 0.8: The living room
- TV mode: a 10-foot interface driven by arrow keys, a game pad or a remote.
- Phone as a remote over the LAN, reusing the web player.
- Ambient mode: artwork slideshow when idle.
- Chromecast polish: picking an audio track, and handling formats the device
  can't play.

## 0.9: Trust and reach
- Signed and notarized builds on macOS and Windows.
- Homebrew cask, winget and Flathub.
- Translations: Nepali, Hindi and Spanish first.
- Opt-in crash reports (off by default, no tracking).
- Accessibility audit with VoiceOver and NVDA.

## 0.10: Beta
- Feature freeze. Bug bash with outside testers.
- A docs site with a getting-started guide and an FAQ.
- Performance budget: cold start under 1 s, idle memory under 200 MB.

## Not planned
- Bundled indexers or add-ons, or any built-in content source.
- Watch parties (dropped after the design review).
- On-device scraper plugins: they would be built-in content sources.
- Accounts or cloud servers run by the project.
