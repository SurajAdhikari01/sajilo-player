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
