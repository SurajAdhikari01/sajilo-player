# Sajilo

**A fast, private desktop player for the video sources you already have.**
Sajilo (Nepali for "easy") plays torrents, Stremio-compatible add-ons and IPTV
playlists in one clean, keyboard-friendly app. Playback starts in seconds, the
next episode is ready before you need it, and finished episodes clean
themselves up.

Built in Rust with [egui](https://github.com/emilk/egui) and
[mpv](https://mpv.io). Runs on macOS (Apple silicon and Intel), Windows and
Linux.

> Sajilo ships with **no** content sources: no indexers, no add-ons and no
> torrent sites. It plays what you point it at. Only play content you have the
> right to. See [Legal](#legal).

## Download

Get the latest build from
[Releases](https://github.com/SurajAdhikari01/sajilo-player/releases/latest).

| Platform | File | Notes |
|---|---|---|
| macOS, Apple silicon | `Sajilo-*-macos-arm64.zip` | Not notarized yet: the first time, right-click → **Open**. |
| macOS, Intel | `Sajilo-*-macos-x64.zip` | Same as above. |
| Windows 10/11 | `Sajilo-Setup-*.exe` | Per-user installer. SmartScreen: **More info → Run anyway**. |
| Linux x64 | `Sajilo-*-linux-x64.tar.gz` | Needs libmpv (`sudo apt install libmpv2`). |

Installed copies check for updates on start and can update themselves. Linux
copies managed by a package manager, Flatpak, Snap or AppImage link to the
release page instead.

## Features

**Watching**
- Streams while downloading, so a torrent plays in seconds; picks the best file
  by your quality profile (resolution, size, seeders, words to avoid).
- Binge mode: downloads the next episodes from the same release while you
  watch and deletes watched ones (an optional disk limit does the rest).
- Resumes where you stopped; remembers audio and subtitle tracks per title and
  profile; sleep timer; "Still watching?".
- Skip intro, recap and credits for most series, from chapters, your own
  marker or the community [IntroDB](https://introdb.app); optional automatic
  skipping; a next-episode countdown during the credits.
- Two subtitle languages at once; subtitle timing and audio sync remembered
  per video and release; adjustable jump length.
- Automatic subtitles (with your own OpenSubtitles key), per-profile styling.
- Full keyboard control, media keys and system Now Playing, mini-player, float
  on top, choice of screen for full screen.
- Picture presets (sharpening, Anime4K for anime), HDR tone-mapping and smooth
  motion.
- Subtitle auto-sync to speech, SubDL, and optional on-device Whisper
  subtitles with translation through your own key.

**Finding things**
- Home rows from your library, TMDB and your add-ons' catalogs; "Because you
  watched"; genre pages; search by title, actor or genre with typo tolerance.
- Your own indexers: Torznab (Jackett, Prowlarr), RSS and JSON APIs, searched
  together and de-duplicated. Sajilo can also serve that merged search as a
  Torznab API for Sonarr and Radarr.
- Follow a series to fetch new episodes as they air.
- Calendar (week agenda and month) with local air times and desktop
  notifications; search filters for films and series.
- Anime mode: AniList and MyAnimeList sync, AniSkip, season and episode
  numbering that matches releases, Sub/Dub preference.
- Stream rules (quality profiles with conditions), several debrid services
  with failover, TorBox Usenet, and stored RAR releases.

**Your other sources**
- Jellyfin, Emby and Plex servers, WebDAV and local folders in one library
  with source badges; Fix match for anything unmatched.
- Move from Stremio: import add-ons, library and progress in one click.
- Trakt and Simkl two-way sync, MDBList ratings and lists.

**Living-room**
- Cast to **Chromecast / Google TV** and **DLNA TVs**, or open a LAN web player
  on a phone by QR code.
- **Live TV** from M3U playlists or the public iptv-org directory of
  free-to-air channels, with dead-stream detection.

**Household**
- Local profiles with separate history and lists, Kids profiles filtered by age
  rating, private sessions.
- Offline mode: download for a trip, with automatic expiry.
- Share links (`sajilo://title/…`, `sajilo://watch/…?t=…`) that open a title or
  resume at a moment.
- Backup and restore, encrypted Gist sync and LAN sync between your devices.
- Storage meter, "keep X GB free", download schedule, seeding limits and a
  VPN guard.
- Spoiler shield and a "Previously on" recap.

**Accessibility**: screen-reader names for every icon control and a visible
focus ring for keyboard navigation.

## Roadmap

See [docs/ROADMAP.md](docs/ROADMAP.md) for the plan to 0.9.

## Build from source

Requires Rust (see `rust-toolchain.toml`) and mpv development files.

```sh
# macOS
brew install mpv
# Debian/Ubuntu
sudo apt install libmpv-dev libgtk-3-dev libxkbcommon-dev libwayland-dev pkg-config

cargo run --release -p sajilo
```

Windows: download a libmpv dev build (see `MPV_WINDOWS_DEV` in
[the release workflow](.github/workflows/release.yml)) and build with
`RUSTFLAGS="-L <path-to-libmpv>"`.

Optional: set `SAJILO_TMDB_KEY` at build time for posters and metadata out of
the box; without it Sajilo falls back to TVmaze and Wikipedia, or you can enter a
TMDB key in Settings.

## Architecture

```
crates/
  torrent/   core library, no UI: episode parsing, download planner, librqbit
             engine, HTTP stream server, mpv control, casting (DLNA, Chromecast),
             IPTV, metadata, library persistence, and the controller loop
  sajilo/    egui desktop app; talks to the controller only through
             Commands in and Snapshots out
```

- Download and cleanup decisions are pure functions in `planner.rs`, with unit
  tests. Other decision logic (sync, ranking, update channel) follows the same
  rule.
- The Chromecast Cast v2 protocol is implemented directly (about 200 lines,
  hand-rolled protobuf framing over rustls) instead of pulling in a code
  generator.
- Strict lints: clippy pedantic and nursery, no `unwrap` outside tests, and
  `cargo deny` for licenses and advisories.

## Development

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

New crates go through a 3-day publish-age cooldown (`.cargo/config.toml`).

### Releasing

1. Bump `version` in the root `Cargo.toml` and add a `CHANGELOG.md` entry.
2. Commit on `main`, then tag and push:
   `git tag -a v0.2.0 -m "Sajilo 0.2.0" && git push origin main v0.2.0`.

The release workflow builds every platform and publishes the release. Code
signing and notarization steps are present but off until certificates are
added (`MACOS_SIGNING` / `WINDOWS_SIGNING` in the workflow). Set the
`TMDB_API_KEY` repository secret to build TMDB support in.

## Privacy

No accounts, analytics or telemetry. Your library, history and settings stay
on your computer. Sajilo contacts only the services you use: metadata (TMDB,
TVmaze, Wikipedia), subtitles (OpenSubtitles, with your key), intro times
(IntroDB, sent the episode's IMDb id; can be turned off in Settings), the
sources you add, and GitHub for update checks.

## Legal

Sajilo is a general-purpose media player and BitTorrent client, like VLC or
qBittorrent. It does not host, index, link to or recommend any copyrighted
content, and it includes no indexers, add-ons or torrent sites. You are
responsible for what you add and play, and for following the copyright law
where you live. Good legal sources include public-domain films (Internet
Archive), Creative Commons releases (Blender open movies) and free-to-air
channels.

This product uses the TMDB API but is not endorsed or certified by TMDB.

## License

Sajilo's source is [MIT](LICENSE). The release packages bundle mpv, which is
GPL, so the packaged binaries are distributed under GPL terms. See
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) and [NOTICE](NOTICE).
