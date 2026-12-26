# Sajilo

**A fast, private desktop player for the video sources you already have.**
Sajilo (Nepali for "easy") plays torrents, Stremio-compatible add-ons and IPTV
playlists in one clean, keyboard-friendly app. Playback starts in seconds, the
next episode is ready before you need it, and finished episodes clean
themselves up.

Built in Rust with [egui](https://github.com/emilk/egui) and
[mpv](https://mpv.io). Runs on macOS (Apple silicon), Windows and
Linux.

![Sajilo's home screen: Continue watching with Sintel, and Up next](docs/images/home.jpg)

> Sajilo ships with **no** content sources: no indexers, no add-ons and no
> torrent sites. It plays what you point it at. Only play content you have the
> right to. See [Legal](#legal). The screenshots here show Blender's open
> movies (Creative Commons) and free-to-air channels.

## Download

Get the installer for your computer from
[Releases](https://github.com/SurajAdhikari01/sajilo-player/releases/latest):

| Computer | Download | Install |
|---|---|---|
| Mac (Apple silicon) | `Sajilo-*-macos-arm64.dmg` | Open it and drag **Sajilo** to **Applications**. |
| Windows 10/11 | `Sajilo-Setup-*.exe` | Double-click it. Installs for you only, no admin needed. |
| Linux x64 | `Sajilo-*-linux-x64.tar.gz` | Unpack and run `sajilo`. Needs libmpv (`sudo apt install libmpv2`). |

**The first time you open it.** Sajilo isn't signed by Apple or Microsoft
yet, so each system asks once whether you trust it:

- **Mac:** macOS says it can't check Sajilo. Click **Done**, open
  **System Settings → Privacy & Security**, scroll down and click
  **Open Anyway**.
- **Windows:** if your browser asks, choose **Keep**. If a blue "Windows
  protected your PC" box appears, click **More info → Run anyway**.

<details>
<summary>Skip those prompts: install from Terminal or PowerShell instead</summary>

One line downloads the same release and installs it. Files fetched this way
aren't marked as downloaded from the internet, so neither system asks.

```sh
# Mac: paste into Terminal
curl -fsSL https://raw.githubusercontent.com/SurajAdhikari01/sajilo-player/main/scripts/install.sh | sh
```

```powershell
# Windows: paste into PowerShell
irm https://raw.githubusercontent.com/SurajAdhikari01/sajilo-player/main/scripts/install.ps1 | iex
```

</details>

Installed copies check for updates on start and can update themselves. Linux
copies managed by a package manager, Flatpak, Snap or AppImage link to the
release page instead.

## A quick tour

### Home
Your library and your sources in one place. **Continue watching** picks up
where you stopped; **Because you watched** and the trending rows come from
TMDB and your add-ons' catalogs. Everything in the sidebar (Series, Movies,
Live TV, Library, Downloads, your lists and the calendar) is one click or a
keyboard shortcut away.

![The Library page: posters with year and rating, and filters for lists, type and genre](docs/images/library.jpg)

### Finding something
<kbd>⌘K</kbd> / <kbd>Ctrl K</kbd> goes straight to any title, page, setting or
profile. The search box (<kbd>/</kbd>) searches your library, movies, series and
Live TV channels together. It understands what you type: "dune 2021", "90s
comedy" or "horror series" work, and so do small typing slips. Narrow the
results by type, genre, years, rating or what is already in your library.

![Search results with type, genre, rating and sort filters](docs/images/search.jpg)

### A title
Each movie or series gets a page with artwork, rating, genres, trailer, cast
and every stream Sajilo found for it, ranked by your quality profile. **Play**
(or **Continue**) starts the top pick; **More streams** lets you choose by
resolution, size or source. Titles you already have show as **On disk**.
A movie stays a movie: no episode lists or "next episode" where there are none.

![Title page for Sintel with Continue, More streams and a version to choose](docs/images/title.jpg)

### The player
mpv inside the app: video plays while it downloads, usually within a few
seconds. The bar has skip back and forward, next episode, volume, the time
left and when it ends, and on the right: the episode list, **Continue on
phone** (a QR code), **Cast** to Chromecast or DLNA TVs, audio and
subtitles, the mini-player (shift-click to float on top of other windows),
settings and full screen. Press
<kbd>Esc</kbd> and the video keeps playing in a mini-player in the sidebar.

![The player playing Sintel, with the control bar](docs/images/player.jpg)

Audio and subtitle tracks are one click away. Sajilo remembers your choice
per title, can show two subtitle languages at once, and can sync subtitles to
speech. Subtitles never switch on in a language you didn't pick.

Anything you judge by eye or ear is changed while you watch: the player's
**Picture** page has fit, enhancement (sharper upscaling, or Anime4K for
drawn shows) and smooth motion; **Sound** has loudness levelling and audio
sync.

![The Audio & subtitles menu over the playing movie](docs/images/subtitles.jpg)

### When a torrent is slow
The loading screen says who is sharing the video, how fast it comes in and
about how long is left. If a video downloads slower than it plays, the player
offers to wait a few minutes and then play without stops, or to switch to a
lighter version. Other downloads pause meanwhile, and people who shared with
you before are asked again quickly.

![The loading screen: the film's artwork and logo, and where it resumes](docs/images/loading.jpg)

### Downloads
One card per film or series, however many episodes it has. The episode you are
watching always downloads first; the next one waits its turn.

![The Downloads page with a film saved on this device](docs/images/downloads.jpg)

### On the TV
**Cast** sends the video to a Chromecast or DLNA TV with the subtitles you
picked, and the player turns into a remote: jump, pause, next episode and the
TV's own volume. Watch something else on the computer meanwhile, or, on a Mac
or Linux laptop, close the lid; the TV keeps playing.

### On your phone, and together
Turn on sharing and phones on your Wi-Fi can open your library, take over what
is playing, or act as a remote. In a **watch party** everyone scans one code and
stays in step.

![The Watch together page: pick a film to start a watch party](docs/images/together.jpg)

### Live TV
Add an M3U playlist, or the public [iptv-org](https://github.com/iptv-org/iptv)
directory of free-to-air channels. Filter by country or category, keep
favorites, hide channels that are offline, and see what is on now and next in
the guide.

![Live TV: a grid of channels with country, category and offline filters](docs/images/live-tv.jpg)

### Stats
What you watched in the last week, month, year or ever: hours, films and
episodes finished, and what you watched most. Save it as a picture to share.

![The Stats page: hours watched, films finished and most watched titles](docs/images/stats.jpg)

### Settings
Four tabs (Playback, Sources, Downloads, General) show the handful of
options most people change; everything else is folded under **Advanced** at
the bottom of each tab. A search box at the top (<kbd>⌘F</kbd>) finds any
setting by name or by a common word for it, including the ones that live in
the player menu, and <kbd>⌘K</kbd> finds settings too. <kbd>⌘,</kbd> opens
Settings; <kbd>⌘1</kbd>–<kbd>⌘5</kbd> switch tabs.

Sources are where everything comes in: local folders and network shares,
Jellyfin, Emby or Plex servers, WebDAV, Stremio add-ons, or a one-click
import from Stremio.

![Settings, Sources tab](docs/images/settings.jpg)

Downloads is where binge mode lives: how many episodes to download ahead
(or the whole show), deleting episodes once watched, and a space limit. A
floor of free disk space, a seeding schedule and the VPN guard are under
Advanced.

![Settings, Downloads tab: download ahead, clean up watched episodes, space limit](docs/images/storage.jpg)

### First start
One page, two questions: which language you want subtitles in, and where
your movies and shows come from (Stremio, an add-on link, a folder on your
computer, or free live TV). Quality and disk space start on sensible
defaults you can change in Settings.

![The welcome screen: two free films to try, subtitle language, then where your movies come from](docs/images/welcome.jpg)

## How it works

1. **You pick something to watch.** Sajilo asks every source you set up
   (your indexers, add-ons, debrid services, media servers) at once.
2. **Several sources race.** The top few start at the same time; the first
   one that actually delivers video, not just a file list, wins. The
   runner-up stays ready in case the winner stalls.
3. **It streams while downloading.** A small local server feeds mpv; the
   pieces the player needs next are fetched first, from several peers at once
   when one is slow, and the next 30 seconds or so are read ahead.
4. **The next episode is ready early.** Once all of the one you watch is here,
   or you near its end, Sajilo fetches the next in the background, so **Next**
   plays at once.
5. **Watched episodes clean themselves up**, within the space limit you set.
   Progress, history and your lists are kept.

If a source stops sending data, Sajilo switches to the next one instead of
showing an endless spinner.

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
- Every key shows what it did; hold the mouse for double speed, hold an arrow to
  jump further each time, and <kbd>U</kbd> to go back to before a jump.
- Full keyboard control, media keys and system Now Playing, mini-player, float
  on top, choice of screen for full screen.
- Picture presets (sharpening, Anime4K for anime), HDR tone-mapping and smooth
  motion.
- **Clips**: the last 10, 30 or 60 seconds as a video, or 6 as a GIF, with subtitles.
- **Learn a language**: click a word in the subtitles for its meaning, keep it,
  pause after each line, and export the words to Anki.
- Ambient light around the video; trailers and extras; open in IINA, VLC,
  PotPlayer or mpv.
- Subtitle auto-sync to speech, SubDL, and optional on-device Whisper
  subtitles with translation through your own key.

**Finding things**
- Home rows from your library, TMDB and your add-ons' catalogs; "Because you
  watched"; genre pages.
- Search by title, actor, genre, year or type with typo tolerance, and filters
  for type, genre, years, rating and your library.
- Your own indexers: Torznab (Jackett, Prowlarr), RSS and JSON APIs, searched
  together and de-duplicated. Sajilo can also serve that merged search as a
  Torznab API for Sonarr and Radarr.
- Follow a series to fetch new episodes as they air.
- Calendar (week agenda and month) with local air times and desktop
  notifications; search filters for movies and series.
- Anime mode: AniList and MyAnimeList sync, AniSkip, season and episode
  numbering that matches releases, Sub/Dub preference.
- Stream rules (quality profiles with conditions), several debrid services
  with failover, TorBox Usenet, and stored RAR releases.

**Your other sources**
- Jellyfin, Emby and Plex servers, WebDAV and local folders in one library
  with source badges; Fix match for anything unmatched.
- Move from Stremio: import add-ons, library and progress in one click.
- Trakt and Simkl sync both ways by themselves: watched videos, where you left
  off, and the Watchlist.
- MDBList ratings and lists.

**Living-room**
- Cast to **Chromecast / Google TV** and **DLNA TVs**, or open a LAN web player
  on a phone by QR code. The TV shows the subtitles you pick, goes on while you
  watch something else here, and keeps playing with the laptop's lid shut
  (macOS and Linux).
- **Live TV** from M3U playlists or the public iptv-org directory of
  free-to-air channels, with dead-stream detection and a **TV guide** (from the
  playlist or an XMLTV address).
- **Big-screen mode**: larger, full screen, and moved with the arrow keys or a
  game controller.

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
- **Your year in review**, made on your computer from your own history.
- Show on Discord what you're watching, if you turn it on.

**Accessibility and language**: screen-reader names for every icon control,
arrow keys and a visible focus ring on every page, and the interface in English
or Nepali.

## Roadmap

See [docs/ROADMAP.md](docs/ROADMAP.md).

## Build from source

Requires Rust (see `rust-toolchain.toml`) and mpv development files.

```sh
# macOS
brew install mpv
# Debian/Ubuntu
sudo apt install libmpv-dev libgtk-3-dev libxkbcommon-dev libwayland-dev libudev-dev pkg-config

cargo run --release -p sajilo
```

Windows: download a libmpv dev build (see `MPV_WINDOWS_DEV` in
[the release workflow](.github/workflows/release.yml)) and build with
`RUSTFLAGS="-L <path-to-libmpv>"`.

Optional: set `SAJILO_TMDB_KEY` at build time for posters and metadata out of
the box; without it Sajilo falls back to TVmaze and Wikipedia, or you can enter a
TMDB key in Settings. `SAJILO_DISCORD_CLIENT_ID`, `SAJILO_TRAKT_CLIENT_ID`,
`SAJILO_TRAKT_CLIENT_SECRET`, `SAJILO_SIMKL_CLIENT_ID`, `SAJILO_ANILIST_CLIENT_ID`
and `SAJILO_MAL_CLIENT_ID` do the same for those services: each is the id of an
app you register with them. Without its id, Discord is off, and the others ask
for one in Settings.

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
Full details: [PRIVACY.md](PRIVACY.md).

## Legal

Sajilo is a general-purpose media player and BitTorrent client, like VLC or
qBittorrent. It does not host, index, link to or recommend any copyrighted
content, and it includes no indexers, add-ons or torrent sites. You are
responsible for what you add and play, and for following the copyright law
where you live. Good legal sources include public-domain movies (Internet
Archive), Creative Commons releases (Blender open movies) and free-to-air
channels.

This product uses the TMDB API but is not endorsed or certified by TMDB.

## License

Sajilo's source is [MIT](LICENSE). The release packages bundle mpv, which is
GPL, so the packaged binaries are distributed under GPL terms. See
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) and [NOTICE](NOTICE).
