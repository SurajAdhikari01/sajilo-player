# Changelog

All notable changes to this project are documented here.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

### Added

- Search page for your own indexers: Torznab APIs (Jackett, Prowlarr or a
  tracker's own) and torrent RSS feeds, added in Settings or imported from
  Prowlarr in one go, each with a **Test** button. All are searched at once;
  duplicates are merged (by info hash, else name and size) with every source and
  original link kept. Filter by TV or Movies, sort by best match, seeders or
  size, page through results, and **Play** a result straight away or add it to My
  Library. Sajilo includes no indexers.
- Torznab server: Sajilo can serve the merged search as a Torznab API on
  `127.0.0.1` (off by default, port 9118, with its own API key) for Sonarr,
  Radarr or Prowlarr.
- In-app updates: Sajilo checks GitHub for a new release on start and offers
  **Update & restart**; Settings shows the version and a **Check now** button.
- TMDB episode names and stills on episode cards; release builds can include a
  TMDB key (`TMDB_API_KEY` repository secret) so artwork works without setup.
- Stremio add-ons: install any add-on by its manifest link (`https://` or
  `stremio://`), with **Configure**, **Test**, enable and remove in Settings.
  Sajilo includes no add-ons. Their catalogs appear as rows on Discover, their
  streams in the stream picker, and their subtitles in the subtitle search.
- Title-first Search: films and series from TMDB and add-on catalogs as posters;
  the raw indexer search moves to a Torrents tab. Each title has its own page with
  seasons, episode names and stills (unwatched ones veiled against spoilers).
- Stream picker on every film and episode: add-on streams and indexer releases in
  one ranked list, copies already downloaded first, with 4K / 1080p / 720p /
  Cached / Add-ons / Indexers filters. Season packs play the right episode, with a
  file picker when it can't tell. Direct (HTTP) streams play in the mini player.
- Library page: every title as a poster grid, sorted by recently watched,
  recently added, A–Z or what's downloaded, with Watchlist and Favorites shelves
  and **Random pick**. Right-click a title to keep it downloaded, mark it watched
  or remove it.
- Home leads with **Continue watching**, **Next up** and **Your watchlist**.
- Optional space limit: past it, the least recently used downloads are deleted;
  titles marked Keep downloaded are never touched and progress is always kept.
- Player: an episode list, picture size (fit, fill or stretch, remembered), and
  the clock time the video ends.
- Appearance settings: interface size from 75% to 175% and a compact density;
  press `/` to search your library from anywhere.

### Changed

- New look: a darker blue-grey theme with a single crimson accent, cleaner type,
  and a new app icon.
- The library is now organised by title (film or series) rather than by torrent,
  so progress follows a title across downloads and streams. The old
  `library.json` is converted on first start and kept as `library.v1.json`.
- Hover previews on Home cards are now off by default (Settings → Appearance).
- Each page remembers where you scrolled.

## [0.1.0] - 2026-12-03

First release, with packages for macOS (Apple silicon), Windows (x64) and Linux (x64).

### Added

- Desktop app (`sajilo`) with a library of shows and an episode list.
- Streaming from torrents into a built-in mpv player, starting before the download finishes.
- Downloads the next episodes ahead while you watch and deletes watched ones; each
  show can override how many episodes to fetch ahead.
- Pick which videos to add from multi-file torrents.
- YouTube-style player: seek bar with thumbnail previews, 5-second arrow-key skips,
  next-episode button at the end credits, subtitle and audio track menus, speed,
  screenshots, full screen and a mini player.
- Muted hover previews on home cards, posters and details from TVmaze and Wikipedia
  (TMDB optional), and a Settings page.
- Resume position, autoplay of the next episode, and watched tracking.

[Unreleased]: https://github.com/SurajAdhikari01/sajilo-player/compare/v0.1.0...HEAD
[0.1.0]: https://github.com/SurajAdhikari01/sajilo-player/releases/tag/v0.1.0
