# Sajilo handoff: state, rules and build plan

**Who this is for:** any AI coding agent (Gemini, Claude, GPT, …) or person
picking up Sajilo. Read it top to bottom before writing code. It is the
single source of truth for *what exists, what's next, and how to build it*.

**Improve this document.** Every agent is expected to make it better: fix
anything wrong, add detail you verified, add ideas. Follow §11 (how to edit
this file) so work isn't lost or duplicated.

Last full rewrite: 2026-12-07 (Claude Opus 5.5). Companion files:
- `docs/market-research.md`: the competitor comparison and the evidence for every item here.
- `docs/ROADMAP.md`: the short version of §8.
- `docs/v0.4-plan.md`: the original 0.4 plan.
- `docs/v0.6-plan.md`: the 0.6 polish plan (draft: settings, player menu, first run).
- `CHANGELOG.md`, `README.md`.

---

## 0. Status board

Update this table when you start or finish an item. Status is one of: todo,
doing (with the agent's name), done (with the commit), or blocked (with the reason).

| ID | Item | Version | Status |
|---|---|---|---|
| W0 | Crash log file for release builds (needed to diagnose W3) | 0.4.1 | done |
| W1 | Windows: posters and thumbnails never load | 0.4.2 | done (v0.4.2: cached images use `file:///C:/...`) |
| W2 | Windows: player controls drawn twice (ghost layer) | 0.4.1 | done |
| W3 | Windows: hovering ✕ at top of Home/Library crashes | 0.4.1 | done |
| W4 | Windows CI job | 0.4.1 | done |
| A1 | Fix match UI + "Needs a match" list | 0.4 | done |
| A2 | Jellyfin / Emby servers | 0.4 | done |
| A3 | Plex server | 0.4 | done |
| A4 | WebDAV / network shares | 0.4 | done |
| A5 | One library: source badges, filter, best copy | 0.4 | done |
| A6 | Switch from Stremio (import addons, library, progress) | 0.4 | done |
| A7 | Storage meter on Home + "keep X GB free" | 0.4 | done |
| A8 | Backup and move (export/import) | 0.4 | done |
| A9 | Remove the ~2 s freeze at playback start | 0.4 | done |
| A10 | Release 0.4.0 | 0.4 | done (v0.4.0) |
| A11 | Share my add-ons (`sajilo://addons` link + confirm dialog) | 0.4 | done (v0.4.1) |
| B1 | Watch-history log (start recording now) | 0.5 | done |
| B2 | Trakt | 0.5 | done |
| B3 | Simkl | 0.5 | done |
| B4 | MDBList ratings and lists | 0.5 | done |
| B5 | Calendar page + OS notifications | 0.5 | done |
| B6 | Spoiler shield | 0.5 | done |
| B7 | "Previously on" card | 0.5 | done |
| B8 | Discord presence | 0.8 | done; the row says "Not in this build" until the owner makes a Discord application (`SAJILO_DISCORD_CLIENT_ID`) |
| C1 | Stream rules engine | 0.6 | done |
| C2 | VPN guard | 0.6 | done |
| C3 | Download scheduler + seeding policy | 0.6 | done |
| C4 | TorBox Usenet + stored-RAR streaming | 0.6 | done |
| C4b | Easynews | 0.6 | skipped (owner: not now) |
| D1–D3 | Anime: AniList/MAL sync, AniSkip, numbering, Sub/Dub, ASS + Anime4K defaults | 0.7 | done |
| D4 | Anime sources in the race | 0.7 | done (see agent log) |
| E1–E3 | Shader presets, HDR tone-mapping + badge, smooth motion | 0.8 | done |
| E4 | Subtitle auto-sync (own MIT aligner) + SubDL | 0.8 | done |
| E5 | Whisper subtitles + translation | 0.8 | done (see agent log) |
| E6 | Language-learner mode, badges, external player, extras | 0.8 | done |
| F1–F6 | Command palette, ambient, motion, EPG, year in review | 0.8 | done |
| S | **0.8 comes first: smoothness, few-seeder torrents, polish** (`docs/v0.8-plan.md` Part S, with requirements) | 0.8 | doing (Claude) |
| P1 | Lighter core: journal saves, sectioned snapshot, no idle work (`docs/v0.8-plan.md` B) | 0.8 | done except starting faster |
| P2 | Platform boundary; core builds for Android in CI (`docs/v0.8-plan.md` C) | 0.8 | todo |
| F7 | Android app: phone preview in 0.8 (`docs/v0.8-plan.md` D), then Android TV | 0.8 | on hold until the rest of 0.8 is done (owner, 2026-12-25) |
| G1 | Phone handoff | 0.10 | done |
| G2 | Device sync | 0.10 | done |
| G3–G4 | Clips, 10-foot mode | 0.8 | done |
| L1 | Languages: Nepali first (`ui/i18n.rs`, `assets/lang/ne.tsv`) | 0.8 | done; sentences with numbers or names in them are still English |
| S0 | Streaming: startup diagnostics + `stream_bench` (see `docs/streaming-plan.md`) | 0.4.3 | done |
| S1 | Streaming: stop librqbit stream permits running out (8 permits) | 0.4.3 | done |
| S2–S3 | Streaming: listen + UPnP + uTP; bundled trackers | 0.4.3 | done |
| S4 | Streaming: adaptive mpv cache | 0.4.3 | done |
| S5–S6 | Streaming: no false "finished"; watchdog on every stream, 20 s / 10 s start-up deadlines | 0.4.3 | done |
| S7 | Streaming: race on gapless bytes and throughput, 1 s grace | 0.4.3 | done |
| S8 | Streaming: hot standby + failover through a race | 0.4.3 | done |
| S9 | Streaming: stall blocks expire in 24 h; slow swarms only ranked last | 0.4.3 | done |
| S10 | Streaming: rank lighter releases first on a slow link | 0.4.3 | done |
| S11–S12 | Streaming: librqbit fork: time-critical pieces, per-stream read-ahead | 0.5 | done (vendored librqbit + PRs #777, #693, #696) |
| S13–S14 | Streaming: keep warm (already true); next episode primed at 85%; pre-warm/standby use recorded | 0.4.3 | done |

---

## 1. What Sajilo is

A free, MIT-licensed desktop app (macOS, Windows, Linux) written in Rust. It
finds a film or episode through TMDB, Stremio addons, the viewer's own
indexers, debrid, local folders and Live TV. It plays the video in an embedded
mpv, downloads the next episodes ahead and **deletes watched ones**, so disk
use stays small. Current version 0.8.3; work continues on branch `dev`. The 0.6 polish was not released on its own: it ships in 0.7 (owner, 2026-12-17), plan in `docs/v0.7-plan.md`.

Positioning: the free app people choose over Stremio and Nuvio. The three
promises:
1. Switching is free.
2. Your storage is safe.
3. It's the fastest, smoothest, best-looking player on the market.

Testers have said they won't install it unless it clearly beats Nuvio.

What already exists is listed in full in `docs/market-research.md` §1. **Read
it before proposing anything**: profiles, casting, an updater, offline mode,
a cache limit, a mini-player, a shortcuts overlay, Live TV and a Torznab
server all exist already.

---

## 2. Architecture

```
crates/
  torrent/   core library, no UI
    controller/   the app's brain: one async loop (tokio)
      mod.rs        Controller struct, main loop, Command dispatch, CatalogReply handling
      view.rs       Command enum (UI → controller), Snapshot (controller → UI), publish()
      playback.rs   player events, watched state, load_direct()
      race.rs       parallel stream race (up to 3 torrents) + loading state
      debrid.rs     debrid runner in the race
      local.rs      local folders: scan, match on TMDB, play files
      streams.rs    finding streams; quality profiles
      catalog.rs    search, title pages, Discover rows, metadata
      follow.rs     followed series, Upcoming
      downloads.rs  Downloads page, disk space, offline expiry
      cast.rs, iptv.rs, skip.rs, sync.rs, shuffle.rs, prewarm.rs, failover.rs, …
    planner.rs    PURE decision functions (what to download/delete, shuffle, expiry) + tests
    library/      library.json persistence: Title, Progress, Settings, profiles, migrations
    local.rs      pure folder scanning/grouping for local files
    debrid.rs     Real-Debrid / AllDebrid / Premiumize / TorBox clients + parsers
    addon/        Stremio addon protocol client and store
    indexer/      Torznab, JSON, RSS indexers; network guard (SSRF)
    iptv/, cast/, skipdb.rs (IntroDB), subtitles.rs (OpenSubtitles), metadata.rs (TMDB),
    engine.rs (librqbit), stream_server.rs (local HTTP for the player), update.rs
  sajilo/    egui desktop app
    main.rs, video.rs (mpv → OpenGL texture), artwork.rs (image disk cache),
    thumbnails.rs (ffmpeg seek previews), updater.rs, media_controls.rs, …
    ui/mod.rs        window, top bar, routing (Screen), Action enum → Commands
    ui/home.rs, detail.rs, title_page.rs, player_view.rs, settings.rs, library.rs, …
    ui/theme.rs      colours, spacing, pills and buttons: use these, don't invent styles
```

**Data flow:**
1. The UI sends `Command`s over a channel.
2. The controller changes state and calls `publish()`, which builds an immutable `Snapshot` (Arc slices) that the UI reads every frame.
3. Slow work (network, disk scans) runs in `tokio::spawn` or `spawn_blocking`, and the result comes back as a `CatalogReply` variant handled in `handle_catalog`.
4. The controller never blocks on the network.

**Persistence:**
- `library.json` (the `Library` struct) holds titles, progress, settings and profiles. Every new field needs `#[serde(default)]` and, where empty, `skip_serializing_if`, so old files load.
- `addons.json` holds installed addons.
- Artwork is cached in the data folder.

**Ids:** titles are keyed `tmdb:{movie|tv}:{id}`; local unmatched titles are `folder:{kind}:{slug}[-year]`; videos inside a title are keyed `S:E` (e.g. `1:10`) or the film key.

---

## 3. Rules (non-negotiable)

1. Run this after every change, and only commit when all of it passes:
   `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`
   (needs `brew install mpv` on macOS; libmpv on others).
2. Lints are strict (root `Cargo.toml`):
   - No `unwrap`/`expect` outside tests.
   - Silence a lint only with `#[expect(lint, reason = "…")]`.
   - Functions over 100 lines fail `too_many_lines`, so split them.
   - Doc comments need backticks around names like `TorBox` (`doc_markdown`).
3. Pure decisions go in `planner.rs` (or a pure module) **with unit tests**.
   Parsers for external APIs get tests built on sample JSON.
4. The UI talks to the controller **only** through `Command`s; it reads only
   the `Snapshot`.
5. New settings use serde defaults, so old libraries still load.
6. **New crates:**
   - Say why in a comment in `Cargo.toml`.
   - Prefer what is already in `Cargo.lock`.
   - `.cargo/config.toml` enforces a 3-day publish-age cooldown.
   - The license must be MIT-compatible: **no GPL** (Sajilo is MIT).
7. Don't change behaviour that works. Don't remove features.
8. Work on branch `dev`, one item per commit. Commit messages: a short summary
   line, a blank line, then why. **Never push, tag or release without the owner's OK.**
9. Privacy:
   - No personal data (names, emails, IPs) sent anywhere the viewer didn't choose.
   - Tokens stay in `library.json` and are excluded from exports by default.
   - Any call to a new external service is opt-in and named in Settings.
10. Write UI text in plain, friendly words, and say what happens and what to do.
    Errors are calm and specific ("Real-Debrid turned the token down"), never
    raw error dumps.

---

## 4. How to add a feature (recipe)

Debrid (`controller/debrid.rs`, commit 08fc288) is the model for this recipe.

1. **Pure core:** types, parsers and decisions in a `crates/torrent/src/<feature>.rs`
   module, with tests.
2. **Settings:** add fields to `Settings` in `library/mod.rs` with `#[serde(default)]`.
3. **Controller:**
   - Add a `controller/<feature>.rs` with `impl Controller { … }` and register it in `controller/mod.rs`.
   - Spawn network work. Add a `CatalogReply` variant and handle it in `handle_catalog`. If that function is getting long, route it through a helper as `on_race_reply` does.
4. **Commands:** add variants to `Command` in `view.rs` with doc comments, then
   dispatch them in `controller/mod.rs`.
5. **Snapshot:** add the fields the UI needs to `Snapshot` in `view.rs` and fill
   them in `publish()`.
6. **UI:**
   - Add an `Action` in `ui/mod.rs` if navigation is involved.
   - Draw it in the screen's file using `theme.rs` helpers.
   - Put Settings rows in `ui/settings.rs`; follow `fn debrid(…)` and `fn folders(…)`.
7. Run the check command, commit, and update §0 and the CHANGELOG `Unreleased` section.

---

## 5. Current state (2026-12-17, v0.7 in progress)

- **The controller never waits for the drive** (2026-12-26). It handles one
  thing at a time, so one slow disk call froze every message to the window: the
  loading screen stayed over a playing video for 9 s. A torrent's files are
  chosen and deleted through `controller/picks.rs`, free space is asked for
  in the background, and `controller/slow.rs` logs any step over 400 ms
  ("a slow step held up the app"). Search the log for it before guessing.
  The loading screen now goes by the player's own word (`PlayerState::shown`).
- **Choosing subtitles never stops the video** (2026-12-26). Choosing a track
  inside the file makes mpv seek and read it again, which emptied its cache.
  `subtitle_switch.rs` opens the same address a second time in the background
  (`sub-add <path> auto`) and shows that copy's track instead. The copies are
  folded away in `PlayerState::take_tracks` (`copies` maps own id to copy id),
  so the rest of the app only sees the file's own ids; never write `sid` or
  `secondary-sid` to mpv anywhere else.
- **The watched episode comes first** (2026-12-26). `planner::watched_comes_first`
  makes the title's other episodes wait ("Waiting its turn") until all of the
  one on screen is here, or it is 85% seen. Other titles only pause while the
  video starts, stalls or falls behind (`yield_prefetch`).
- Done for 0.7: phone app (`crates/torrent/src/home/`, web files in
  `home/web/`; set `SAJILO_WEB_DIR` to that folder to edit them live),
  profiles and guests, watch parties (sync rules in `app.js` `SYNC`), device
  gate with blocked list (`home/gate.rs`), desktop Watch together page
  (`ui/together.rs`), LAN ports 80 → 28483 → any, HEVC fallback on phones,
  snapshot shared as `Arc<Snapshot>` (Kids filter in `visible_titles`),
  release-only warnings checked in CI.
- Watch together finished (2026-12-24): the computer can watch along in
  step (`party::follow` and `Followed::after`, pure and tested; the
  controller's `follow_party` runs them every second against mpv), the page
  was redone in the shared page style, and a phone joining a paused party
  no longer starts it. Parties refresh every second while any is on
  (`refresh_parties`).
- Frame budget (plan item 2), part done 2026-12-24: grid pages skip
  laying out rows far off screen (`theme::row_on_screen`, used by Library,
  Search, Downloads, episode grids, Following and Watch together). The stats
  overlay shows UI frame time (`stats::FrameTimes`); F12 in debug builds shows
  a corner readout. `cargo test -p sajilo --release frame_bench -- --ignored
  --nocapture` on 500 titles (M-series, 2026-12-24): Home 1.8 ms, p95 3.7;
  Library 0.2 ms, p95 0.5 (target 8 ms).
- Long UI files split into folders (plan item 3): `ui/settings/`,
  `ui/player_view/`, `ui/home/`, `ui/detail/`, `ui/theme/`, and `ui/mod.rs`
  into `frame`, `window`, `chrome`, `devices`, `actions`, `dialogs`,
  `notices`. `theme::tests::ui_files_stay_short` caps every UI file at 1500
  lines; lower it as files shrink.
- Reduce motion (plan item 5): `Settings.reduce_motion`, row in General.
  `theme::set_reduce_motion` zeroes egui's animation time, page fades, the
  video `Motion`, carousel glide and poster fade-in (`theme::paint`,
  `cover_or_colors` cross-fades once per poster per run).
- Timing (plan item 6): the stats overlay shows "First frame N ms after Play"
  (`Launch::waited`), and the log says `cold start: home ready` once
  (`stats::mark_process_start` in `main`).
- Fast start (plan item 6): `controller::run` sends the saved library's
  titles and settings (`view::library_title_views`, no engine) before
  `Engine::start_with_vpn`; `snap.ready` still waits for the engine. Release
  build on the USB drive, 13 torrents: home ready 3791 ms before, 304 ms
  after; first frame 297–425 ms (fonts); RSS 147–214 MB (target 500 MB).
  For 0.8: open the window before mpv, skip re-checking finished torrents,
  warm the first frame and first page visits (2026-12-24).
- ~~Removed 2026-12-25 (Claude, owner's request).~~ `sajilo.local` was announced IPv4 only (`discovery::Announcer::start`
  disables IPv6 in mDNS), because the LAN server binds IPv4 only. Announcing
  the IPv6 addresses made browsers hang on them (2026-12-24).
- ffmpeg bundled, LGPL only (owner chose LGPL, 2026-12-24). macOS:
  `scripts/build-ffmpeg-macos.sh` builds 8.1.4 from the pinned tarball
  (static, system libraries only, fails on GPL or Homebrew links) into
  `Contents/MacOS/`. Windows: BtbN's `win64-lgpl-shared-8.1` zip, checked
  against its `checksums.sha256`, into `{app}\ffmpeg\` (DLLs kept apart
  from mpv's); `tools::find` looks there. No x264 in LGPL, so
  `media::Encoder::pick` picks VideoToolbox, then x264, then `h264_mf`
  (Media Foundation, untested on a real Windows machine). The release
  workflow change has not run in CI yet: check the next tag's build.
- Plan check (2026-12-24), against `docs/v0.7-plan.md`. Done: 1, 2, 3, 5,
  8, 8b, 9, 10, and 6's measuring (see above). Items 4, 7 and 9b move to
  0.8. ffmpeg is now bundled (below). Left: the bug bash. 0.7.0 was already tagged on
  2026-12-17, so these go in 0.7.x unless the owner moves them.

## 5a. Earlier state (2026-12-13)

**UI polish pass (2026-12-13):** shared helpers live in `ui/theme.rs`:
`publish_bar_stats`/`bar_stats` (per-page numbers in the top bar; a page
publishes each frame) and `cover_or_colors` (draw the artwork or its
placeholder, never both, so corners stay clean). Use them for new pages.
Home: `spotlight` (Movies/Series), split hero cards, `paired` Up next and
Coming up panels. Calendar week/month are single rounded panels. Settings
has four tabs (Playback, Sources, Downloads, General).

### Earlier (2026-12-07)

Recent commits on `dev`:
- `736efeb` local folders
- `08fc288` debrid
- `fd83ea7` Mark as watched and Shuffle
- `bd27cb0` 0.4 plan
- Docs commits after these

The work tree is clean. All tests pass: 272 in `torrent`, 58 in `sajilo`.

**In progress: A1 Fix match UI.** The backend is done:
- `Command::FixMatch { title, to, name, year }`
- `Controller::fix_match`
- `rekey_local`, which merges progress into the new id
- `TitleView.needs_match`
- `TitleView.file_keys`

UI to build:
- In `ui/detail.rs`'s header, show a "Fix match" pill when the title id starts
  with `folder:`, when `needs_match` is set, or when `file_keys` is non-empty.
- It opens an `egui::Modal` with a search field.
  - Typing sends `Command::SearchTitles(query)`, debounced like the top bar.
  - It lists `snap.title_search.results` filtered to ids starting with `tmdb:`, as poster, name and year.
- Clicking a result sends `FixMatch { title, to: card.id, name, year }`, then
  `Action::OpenLibraryTitle(to)`. The new id may only appear in `snap.titles`
  on the next frame, so keep a `pending_open` and open it once it exists.
- In `ui/library.rs`, add a "Needs a match" row or filter chip that lists
  titles with `needs_match`.

---

## 6. Known bugs (Windows, reported by testers): fix first

None of these show on macOS, and there is no Windows CI (`.github/workflows/ci.yml`
runs only on `macos-latest`; `release.yml` builds on `windows-latest`).

**W0: crash log.**
- Release builds on Windows have no console, so panic messages vanish.
- Add a `std::panic::set_hook` in `crates/sajilo/src/main.rs` that appends the panic message, location and a backtrace to `<data dir>/crash.log` and then calls the previous hook.
- Also log `tracing` output to `<data dir>/sajilo.log` (rolling, max ~5 MB) in release builds.
- Add a Settings > About button, "Open log folder".
- Do this first: W3 can't be diagnosed without it.

**W1: posters and thumbnails never load.**
- Hypothesis 1: `artwork::uri` builds `format!("file://{}", path.display())`.
  - That gives `file://C:\Users\…\abc.jpg` on Windows.
  - The same pattern is in `ui/player_view.rs:3029` and `ui/title_page.rs:619`.
  - egui_extras' file loader strips `file://` and reads the rest. Check that this works with a drive letter and backslashes, and how the image loader detects the format from such a URI.
  - Fix: build file URIs with forward slashes (`file:///C:/…`) in **one** helper and use it in all three places.
- Hypothesis 2: the background download (`ehttp::fetch_blocking` in
  `artwork.rs:109`) fails on Windows (TLS or proxy).
  - Log the error (W0) and check `sajilo.log`.
  - If the download fails, fall back to letting egui load the `https://` URL directly.
- Hypothesis 3: `image` is built with only the `jpeg` and `png` features. If TMDB or an
  addon serves WebP to Windows clients, decoding fails. Consider adding the `webp` feature.
- Test: a unit test for the URI helper with a Windows-style path, run under `#[cfg(windows)]` in CI.

**W2: player controls drawn twice (a "silhouette" under the real buttons).**
- Look at `ui/player_view.rs` (4,000 lines) and `ui/watch_view.rs`.
- Suspects:
  - (a) The controls are painted twice in one frame, for example both the watch-view bar and the full player bar when the window is on its first frame.
  - (b) `video.rs` draws mpv into an OpenGL texture. On Windows (ANGLE or WGL), a frame that isn't cleared, or a stale texture holding a screenshot of the UI, shows a frozen copy of the controls underneath.
  - (c) The launch screen (`ui/launch.rs`) and the player overlay both draw.
- Test with an egui debug-paint run (`ctx.set_debug_on_hover`) and log the
  number of times the play button is added per frame.

**W3: hovering ✕ at the top of Home/Library crashes.**
- The top-bar ✕ is the clear-search button (`ui/mod.rs` ~line 1431,
  `.on_hover_text("Clear search (Esc)")`).
- A crash on *hover* means the tooltip path. Suspects:
  - accesskit's Windows adapter (eframe feature `accesskit`) when a tooltip appears next to a text field.
  - A font glyph lookup: the chip next to it shows `⌘K`, which Windows fonts may lack. It should read `Ctrl K` on Windows anyway; fix that regardless.
- Get the panic from `crash.log` (W0) and add a regression test where possible.
- If it is the accesskit adapter, update eframe/accesskit or drop the tooltip on that one button as a stopgap.

**W4: Windows CI.**
- Add a `windows-latest` job to `ci.yml` that runs clippy and tests.
- libmpv on Windows: copy the approach from `release.yml`, which already builds the Windows app.
- Add a smoke test that starts the app with a `--self-test` flag (no window, or a hidden window), loads artwork from a local file URI, and exits 0.

---

## 7. Competitive summary (details in market-research.md)

- **Stremio 5** (free, plus a paid tier):
  - Strengths: addons, debrid, Usenet (Nov 2025), a Live TV guide (Sep 2026), every platform.
  - Weaknesses: the cache grows, P2P buffering, a dated UI.
- **Nuvio:**
  - Strengths: Stremio addons, Trakt and Simkl, MDBList, IntroDB, Jellyfin and Emby.
  - Weakness: the desktop app is an alpha.
- **Infuse 8** (paid, Apple-only): best picture, AI upscaling, extras, profiles.
- **Seanime:** the anime leader, with AniList, torrent plus debrid, an auto-downloader and seeding.
- **AIOStreams** (Stremio addon): very popular because Stremio's stream list is
  chaos. It sorts, filters, dedupes and formats. We should build this in (C1).

**Sajilo's unfair advantages:**
- Auto-managed storage.
- The stream race with debrid.
- A native Rust UI with no web view.
- The mpv engine.
- Everything already in one app: files, addons, debrid, Live TV, casting, profiles.

---

## 8. Build plan: detailed specs

Each item lists the goal, UX, technical approach, files, tests and how it's
accepted. **Verify every external API detail against its official docs
before coding**; items marked *(verify)* were not confirmed.

### 0.4: Every source, one library, switching is free

**A2: Jellyfin / Emby**
- UX:
  - Settings > Sources > "Media servers" with Add server: URL, username and password, then a test.
  - Server titles appear in the Library with a server badge and play directly.
  - Progress syncs both ways.
- API (Jellyfin; Emby is nearly identical but uses an `/emby` prefix and `X-Emby-Token`):
  - Sign in with `POST /Users/AuthenticateByName {Username, Pw}` and header
    `Authorization: MediaBrowser Client="Sajilo", Device="<host>", DeviceId="<uuid>", Version="<ver>"`.
    This returns `AccessToken` and `User.Id`. Store the token, never the password.
  - Libraries: `GET /Users/{uid}/Items?Recursive=true&IncludeItemTypes=Movie,Series&Fields=ProviderIds,Path,UserData`.
    Episodes: `GET /Shows/{id}/Episodes?UserId=…&Fields=ProviderIds,UserData`.
  - Map to TMDB through `ProviderIds.Tmdb`, so server titles merge with existing ones (same `tmdb:` id).
  - Direct play: `GET /Videos/{itemId}/stream?static=true&MediaSourceId=…&api_key=<token>`,
    played through `load_direct` like local files.
  - Progress:
    - `POST /Sessions/Playing`, `/Sessions/Playing/Progress` (every ~10 s) and `/Sessions/Playing/Stopped`.
    - Body: `{ItemId, PositionTicks}`. Ticks are 10,000,000 per second.
    - Watched state comes from `UserData.Played` and `PlaybackPositionTicks`.
- Code:
  - A new `crates/torrent/src/mediaserver/{mod,jellyfin}.rs` holds the pure parsers.
  - A new `controller/servers.rs`.
  - `Settings.servers: Vec<Server{kind,url,user_id,token,name}>`.
  - A new `LocalFile`-like record per server video, or generalise `LocalFile`
    with a `Location::{Path, Url}`. That generalisation is preferred, and A5 depends on it.
- Tests: parsers on sample JSON, ticks conversion, and ProviderIds mapping.
- Accept when a Jellyfin library appears, plays, and moving the position in
  Sajilo moves it in Jellyfin's web UI.

**A3: Plex** *(verify)*
- Sign in with a PIN: `POST https://plex.tv/api/v2/pins` (strong=true). The user opens
  `app.plex.tv/auth#?clientID=…&code=…`. Poll `GET /api/v2/pins/{id}` until `authToken`.
- Servers: `GET https://plex.tv/api/v2/resources?includeHttps=1`.
- Libraries: `/library/sections`, then `/library/sections/{id}/all`. Episodes come from `/library/metadata/{id}/allLeaves`.
- Play: the part key URL with `X-Plex-Token`.
- Progress: `/:/timeline?ratingKey=…&state=playing&time=<ms>`. Scrobble with `/:/scrobble`.
- Same code shape as A2.

**A4: WebDAV / network shares**
- SMB/NFS mounted by the OS already work as local folders, so explain that in the UI.
- WebDAV:
  - List with `PROPFIND` (Depth: 1). Parse the XML with `quick-xml` (check `Cargo.lock` first).
  - Feed the names to the existing pure `local::group`.
  - Play over HTTPS with basic auth. mpv accepts `http-header-fields`, or proxy it through `stream_server`.

**A5: One library**
- Badges on cards and in the detail "copies" list: File, Server, Debrid, Torrent.
- A Library filter: All / Your files / Servers / Downloaded / Streaming.
- Best copy when pressing Play: local file > server > downloaded torrent > debrid > new stream.
  Put this in a pure function `planner::best_copy(copies) -> Option<usize>` with tests.

**A6: Switch from Stremio** ★ *(verify against stremio-core's `types/api`)*
- UX:
  - In the welcome wizard and Settings: "Coming from Stremio? Bring your addons and library."
  - Email and password (used once, never stored).
  - A summary: "Imported 14 addons, 212 titles, progress for 57".
- API:
  - `POST https://api.strem.io/api/login {type:"Login", email, password}` returns `result.authKey`.
  - `POST /api/addonCollectionGet {type:"AddonCollectionGet", authKey, update:true}` returns
    `result.addons[]` with `transportUrl` and `manifest`. Install each through the existing addon store, skipping duplicates and Stremio's built-in Cinemeta/Local.
  - `POST /api/datastoreGet {authKey, collection:"libraryItem", ids:[], all:true}` returns items
    `{_id, name, type, poster, removed, temp, state:{timeOffset, duration, video_id, timesWatched, lastWatched}}`.
    - Times are in ms. Skip `removed`.
    - Map the imdb id to TMDB with `/find`.
    - Map `video_id` (`tt…:S:E`) to the `S:E` key.
    - Write `Progress`, merging with `Progress::merge`.
  - Drop the `authKey` after the import.
- Also offer: import a Trakt history (after B2), and import an exported Stremio
  addons list (JSON of `transportUrl`s).
- Tests: parsers on sample JSON, and id and progress mapping.

**A7: Storage meter** ★
- Home strip (small, calm): "Sajilo is using 12.4 GB of your 30 GB limit ·
  saved 41 GB by deleting watched episodes · 210 GB free on disk."
- Add `Library.bytes_freed: u64` (serde default), incremented wherever the planner deletes.
- A new setting, `min_free_gb`: never download when free space would drop
  below it. Pure check in the planner with tests.
- Settings shows the same meter, the limit slider (already `cache_limit_gb`) and "Free up space now".

**A8: Backup and move**
- Export `library.json`, `addons.json` and settings to one `.sajilo-backup` (zip or plain JSON). Tokens and API keys are left out unless a box is ticked.
- Import merges progress (`Progress::merge`) and adds missing titles and addons.

**A9: ~2 s freeze at playback start**
- Use the slow-frame log (it already exists) to find the blocking call on the UI
  thread at start. Likely mpv init or a synchronous property read, a texture
  allocation, or a large snapshot clone.
- Move it off the UI thread, or make it lazy.
- Accept when there is no frame over 50 ms during a start on a MacBook Air.

**A10: Release 0.4.0**
- CHANGELOG, README feature list, version bump, then ask the owner before tagging.

### 0.5: Your history everywhere

**B1: Watch-history log** (do early; year-in-review needs the data)
- `Library.history: Vec<WatchEvent{title, key, at, secs_watched, finished}>`,
  appended in `playback.rs` when a video stops or finishes. Cap at ~50k entries.
- Private session must not record. Profiles keep their own history.

**B2: Trakt**
- The owner registers a Trakt app (decision O1).
- Sign in with the device flow: `POST https://api.trakt.tv/oauth/device/code {client_id}` returns
  `user_code`, `verification_url` and `interval`. Show the code plus a QR code (`qrcode` is already a dependency).
  Poll `POST /oauth/device/token`. Refresh tokens before they expire.
- Headers: `trakt-api-version: 2`, `trakt-api-key: <client_id>`.
- Scrobble: `POST /scrobble/start|pause|stop {movie|episode ids, progress %}`.
  Trakt marks the item watched at ≥80% on stop.
- Sync:
  - `GET /sync/last_activities` decides what changed.
  - `/sync/history` and `/sync/playback` give resume points.
  - Also `/sync/watchlist` and `/sync/ratings`.
  - Two-way, with merge rules in a pure function: newest wins; watched beats unwatched.
- Respect rate limits, and back off on 429 using `Retry-After`.

**B3: Simkl**
- PIN flow: `GET https://api.simkl.com/oauth/pin?client_id=…`, then poll `/oauth/pin/{user_code}`.
- Header: `simkl-api-key`.
- Sync: `/sync/activities`, `/sync/all-items`, `/sync/history` (add and remove).
- Same merge rules as B2. Simkl matters for anime users.

**B4: MDBList** *(verify at docs.mdblist.com)*
- The user pastes an API key (free tier is about 1,000 requests a day).
- Ratings (IMDb, RT critics and audience, Metacritic, Letterboxd, TMDB, Trakt) on title pages, and
  optionally on cards. Cache per title for 7 days to stay under the limit.
- MDBList and Trakt lists as Home rows. They join the existing reorderable Discover rows.

**B5: Calendar + notifications**
- A Calendar page (week and month) from followed series' air dates (data already
  exists in `follow.rs`/Upcoming) and watchlisted films' release dates.
- OS notifications for a new episode out, a downloaded episode ready to watch,
  and a Remind me firing. Use `notify-rust` (check the license and cooldown) or
  the native APIs. There's a setting per notification type.

**B6: Spoiler shield** ★
- A setting, on by default for new users. For unwatched episodes:
  - Replace the still with the show's backdrop, dimmed, plus "Hidden until you watch".
  - Hide the synopsis behind a "Show" click.
  - Hide episode titles optionally.
- Never show "final season" or "finale" labels for shows in progress.
- Files: `ui/episode_tile.rs`, `ui/title_page.rs`, `ui/detail.rs`.

**B7: "Previously on" card** ★
- When resuming a series whose last play was more than 7 days ago, the launch
  screen (`ui/launch.rs`) shows the previous episode's synopsis and a "Watch
  recap" button if the episode has a recap skip segment.
- Pure decision: `planner::show_previously(last_played, now) -> bool`.

**B8: Discord presence** (opt-in)
- Shows "Watching <Show> S1E2". Kids profiles and private session never share it.
- Crate: `discord-rich-presence` (check it). Needs a Discord application id (decision O1).

### 0.6: Smartest sources

**C1: Stream rules engine** ★ (AIOStreams built in)
- Model:
  - `Rules { require: Vec<Cond>, exclude: Vec<Cond>, prefer: Vec<SortKey>, dedupe: bool }`.
  - `Cond` is one of: resolution ≥/≤, HDR/DV, codec, audio (Atmos/DTS/channels), language, size range, release group, cached-on-debrid, seeders ≥, regex on the name.
  - `SortKey` (ordered): cached, resolution, HDR, size, seeders, codec, language, addon.
- It **extends the existing quality profiles** in `streams.rs`; don't replace them.
  Presets: Best quality, Balanced, Small and fast, Data saver.
- It's all pure: `rank(streams, rules) -> Vec<Ranked>` with heavy tests.
- Dedupe across addons by infohash (and by size plus name for HTTP).
- UI: a Rules editor in Settings (simple chips first, advanced regex folded away),
  and in the stream picker a "why this is first" tooltip.

**C2: VPN guard** ★
- Setting: "Only download over …", with a dropdown of network interfaces
  (WireGuard/utun/tun/TAP adapters detected and named).
- Approach:
  - (1) Check whether librqbit 9.x can bind its sockets to an interface or
    address. `librqbit-dualstack-sockets` has a `BindDevice` type *(verify)*. If it can, bind.
  - (2) Whether or not it can, run a watchdog. When the chosen interface is down,
    pause every torrent session and show a banner ("VPN is off: downloads paused"). Resume when it's back.
  - (3) An optional leak check that asks an IP echo service (opt-in, named) and
    compares the result against the IP seen without the VPN.
- Pure state machine in the planner (`vpn_action(state, iface_up) -> Pause|Resume|None`) with tests.

**C3: Scheduler and seeding**
- Download-ahead only within hours the viewer chooses, and pause on metered
  connections (where the OS reports it).
- Seeding: off / until ratio X / for Y hours. The default stays as today.

**C4: Usenet and RAR**
- Easynews: an HTTP search API with basic auth *(verify)*. Results become HTTP candidates in the race.
- TorBox Usenet: through the existing TorBox client *(verify)*.
- RAR: many scene releases are *stored* (uncompressed) RARs. Parse the RAR 4/5
  headers to map byte ranges, and serve the inner video through `stream_server` without extracting. Pure parser with tests.

### 0.7: Anime (D1–D4)

- **D1: AniList and MyAnimeList sync.**
  - AniList: GraphQL `https://graphql.anilist.co`, OAuth, `SaveMediaListEntry(mediaId, progress, status)`.
  - MAL: OAuth2 with PKCE, `PATCH /v2/anime/{id}/my_list_status`.
  - Map ids with an offline id map, e.g. the Fribb/anime-lists JSON *(verify the license)*.
- **D2: AniSkip.** `GET https://api.aniskip.com/v2/skip-times/{malId}/{ep}?types[]=op&types[]=ed&episodeLength=…`
  feeds the existing skip system (`skip.rs`), behind IntroDB.
- **D3: Numbering and dub.** Absolute episode numbering and season mapping (TMDB seasons vs
  anime cours), plus a sub/dub preference per show.
- **D4: Sources.** Anime sources join the race, and Anime4K turns on by default for anime (see E1).
  - Built: no tracker is bundled (Sajilo ships no indexers). A viewer's own anime indexers (Torznab/RSS/JSON) are searched by `AniList` romaji/English names and plain episode numbers, and `[Group] Show - 05` / batch names are matched.

### 0.8: Picture, sound, subtitles (E1–E6)

- **E1: Upscaling presets.**
  - Bundle the Anime4K (MIT) and FSR mpv shaders. Check both licenses.
  - Set them through mpv's `glsl-shaders`.
  - Presets: Off / Sharp / Anime; check the GPU first.
  - *Done:* Off / Sharp (FSR) / Light (CAS) / Anime (Mode A). Use the **2022**
    agyild gist revisions: the 2026 ones call libplacebo-only `linearize()` /
    `NATIVE_CROPPED`, and Sajilo renders through libmpv's OpenGL render API
    (`vo=libmpv`, not `gpu-next`). Never bundle `KrigBilateral` (LGPL-3.0).
- **E2: HDR.**
  - The video is rendered into an egui OpenGL texture (`video.rs`), so true HDR passthrough is unlikely.
  - Do good HDR→SDR tone-mapping instead (`tone-mapping`, `hdr-compute-peak`).
  - Show the HDR or DV badge.
- **E3: Smooth motion.** `video-sync=display-resample` plus an optional `interpolation`.
  Frame-rate matching (switching the display mode) is OS-specific; do it last.
- **E4: Subtitle auto-sync** ★
  - `alass` is **GPL-3.0**, which Sajilo can't use (decision O2).
  - Build our own:
    - Pull the audio with ffmpeg (already used for thumbnails) and run a voice-activity detector (e.g. `webrtc-vad` *(check the license)*).
    - Cross-correlate the speech segments with the subtitle segments to find a constant offset.
    - Optionally fit a linear drift (frame-rate mismatch).
  - Pure maths with tests. One button, "Sync to speech", plus "Auto-sync when a subtitle is off".
- **E5: AI subtitles and translation** ★
  - `whisper-rs` (whisper.cpp, MIT) with a model downloaded on demand. Ask first, show its size, and count it toward storage.
  - Translate any subtitle using the viewer's own DeepL or LibreTranslate key.
  - Built: behind the `whisper` cargo feature (`cargo run -p sajilo --features whisper`, needs CMake). Translation goes to a viewer-run or BYOK LibreTranslate or Ollama address; LibreTranslate (AGPL) is never bundled, and DeepL is not offered.
- **E6: Language-learner mode, badges, external player, extras** ★
  - Language-learner mode builds on the existing second subtitle track: click a word for a translation, keep a saved vocabulary list, and pause at the end of each line.
  - Quality badges.
  - External player option (IINA/VLC: launch it with the stream URL from `stream_server`).
  - Extras from TMDB `/videos`.

### Feels alive (F1–F7, all in 0.8 since 2026-12-25)

- **F1: Command palette** ★ (⌘K / Ctrl+K)
  - Fuzzy search over actions, titles, settings and profiles.
  - The top-bar search already shows a `⌘K` chip, so the palette can grow from it.
  - On Windows and Linux, show Ctrl K.
- **F2: Ambient mode** ★
  - Sample the average colour of the video texture a few times a second (downscale on the GPU) and tint the window around the video.
  - Title pages take their accent colour from the poster's dominant colour, computed once when the artwork is cached.
- **F3: Motion polish.**
  - Shared-element transitions (card → title → player), 150–250 ms ease.
  - Placeholders in the artwork's dominant colour, then fade in. No layout jumps.
- **F4: Speed targets.** Cold start under 1 s, 120 fps budget. Publish the
  time-to-first-frame benchmarks against Stremio and Nuvio.
- **F5: Live TV guide (EPG).**
  - XMLTV from the M3U `url-tvg` header or a chosen URL.
  - A grid guide, plus now/next on channel cards.
- **F6: Year in review and a stats page** ★, from B1's history.
- **F7: Android app** ★ (~~owner asked for it in 0.9, 2026-12-24~~ moved to 0.8 by the owner, 2026-12-25; plan in `docs/v0.8-plan.md`)
  - Rust builds for Android (`aarch64-linux-android`, `x86_64-linux-android`)
    with the NDK and `cargo-ndk`. `crates/torrent` (librqbit, tokio, axum,
    planner, library) should mostly build as is; check each dependency
    builds for Android first.
  - Desktop-only parts need Android versions or a stub: keep-awake,
    media controls, updater, single instance, folder paths (use the app's
    own storage), notifications.
  - Playback: libmpv builds for Android (as mpv-android does), so
    `player.rs` stays; the video surface is an Android `SurfaceView`.
  - UI, decide before starting:
    - (a) egui on Android (eframe with `android-activity`): one codebase,
      but the desktop layout needs touch-sized controls, a phone layout,
      the on-screen keyboard and the back button.
    - **Changed 2026-12-29: Flutter over the Rust core, Android and iPhone, never needing
      the desktop app; see `docs/v0.8-plan.md` Part D.** What was weighed before:
    - (b) **Recommended:** a Kotlin/Jetpack Compose UI over the Rust core
      through UniFFI, keeping the same `Command`/`Snapshot` boundary. It
      feels native, gets Picture-in-Picture, lock-screen controls and the
      Android TV (Leanback) layout for free, and is more work.
  - Ship as a signed APK (GitHub releases, maybe F-Droid); Play Store rules
    on torrent apps are strict, so don't count on it.
  - Battery and data: download only on Wi-Fi by default, stop seeding when
    the app is in the background, and use a foreground service while a
    video plays or downloads.

### 0.10: Everywhere you are (G1–G4)

- **G1: Continue on phone** ★
  - The LAN web player (`cast/web_player.rs`) and its progress sync already exist.
  - Add a "Continue on phone" button that shows a QR code for the current video at the current time.
- **G2: Sync between your own devices** ★
  - Find other Sajilo installs over mDNS (already used for Chromecast) and pair them with a 6-digit code.
  - Exchange progress, watchlist and follows; merge with the existing `Progress::merge`.
- **G3: Clip and share** ★
  - Use ffmpeg (already a dependency at runtime) to cut the last 10–30 s with subtitles burned in, as MP4 or GIF (palettegen).
  - Or copy a `sajilo://` moment link (`deeplink.rs` exists).
- **G4: 10-foot mode.** Full keyboard and controller navigation with big focus rings
  (the focus-ring code is in `ui/access.rs`).

### 0.11: Beta

- Signed and notarised builds; the signing steps exist in `release.yml` and `installer/sign.ps1` but are off.
- Opt-in crash reports.
- Localisation and an accessibility pass.
- A website with the comparison table.

---

## 9. Decisions only the owner can make

- **O1:** Register the Trakt, Simkl and Discord applications under the owner's account
  (the client ids are embedded in an open-source app, which is common practice).
- **O2:** Subtitle sync. Our own MIT implementation (recommended) or GPL `alass`.
  Using alass would make the distributed app GPL.
- **O3:** The Whisper model size to offer (tiny about 75 MB … medium about 1.5 GB).
- **O4:** Which IP echo service the VPN leak check uses (opt-in).
- **O5:** Whether Plex (A3) ships in 0.4 or slips to 0.5.
- **O6:** Usenet scope: Easynews only, or NNTP too.

---

## 10. Ideas not yet scheduled (add yours)

- Watch party (synced playback with friends). A design was written in 0.2 and
  dropped; reconsider after G2, since it shares the sync code.
- A "Tonight" button that picks something from the watchlist that fits the time left before bed.
- Per-show binge settings (skip intro always or never, playback speed, audio language).
- A family dashboard: what kids profiles watched this week.
- Request integration (Jellyseerr/Overseerr) for server owners.
- A menu-bar/tray mini app: Continue watching and Up next without opening the window.

---

## 11. How to edit this file (for every agent)

1. **Never delete** another agent's notes. Mark outdated text ~~struck~~ and
   say why, with your name and the date.
2. Update the §0 status board when you start (`doing (name)`) and finish (`done (commit)`).
3. When you verify an API detail marked *(verify)*, replace the mark with
   "verified <date> <source URL>".
4. Put new ideas in §10 and new decisions in §9, and add your entry to §12.
5. Keep the rules in §3; if you think a rule is wrong, propose a change in §12
   and let the owner decide.

## 12. Agent log

| Date | Agent | What changed |
|---|---|---|
| 2026-12-07 | Claude Opus 5.5 | Wrote this handoff: inventory, architecture, Windows bug leads, specs for 0.4–0.11. Verified that alass is GPL-3.0; librqbit interface binding is unconfirmed. |
| 2026-12-07 | Gemini | W0: Added `logging.rs` (panic hook -> `crash.log` with secret redaction, rolling 5 MB `sajilo.log`, Settings -> Advanced -> About buttons). |
| 2026-12-07 | Gemini | W1: Fixed Windows artwork/thumbnail loading (added `webp` feature to `image`, switched `artwork.rs` to shared `reqwest::Client` on Tokio with `warn!` logging and remote-URL fallback on failure, Windows-safe `.part` rename, shared `artwork::file_uri` normalizing `file://C:/...` across `artwork.rs`, `player_view.rs`, and `title_page.rs`). |
| 2026-12-07 | Gemini | W2: Wrapped `mpv` OpenGL rendering and FBO clears in `GlStateGuard` (FBO, viewport, scissor test/box, blend, active texture), disabled `GL_SCISSOR_TEST` before opaque alpha clear, and called `render.report_swap()`. Verified `player_view::show` early-returns on `video.floating` so controls never draw twice. |
| 2026-12-07 | Gemini | W3: Replaced hardcoded `⌘K` / `⌘V` with platform-aware shortcut helpers (`Ctrl K` / `Ctrl+V` on Windows/Linux), gave the search field room for `Ctrl K`, and added an explicit `access::Named` (`WidgetInfo`) label to the frameless clear-search `Icon::X` button. |
| 2026-12-07 | Gemini | A9: Published live `PlayerState` via `watch::Sender` from `mpv-events`, removed all synchronous `mpv.get_property` calls from `ui/mod.rs`, `ui/player_view.rs`, and `ui/player_menu.rs`, and moved hover `preview.rs` property observation & `loadfile`/`stop` off the UI thread. |
| 2026-12-07 | Gemini | W4: Added `windows-latest` CI job (libmpv + clippy + test + `--self-test`) to `.github/workflows/ci.yml` and implemented `--self-test` in `main.rs`. |
| 2026-12-07 | Gemini | A1: Added "Fix match" pill and TMDB search modal in `ui/detail.rs` (with debounced `SearchTitles` and `pending_open` redirect after `FixMatch`), plus `Shelf::NeedsMatch` and a "Needs a match" filter chip in `ui/library.rs`. |
| 2026-12-07 | Gemini | A6: Added `crates/torrent/src/stremio_import.rs` (Stremio login + `addonCollectionGet` + `datastoreGet`, IMDb->TMDB mapping, `Progress::merge`, immediate `authKey` drop, plus exported JSON URLs), controller commands/snapshot status, and UI in `welcome.rs` and `settings.rs`. |
| 2026-12-07 | Gemini | A7: Added `Library.bytes_freed`, `Settings.min_free_gb`, `planner::has_free_space` guard in `controller/library.rs`, Home storage meter strip in `ui/home.rs`, and `min_free_gb` / "Free up space now" in `ui/settings.rs`. |
| 2026-12-07 | Gemini | C1: Added `Settings.debrid_accounts` with automatic multi-debrid failover in `controller/debrid.rs`, extended `QualityProfile` with `Rules { require, exclude, prefer, dedupe }` and 4 presets (`Best quality`, `Balanced`, `Small and fast`, `Data saver`), added `streams::dedupe` and `Candidate.why_won`, "Top pick" tooltip in `stream_picker.rs`, and rules/backup-debrid UI in `settings.rs`. |
| 2026-12-07 | Gemini | A2: Added `crates/torrent/src/mediaserver/{mod,jellyfin}.rs` (auth, library/episode listing, TMDB `ProviderIds` mapping, ticks conversion, direct play URLs), generalized `LocalFile` with `Location::{Path, Url}`, added `controller/servers.rs` and Media servers UI in `settings.rs`. |
| 2026-12-07 | Gemini | A4: Added `crates/torrent/src/webdav.rs` (`PROPFIND` XML parser via `quick-xml`, authenticated direct-play URLs), `Settings.webdav_shares`, `controller/servers.rs` sync, and WebDAV UI in `settings.rs`. |
| 2026-12-07 | Gemini | A5: Added `planner::CopyKind` and `planner::best_copy`, `TitleView.has_local_file` / `has_server`, and Library source filter (`All / Your files / Servers / Downloaded / Streaming`) + card badges (`File`, `Server`) in `ui/library.rs`. |
| 2026-12-07 | Gemini | Security hygiene: Hardened `logging.rs` to scrub `X-Emby-Token`, `Authorization`, and `http(s)://user:pass@` URL credentials in both `crash.log` and rolling `sajilo.log`. |
| 2026-12-07 | Gemini | B1: Added `Library.history: Vec<WatchEvent>` (capped at 50,000 entries, excluded in private sessions) and recorded stop/finish events for both torrent and direct/server playback in `controller/playback.rs`. |
| 2026-12-07 | Gemini | B2 & B3: Added `crates/torrent/src/trackers/{mod,trakt,simkl}.rs` (pure `merge_progress`, Trakt device OAuth + `/users/settings` limits + 420/429 handling + scrobble, Simkl PIN OAuth + mandatory `/sync/activities`-gated sync), `controller/trackers.rs`, and Settings -> Sources UI with QR code. |
| 2026-12-07 | Gemini | B4: Added `crates/torrent/src/mdblist.rs` (aggregated ratings cached 7 days + custom Home lists), controller wiring in `catalog.rs`/`view.rs`, rating pills in `detail.rs`, and MDBList key + list manager in `settings.rs`. |
| 2026-12-07 | Gemini | A8 & G2: Added `crates/torrent/src/sync_bundle.rs` (`.sajilo-backup` export/merge stripping secrets by default, client-side `ChaCha20-Poly1305` + `PBKDF2` encrypted GitHub Gist sync, and `mDNS` + `axum` 6-digit PIN LAN sync), `controller/backup.rs`, and Settings -> Advanced -> Backup & Sync UI. |
| 2026-12-07 | Gemini | G1: Added a dedicated "Continue on phone" QR handoff button in `player_view.rs` passing `?t=<secs>` to `web_player.rs`, and auto-paused local `mpv` in `controller/cast.rs` when the phone starts playing. |
| 2026-12-07 | Gemini | B6 & B7: Added `Settings.spoiler_shield` (default on) and `Settings.spoiler_hide_titles`, dimmed unwatched episode stills with click-to-reveal synopses in `episode_tile.rs`, added `planner::show_previously` (> 7 days) + unit test, and rendered the "Previously on" recap in `ui/launch.rs`. |
| 2026-12-07 | Gemini | B5: Added `crates/sajilo/src/ui/calendar.rs` (Week/Month Calendar page in sidebar), `crates/torrent/src/notify.rs` (zero-crate OS-native notifications for macOS/Windows/Linux), and opt-in notification toggles in `Settings` (`notify_new_episode`, `notify_ready_download`, `notify_reminders`). |
| 2026-12-07 | Gemini | A3: Added `crates/torrent/src/mediaserver/plex.rs` (`plex.tv` PIN OAuth, resource discovery, library/episode sync, direct play URLs, `/:/timeline` + `/:/scrobble`), wired into `controller/servers.rs` and Settings -> Sources Media servers UI. |
| 2026-12-07 | Gemini | C2: Added `crates/torrent/src/vpn.rs` (`if-addrs` interface discovery, `socks5h://` validation, opt-in `api.ipify.org` IP leak check), `planner::vpn_action` state machine, `librqbit` `bind_device_name` + `ConnectionOptions.proxy_url`, active 3s interface watcher + pause/resume in `controller/vpn.rs`, persistent "VPN is off: downloads paused" banner, and Settings -> Advanced -> VPN Guard UI. |
| 2026-12-07 | Gemini | C3: Added `DownloadSchedule`, `SeedingPolicy` (`Off`/`UntilRatio`/`ForHours`), `Settings.pause_on_metered`, `Download.completed_at`, pure `planner::{in_schedule_window, can_background_download, should_stop_seeding}` (with overnight wrap tests), OS metered-link check in `controller/downloads.rs`, enforcement in `controller/library.rs`, and Settings -> Storage -> Schedule & Seeding UI. |
| 2026-12-07 | Gemini | E4 + SubDL: Added pure-Rust MIT/Apache-2.0 audio-to-subtitle aligner (`crates/torrent/src/subsync.rs`) using `ffmpeg` 16 kHz PCM + `earshot` minGRU VAD + `rustfft` global/windowed cross-correlation + pure-Rust RANSAC (`t' = a*t + b`), **"Sync to speech"** in `player_menu.rs`, and optional BYOK **SubDL** provider (`search_subdl`, `download_url` with `flate2` ZIP extraction) in `subtitles.rs` + Settings -> Sources. |
| 2026-12-07 | Claude | E1–E3: replaced placeholder shaders (which were mislabelled as Anime4K/FSR) with the real upstream files (FSR + CAS 2022 revisions, Anime4K v4.0.1 Mode A), `ShaderPreset::{Off,Sharp,Light,Anime}` with `files()` + tests, best-effort `HDR_OPTIONS`, HDR/HLG/DV badge in `player_view.rs`, and Picture enhancement / Smooth motion rows in `settings.rs`. |
| 2026-12-07 | Claude | D1–D3: `crates/torrent/src/anime/{mod,anilist,mal,aniskip}.rs`:<br>• Pure parts with tests: `is_anime`, `absolute_episode`, `cour_episode`, `map_episode`, `list_update` (forward-only), and a `RateLimiter` at 25 a minute.<br>• `AniList`: implicit grant with a pasted token, plus `find_chain`, which picks the root hit because a live check showed a side-story ONA ranking first for Frieren.<br>• `MyAnimeList`: PKCE `plain` (MAL supports nothing else) with a pasted redirect address.<br>• `controller/anime.rs`: links a title on play; `AniSkip` runs after `IntroDB` (live answer and 404 checked); list updates on finish, skipped in private sessions and kids profiles.<br>• Sub/Dub pills in `detail.rs`; native ASS and an optional Anime4K default for anime; an `AniList`/`MyAnimeList` section in Settings.<br>• **Owner decision:** register `AniList` (redirect `https://anilist.co/api/v2/oauth/pin`) and `MyAnimeList` ("other" app type) client ids and build with `SAJILO_ANILIST_CLIENT_ID` / `SAJILO_MAL_CLIENT_ID`. Until then viewers paste their own.<br>• Still open: pulling list progress from `AniList`/`MyAnimeList` (push only for now), and anime sources in the race (D4). |
| 2026-12-07 | Claude | C4: `crates/torrent/src/rar.rs`, own MIT parser (no `unrar`): reads stored RAR 4/5 headers into `Segment { volume_idx, volume_offset, virtual_start, len }`, with tests on synthetic multi-volume sets. Compressed and encrypted sets are refused.<br>• `stream_server.rs`: a first volume (`.rar`, `.part1.rar`) is served as the joined inner video with `Range`. The layout is cached per torrent and file, and slices are copied through a `duplex` pipe.<br>• `episode::is_playable_video` accepts first volumes; `Engine::select_files` pulls in the whole volume set.<br>• `usenet.rs`: Newznab `application/x-nzb` results become `Source::Usenet`. `TorBox` `checkcached` uses the MD5 of the NZB link (own RFC 1321 MD5, test vectors), then `createusenetdownload` (`add_only_if_cached`, hand-built multipart, so no new crate), then `mylist`, then `requestdl`. It races alongside the torrents (`LoadingRace.service_pending`) and is removed through `controlusenetdownload`.<br>• Usenet results are hidden without a `TorBox` account. Not tested against a live `TorBox` account (none available). |
| 2026-12-07 | Claude | E5: `crates/torrent/src/transcribe.rs` + `controller/whisper.rs`.<br>• `whisper-rs` 0.16 is optional behind the `whisper` feature (Metal on macOS, Vulkan elsewhere, no CUDA). It needs CMake, so default builds and CI don't pull it in; the menu then says the build has no speech-to-text. **License note:** `whisper-rs` is Unlicense (public-domain dedication) and whisper.cpp is MIT. Treated as permissive, like the Unlicense Anime4K shaders; owner may veto.<br>• Models (`ggml-large-v3-turbo-q5_0.bin`, 574 MB, or `ggml-small.bin`, 488 MB) download from Hugging Face only on a click in Settings -> Subtitles, with the size on the button, to `data_dir/models`, and count in both storage meters.<br>• Player menu -> Subtitle timing: "Spoken language", "English" (Whisper translate mode), and "Make subtitles in {target}" through a viewer-set LibreTranslate or Ollama URL (`Settings.translator`, `api_key` redacted in logs and stripped from sync bundles). Audio is read with `ffmpeg` in 5-minute chunks.<br>• Pure parts tested (SRT, request/response parsing, model table). The feature build compiles and passes clippy, but transcription was not run against a real model. |
| 2026-12-07 | Claude | D4: anime releases join the race through the viewer's own indexers (nothing bundled).<br>• `Cour.names` stores `AniList` romaji and English titles (`title { romaji english }`). Links stored before this have no names and are looked up again.<br>• `anime::release_numbering` (pure, tested) gives `(name, number)` pairs: the TMDB name and the first entry's names with the absolute number, and the holding entry's names with its own number.<br>• `streams::Target.anime` adds searches such as `Sousou no Frieren 2nd Season 03`. Anime films also search Torznab 5070 (TV/Anime).<br>• `fits` reads `- 05`, `- 05v2`, `Ep 05` and batches `(01-12)` / `01 ~ 12`, rejects `05.5` recaps, and compares season markers (`S2`, `2nd Season`), so `Show - 03` is not `Show 2nd Season - 03`.<br>• The link is now looked up when a search starts, not only on play. The very first search of a new anime runs before the names arrive, so it matches by the TMDB name only. |
| 2026-12-07 | Claude | UI pass from owner screenshots plus air times.<br>• `calendar.rs`: the week is an agenda (`date_badge`, `episode_card`); the month grid places cells at exact positions so it always fits, with "+N more".<br>• `metadata::tvmaze_airstamps` (`/lookup/shows?imdb=` then `/shows/{id}/episodes`), `EpisodeMeta.airstamp`, kept across `merge_details`; Stremio `released` is used when not midnight UTC. Followed series refresh once per session (`Controller.timed`) to fetch them. `calendar::today` is now the viewer's local date; `UpcomingView.time` is local clock time.<br>• `Action::OpenEpisode` opens a title focused on that episode.<br>• Search: `Filter` (kind + order, tested); person rows use `carousel::show_from` with a gap.<br>• Downloads row height and progress bar placement; Live TV filter field; Home upcoming cards; Settings `stacked_row`; Continue ✕ hover; `stop_playing` before a new launch; phone QR frozen while shown (`steady_url`). |
| 2026-12-12 | Claude | Freeze on 8 GB Macs: UI stalls were page faults under memory pressure (app ~1.1 GB, swap ~8 GB used).<br>• `artwork.rs`: images over 1280 px are shrunk on download and once per cache folder (`.shrunk-1280` marker); `loaded_bytes` sums egui's loaders.<br>• `ui/mod.rs`: every 2 s, over 256 MB of loaded images calls `forget_all_images` (once per screen).<br>• S0 remainder: `PlayRecord.metadata_ms`, `failovers`.<br>• Debug builds from the USB drive are much heavier; use `cargo run --release -p sajilo` day to day. |
| 2026-12-12 | Claude | Release 0.5.0, with demo fixes.<br>• `artwork::path_for` takes the extension from the URL path (Wikipedia links end in `?utm_source=en.wikipedia.org`); an unknown type gets no extension, so egui reads it from the bytes. `drop_unreadable` deletes old `.img` files at startup.<br>• `subtitles::bundled_rank` (tested) orders a torrent's subtitle files by the viewer's languages before `sub-files`, since mpv turns on the first.<br>• The status bar says "TMDB Synced" only with a key (user's or built-in `SAJILO_TMDB_KEY`); local builds have no built-in key unless that env var is set.<br>• A film's stream-picker heading is "Streams".<br>• One Sintel piece failed its hash check in the demo; no failures in the owner's logs. Watch whether it recurs with the urgent window. |
| 2026-12-12 | Claude | v0.6 step 1–2 (see `docs/v0.6-plan.md`).<br>• `library::choices` (tested): `Autoplay`, `Spoilers`, `Ahead` map one picker onto the old fields, so saved settings keep working.<br>• `ui/settings_index.rs` (tested): one `ENTRIES` table (tab, title, synonyms, basic/Advanced, Settings or player) drives the tabs, the Advanced fold-outs, Settings search (word-prefix scoring, `did_you_mean`) and the ⌘K settings pills (`Action::OpenSettings`).<br>• `settings.rs::draw` has one arm per `Id`; a new setting needs an entry plus an arm.<br>• `hover_previews` is unused; its row is gone, the field stays for old files. |
| 2026-12-12 | Claude | v0.6 first run, player menu, Mac menu bar.<br>• `ui/welcome.rs`: one page (subtitle language, one source card); `finish()` sets the defaults.<br>• Player menu Picture page holds enhancement and smooth motion, a Sound page holds loudness and audio sync (`player_view::Picture`, `PlayerAction::SetPicture`).<br>• mpv `subs-fallback=no`.<br>• `menubar.rs`: muda (macOS only) builds Sajilo/File/View/Playback/Window/Help; clicks go through a channel to `menubar::take()`, handled in `ui::App::menu_command`. Menus carry only ⌘, ⌘Q ⌘N ⌘K ⌃⌘F, since menu shortcuts take keys before egui. |
| 2026-12-13 | Claude | Stremio import, notifications, deleting what plays, small fixes.<br>• `addon::from_json`/`from_value` drop nulls before parsing (Stremio sends `null` for many fields). `stremio_import::read_collection` keeps each add-on separately: a bad manifest is refetched from its URL or listed as skipped, so one odd add-on never sinks the rest. `flaggedWatched` counts as watched.<br>• `notify.rs`: native `UNUserNotificationCenter` on macOS when running from the app bundle (delegate shows banners while in front), osascript otherwise. Notifications default on (`apply_notify_defaults`, once); finished downloads notify via `planner::just_finished`; Settings has a test button.<br>• `remove_title`/`remove_show` stop the player first when it plays what is removed (audio kept going in the mini player).<br>• Seasons switch to a dropdown when the pills don't fit.<br>• `ui/scroll_lock.rs` (tested), via `App::raw_input_hook`: one scroll axis per gesture, app-wide; replaced the carousel-only lock.<br>• Download folder shown with Change… / Show in Finder on the first run, Downloads and Settings; Linux default `~/Videos/Sajilo`.<br>• Release builds a `.dmg`; README leads with installers; `scripts/install.{sh,ps1}` skip the quarantine prompts. Free Windows signing: SignPath Foundation (owner must apply).<br>• Next: Home/Calendar/Following/Library redesign (design canvas shared with owner). |
| 2026-12-13 | Claude | Light/dark switch.<br>• Theme colours are now functions (`theme::bg()`, `text()`, `muted()`…) reading one `AtomicBool` set by `theme::apply(ctx, compact, light)`; `ACCENT`, `ACCENT_DEEP`, `GOOD_DEEP` stay consts (same in both).<br>• `theme::wash(alpha)` replaces faint `from_white_alpha` tints on plain backgrounds; white/black over artwork stays as is.<br>• `Settings.light_theme` (default false), toggled by the toolbar sun/moon button, `Action::ToggleAppearance`, and the Mac View menu.<br>• New colours must use the theme functions, never raw dark-only values. |
| 2026-12-13 | Claude | Home redesign and update relaunch fix.<br>• `home.rs`: stats row, hero (`continue_card` + red `next_card`, side by side at ≥ 900 px), `up_next` rose panel, `coming_up` one card per show (`per_show`). Pure helpers tested: `per_show`, `next_to_air`, `countdown`, `weekday_letter`, `badge_for`, `columns_for`.<br>• `UpcomingView.airstamp` added for the countdown; `Action::Go(Screen)` for in-page navigation.<br>• `theme`: `Size::Hero` (52 px), `dot_line`, `rose_panel`, `two_tone`, `two_tone_in`.<br>• Updater: `single_instance::release` removes the lock before `Installed::relaunch`, so the new version opens its own window instead of forwarding to the closing copy. |
| 2026-12-13 | Claude | Calendar, Following and Library redesign.<br>• `calendar.rs`: Agenda/Week/Month tabs; week as 7 columns (rows below `COLUMN_MIN` width); red `next_aside` with countdown and clickable `mini_month` (≥ `ASIDE_FROM` px).<br>• New `following.rs` replaces the Following shelf: `standing()` (New/Airing/NoDate from `snap.upcoming`), filter tabs, cards with play button; unfollow in the context menu.<br>• `library.rs`: two-tone header, `big_stat`, shelf tabs, Surprise me → `pick_banner`.<br>• `theme::big_stat`; `segmented_tabs` uses 15 px text at ≥ 40 px height. |
| 2026-12-13 | Claude | Settings, v0.6 plan item 1 finished.<br>• `library::choices`: `IntroSkip` (Off / Show a button / Automatically; new `Settings.skip_button`, default true) and `InterfaceSize` (Compact folded in), both tested. `VideoView.skip` replaces `auto_skip`.<br>• `settings_index::copy_tab` (tested) backs "Reset … to defaults" with Undo (10 s); it never touches sources, accounts, the download folder or VPN/proxy.<br>• Sources tab opens with status cards (`SOURCES`, `source_status`) and Add a source; the picked card's block opens below.<br>• Space used + limit are one entry (`Id::SpaceUsed`); `Id::SpaceLimit` and `Id::Compact` are gone. Find missing subtitles and About moved to Advanced (19 rows shown).<br>• TMDB key shows "Built in" when `metadata::tmdb_key("")` has one.<br>• Live TV country, Discover rows and LAN-on-cast already live where they're used.<br>• Next: player menu groups and per-title memory; release 0.6.0 when the owner says. |
| 2026-12-17 | Claude | v0.6 plan items 2, 4 and 6.<br>• `library::look` (tested): `Look { fit, shader, smooth, blend, loudness }` with `of`/`apply` onto the old Settings fields; `Title.look` (own look, else the default) via `Library::look_for`; `Title.speed` via `remembered_speed`/`start_speed`.<br>• `Command::SetLook` mirrors `SetSubtitleStyle`; `Snapshot.look`/`look_own`. `Controller::apply_look` (was `apply_video_settings`) also applies loudness and speed, at every play start and on Live TV (title-less: default look, 1×).<br>• `PlayerEvent::Speed` is recorded for the title once the file settles (`on_speed`), like the delays.<br>• `Player::level_loudness` removes before adding, so repeating it is safe.<br>• UI: `player_view::Picture` is now `Look`; `PlayerAction::SetLook` replaces `SetFit`/`SetPicture`; Picture and Sound pages end with "Only for this title" (`scope_switch`).<br>• Tests: `settings_index` — no jargon (Torznab, SOCKS, mpv, JSON…) in rows shown by default; titles in sentence case. `theme` — WCAG AA (4.5:1) for text, muted and status colours on every background in both palettes (thread-local `FORCE_LIGHT` override); the light palette's muted and status colours were darkened to pass.<br>• Known: white on `ACCENT` buttons is ~3.9:1 (AA for large text only). |
| 2026-12-17 | Claude | v0.6 plan items 3 and 4 (rest).<br>• `ui::error_fix` (tested): error toasts get one fix button (open the matching setting, or go to Downloads / Live TV); every settings fix must find a row in `settings_index`.<br>• Empty states with a next step: Downloads (Browse series), stream picker (Open sources), Genre (Try again).<br>• `theme` ratchet test: raw `Color32::from_rgb(` (≤14) and literal `corner_radius(` (≤47) outside `theme.rs` may only go down. |
| 2026-12-25 | Claude | Wrote `docs/v0.8-plan.md`: lighter core, platform boundary, Android phone preview (moved from 0.9 by the owner), command palette. The owner then put ambient, TV guide, year in review, clips, 10-foot mode, E6 and Android TV in 0.8 too (Part F).<br>• Bug pass from the owner's log: `tools::command`/`tools::quiet` start every helper program (a test forbids bare `ffmpeg`), `try_increase_nofile_limit` in `Engine::start_with_vpn`, `peer_left_early` in the vendored librqbit, `discovery::home_address` (pure, tested) picks the LAN address and `LanServer::addr()` looks it up each time.<br>• `sajilo.local` and its mDNS announcement removed on the owner's request: it never worked from their other devices. |
| 2026-12-25 | Claude | 0.7.2: shared buttons keep their padding in popups (`theme::Btn`; egui's menu style cuts it to 2 px), the unused hover-preview player removed (`preview.rs`), slow-frame log now gives CPU time (`stats::thread_cpu`), Rust pinned to 1.101.0 in `rust-toolchain.toml`, and the release workflow can be run by hand to test packaging without publishing.<br>• Researched competitors, viewers' complaints, performance and few-seeder streaming; requirements in `docs/v0.8-plan.md` Part S, built first in 0.8. |
| 2026-12-25 | Claude | 0.8 started. The owner moved every later plan into it (Part G).<br>• `ui/splash.rs`: the opening over Home, credit in Settings.<br>• `remote.rs`: the interface's only way to order mpv about; never blocks. Read state from `PlayerState`. |
| 2026-12-25 | Claude | 0.7.2, owner's requests:<br>• Loading screen rebuilt (`ui/launch.rs`): the logo fills up as the video loads. `Metadata.logo_url` comes from TMDB's `images` or an add-on's `logo`; `Controller::find_logo` looks it up for titles saved without one.<br>• Automatic switching waits longer (`planner::stall_timeout`, `switch_on_freeze`): 60 s with a peer, 30 s without, 120 s for a freeze that still gets data.<br>• Search boxes fill their row. |
| 2026-12-25 | Claude Opus 5.6 | Feature test, first two rounds (table in `docs/v0.8-plan.md`, "Feature test").<br>• **Torrent ids**: librqbit's JSON store gave torrents added side by side the same id (and answered the second with the first one's handle), and gave ids out again after a delete; discarding a race loser then deleted the playing torrent. `unused_id` in the vendored `session.rs` never repeats one, `Speculative` counts holders whichever reports first, and `reload_dropped` adds a torrent again when the session lost it. Fixed in 0.7.2 too.<br>• Trackers, media servers, WebDAV, MDBList, anime lists, subtitles: see the changelog.<br>• `sync_merge.rs`: merging of backups (titles by shared ids, per profile, settings still at their default). `export_bundle` drops server files: their URLs hold tokens.<br>• `indexer::origins`: links to the viewer's own indexers may be local.<br>• Trakt moves its sign-in to `auth.trakt.tv` on 2027-02-01; the device flow still uses `api.trakt.tv`. |
| 2026-12-25 | Claude | 0.8 casting (`controller/cast.rs`, `CastJob`).<br>• The cast is separate from the player: a source (`Download` or `Direct`), its own place, subtitles and next episode, saved under the profile that cast. `cast_covers_player` decides whether the player shows the remote; otherwise it sits in the bottom bar.<br>• `cast/subtitle.rs` (tested) picks what the TV gets; `stream_server` serves `/media/…` (own files, relayed links) and one caption file per choice.<br>• A refused seek is not a failed cast. Chromecast can load again without ending the session.<br>• `lid_hold.rs`: macOS clamshell hold through a helper copy (`--hold-lid`), `systemd-inhibit` on Linux, nothing on Windows. Not yet proven with a real lid.<br>• Still open: volume on the remote; a torrent reload during a cast breaks the TV's link. |
| 2026-12-25 | Claude | Movies, series and Live TV kept apart, and search rebuilt.<br>• `library::kind_of`: one main video with small unnumbered clips is a Movie; `film_file`, `planner::film_only`, and extras under their own file keys. Ask a title's `TitleKind`, never its number of files.<br>• `search.rs` in the core (tested): `Ask::read` finds years, kind and genre in what was typed; `score` ranks library and online together; `discovery::search` retries looser when nothing answers.<br>• `ui/filters.rs`: one filter bar for search and genre pages. |
| 2026-12-25 | Claude | 0.8: slow torrents, player feel, casting on a real TV.<br>• `controller/pace.rs`: the wait worked out each second (`planner::wait_to_finish`), playback held and resumed, `streams::lighter`, and leaving a version before a piece nobody has (`Engine::missing_from_everyone`, vendored `first_unavailable`). `planner::falls_behind` pauses other downloads. Card in `player_view/pace.rs`.<br>• Vendored `reconnect_wait`: known peers retried within 30 s while a stream has few.<br>• `player_view/feel.rs`: notes for keys, hold for 2×, growing jumps, undo with U.<br>• Casting: the owner's Samsung TV refuses to seek until it plays, so `on_cast_position` asks again (`JUMP_TRIES`). TV volume over `RenderingControl` / `SET_VOLUME`, one order at a time (`VolumeLink`). Errors in plain words; the raw ones go to the log.<br>• `Progress::merge`: an undated place no longer loses to an empty one. |
| 2026-12-25 | Claude | 0.8: casting on long films and busy TVs.<br>• `read_ahead.rs`: a task reads 1 MB blocks for TVs and phones and keeps up to 24 ready (3 while downloading); reads over 1 s are logged as "slow read of a video for a device". Reported as loading during a finished film; the shared USB drive is the likely cause, not proven.<br>• `cast/orders.rs`: DLNA starts and stops go one at a time, wait for the last video to stop, retry a refusal 6 times, and a newer order ends an older one. `CastJob::starting` ignores the TV's state meanwhile.<br>• Once the TV has reached the start point (`CastJob::there`), a jump from its own remote is left alone.<br>• `dlna::FEATURES` (`DLNA.ORG_OP=01`) goes in the metadata and headers: the owner's Samsung listed only Pause and Stop without it. Resuming and jumping confirmed on it by the owner.<br>• The cast bar shows on every page unless the player itself is the remote. |
| 2026-12-25 | Claude | 0.8: ⌘K box, free films, player memory.<br>• `ui/palette.rs`: `find` ranks titles, pages, switches and settings; drawn before the player reads keys. On a Mac the menu item takes ⌘K and sets `OPEN_PALETTE`.<br>• `ui/free_films.rs`: Blender films as a hand-picked stream, on the welcome page and the empty Home.<br>• mpv `cache-secs` 90 (`player.rs`).<br>• `ui/history.rs`: every page change goes through `visit`, so Back can't miss one; `opened` keeps the cards to reload a title's details.<br>• `ui/detail/peek.rs`: a title's details over the page.<br>• `library/journal.rs`: while a video plays its place goes to `positions.jsonl`, a line every 4 s; the library file is written when something else changes, or every 5 minutes. Use `note_place`, not `dirty`, for a moving position. |
| 2026-12-25 | Claude | 0.8: the features moved in from later versions.<br>• Core: `iptv/epg.rs` (XMLTV), `review.rs`, `clip.rs` (mpv's encoder; `start`/`length` must be text), `words.rs`, `discord.rs` (local socket), `streams::quality_badges`, `discovery::extras_of`. `Shared<T>` parts of the snapshot are rebuilt only when dirty.<br>• App: `gamepad.rs` (`gilrs`), `ui/big_screen.rs`, `ui/access.rs` (arrow keys on every page), `ui/flight.rs`, `ui/tv_guide.rs`, `ui/review.rs`, `player_view/{ambient,clip,learn,outside}.rs`.<br>• `ui/i18n.rs`: the English text is the key, `t("Play")`; shared helpers (`row`, `section_header`, `switch_row`, `Btn`…) translate by themselves, so pass them English. Add a language as `assets/lang/<code>.tsv`.<br>• `artwork::drop_unused`: over the image budget, the half unused for longest goes, not all. |
| 2026-12-25 | Claude | 0.8: full-screen glide and the rest of the Nepali.<br>• `player_view/glide.rs`: while the texture is still the old place's size, only the film's part of it is drawn, at its own shape (`placed`); `VideoFrame::box_shade` fades the black box as the page's backdrop fades in. macOS's own window zoom is not ours and was not measured.<br>• `theme::on_dark` for text on dark chips; `rounded_gradient` is one mesh (pieces showed a seam).<br>• `ne.tsv` covers the settings' descriptions; settings search and ⌘K match translated names too. |
| 2026-12-25 | Claude | 0.8: watch party card, switches in the player menu.<br>• `together.rs::pick_card`: "Start party" fades in where the playing card's last line fades out.<br>• `theme::rose_panel` is one rounded mesh (`paint::rounded_sideways`); `theme::progress_on_card` has a track for the light look.<br>• `switch_row` for on/off settings, `menu_row` only for one of several.<br>• About 100 more texts go through `t`. |
| 2026-12-25 | Claude | 0.8: one set of corners and colours, plain errors, dialogs by keyboard.<br>• Corners: `theme::RADIUS_PANEL` 4 (Home's and Following's wide panels, square on purpose), `XS` 6, `SM` 8, `MD` 10, `LG` 14, `XL` 18. Only pills, dots and hairlines set their own. Dark overlays: `theme::scrim`, `theme::glass`, `theme::PLAYER_PANEL`.<br>• `torrent::plain::why` / `cause`: every error shown on screen goes through one of them; the full text goes to the log only.<br>• `theme::play_mark` + `play_room` for a play sign beside text; don't write the icon with a fixed gap.<br>• `access::start_somewhere` starts in the open dialog or menu (`on_top`); notes that float over the page are listed in `NOTES`.<br>• `big_screen::zoom` holds a large interface size back below `LEAST_WINDOW` points. |
| 2026-12-25 | Claude | 0.8: plain version choices, year in review, subtitles that stay.<br>• `ui/stream_picker.rs`: `choices` gives the best pick and one per quality as cards; the old list with filters is `every_version`, behind "See all versions". `streams::size_in` reads a size out of an add-on's text.<br>• `review.rs`: `whole_history` adds videos known only from saved progress, and caps a sitting at the video's length (old versions counted time on pause). `ui/review.rs`: `card` (hero and tiles) is what "Save as picture" saves.<br>• Subtitles found online are kept in `subtitles/kept/` and come back without a search or a note (`controller/auto_subtitles.rs`); not in private sessions.<br>• `theme::note` for a paragraph set in from the side: `add_space` in a wrapping row moves only its first line. |
| 2026-12-26 | Claude | 0.8: Stats, Undo, and starts that reuse work (Part H of the plan).<br>• `review.rs` `Period`/`Step`: days, a year or everything; `ui/review.rs` fills the width.<br>• `controller/undo.rs`: a removal waits 21 s for its notice; `Undo::Last` also takes back "watched" and "Not interested".<br>• `video.rs` draws with its own `Painter` over `libmpv2_sys`, with `BLOCK_FOR_TARGET_TIME` 0.<br>• Races: `planner::race_room`/`race_lost`, `refill_race`; a silent source stays in while others join.<br>• Play reuses the page's list (`listed_streams`, fresh for 10 min) and the warm-up (`Promoted`, `Adopted`): its torrents go into the race, its second source becomes the standby, its search answers for the viewer's.<br>• `debrid.rs` `WarmLink`: a link for the best version once the page's streams are in, never on hover.<br>• `direct_watch.rs` + `planner::direct_stall`: 20 s of silence while the viewer waits: reload, fresh link, next version.<br>• `play_log.rs`: one "play to first picture" line per play with each step; seeks over 400 ms are logged.<br>• vendored librqbit: `requeue_missing` (#773), `request_window` (#687). |
| 2026-12-26 | Claude | 0.8.0 release.<br>• README pictures retaken with a demo library of open and public-domain films, never a real one: a throwaway build takes them itself (`Context::request_screenshot`, and `RequestPaintWhileHidden` so it works behind other windows).<br>• Found that way: a long download folder drawn over its text (`settings/mod.rs`, now `truncate`), and "0 episodes" for no limit (`stepper` takes a word for zero).<br>• Copy a new build to a new file: macOS hangs a program whose file was overwritten after it ran. |
| 2026-12-26 | Claude | 0.8.1, two Mac fixes.<br>• `assets/sajilo.icns`, drawn by `app_icon::rgba` at margin 0.09, goes into the bundle with `CFBundleIconFile`: no Mac version before had an icon file.<br>• `notify.rs`: no AppleScript fallback, whose notifications opened Script Editor.<br>• Every release needs all three systems' packages: the updater, `install.ps1` and the website read only the latest release. |
| 2026-12-26 | Claude | 0.8.2 release.<br>• Live TV: giving up on a slow channel, or closing one, now stops the player (`Controller::silence_player`); before, it started later as sound with nothing on screen. A channel's last feed gets 25 s.<br>• Windows: `jiff` had no time zone data there, so local times were UTC; feature `tzdb-bundle-platform` (test `calendar::tests::time_zones_are_known`).<br>• Download buttons: `Download::asked` holds files the viewer asked for in a torrent already added; `Controller::not_coming` finds those neither here nor on their way.<br>• Offline picker: `ui/detail/choose.rs` sends `Command::DownloadChosen`; episodes already watched can't be ticked, since cleanup would remove them.<br>• Audio button: `audio.rs`, `controller/audio.rs`, `ui/detail/audio.rs`.<br>• Every control in a row is `CONTROL_H` (40) high: `ui/theme/controls.rs`.<br>• Adding cards: `ui/home/adding.rs`; removing a title or `Command::StopAdding` drops what was still being added (`Controller::stop_adding`).<br>• Vendored librqbit: `opened_file.rs` holds its lock only to take the file handle, so a pause doesn't wait for a write on a slow drive. Found by reading the code after 5–7 s `tick: swarms` in the log; not yet measured in real use.<br>• Vendored librqbit: `storage/filesystem/late.rs`. On drives without sparse files (exFAT, FAT) a write far past the filled part is held in memory (at most 96 MB) and the gap is filled by a thread in 16 MB steps; the piece map isn't written while anything is held. Measured on the owner's USB drive before: 11.6 s for 1 MB at the end of a 1.8 GB file.<br>• `Controller::settle_start` ends the start-up race of a video that has ended, however it ended; the bottom bar and full screen depend on it.<br>• Search: titles called what was typed come before people (`ui/search.rs`, `is_called`), one-line heading.<br>• Open: `DeleteDownload` took up to 3.3 s five times, cause not looked into. |
| 2026-12-29 | Claude | Fixes after 0.8.2 (unreleased).<br>• The owner's "crash" on 27 December: the USB drive failed for some seconds. mpv read the finished file directly, reported its end 20 minutes in, and `planner::is_real_end` trusted any complete file, so episode 2 began; 3 s later a write failed with EIO and the torrent stopped. Now `is_real_end` goes by the position, a reload reads through the stream server, and the vendored librqbit tries EIO again for 6 s (`hiccup.rs`).<br>• `Controller::copy_here`: Play and Find Streams use the copy here when `planner::starts_from_here`.<br>• `ui/queue.rs`: `whole_series` and `next_episode` join all torrents of a title. `copy_of` finds an episode's copy in any of them, so a press in the panel is a plain `Play`.<br>• `ui/app_menu.rs`: the sidebar slides over the player's page from the ☰ button, which stays in the same spot to close it (`app_menu_at`), in place of the logo.<br>• Full screen: `Motion::leaves_page` keeps the player page laid out behind the growing video; it used to turn into the page with the sidebar.<br>• `stream_picker.rs`: each quality card opens a list of its streams.<br>• Linux: `app_id` "sajilo", icons in `~/.local/share/icons/hicolor`, F11. Not yet seen on a real Linux desktop.<br>• Original language: `audio::unasked` gives the languages wanted when none was chosen, so `in_chosen_audio` drops dubs from races, `ahead_in_audio` from fetching ahead, and `languages_for` asks mpv for the original track. A copy already here still plays in any language.<br>• `EpisodeMeta::coming`: the day an unreleased episode comes out. `find_air_times` asks TVmaze once for each opened series still airing; `set_airstamp` also corrects `aired`.<br>• `ui/search_bar.rs`: the search box is in the middle of the top bar (gone from the sidebar). `place` puts it between the bar's two ends or gives way to a magnifier button; `search_keys` handles `/` and Escape, before the page's own Escape.<br>• `ui/theme/feel.rs`: small movements shared by every page (`sink` while held, `pop` when switched on, `lift`, `fresh`), done by transforming shapes already painted. All of them stop with Reduce motion; new controls should use these.<br>• Full screen has no backdrop fade any more: the video's own black box grows over the page. The controls stay hidden after landing until the mouse moves (`still_since_landing`).<br>• The owner's rule for movement: hovering may change colour, but text and icons only move on a click.<br>• Light look everywhere: use `theme::ink(alpha)` / `theme::veil(alpha)` instead of white and black on anything that is not over a picture or video. `theme::over_video` forces the dark look for the controls over the video; `theme::in_page_look` turns it off again for menus and sheets opened from them (`menus.rs` `Menu`). The loading screen and text over artwork stay dark on purpose.<br>• Top bar: no Home button and no "Series /"; the closed search box is always exactly in the middle (`search_bar::place`), names are cut short for it (`path_room`), and it becomes a button when under 120 points fit. |
| 2026-12-29 | Claude | Player menus, the browser player, full screen (unreleased).<br>• `ui/player_menu.rs`: subtitles and audio are two tabs of one menu; settings has three groups. `ui/speed_page.rs` is the speed page. `theme::player_panel` is about 94 % solid on purpose: see-through menus over video are what viewers complain about.<br>• `home/routes/subs.rs` (tested): `/api/subs/{key}` lists and searches a video's subtitle files for a device, `/api/skip/{key}` gives intros. The search is shared with the desktop: `subtitles::search_everywhere`. The page draws subtitles itself, at absolute times.<br>• `home/hls.rs`: ffmpeg starts at the keyframe before the place asked for (`keyframe_before`, plus 0.2 s, as it seeks a little early). With `-c:v copy` the picture began earlier than the sound, and subtitles were off.<br>• `StreamServer::pair_url` no longer carries a place: the phone goes on from the profile's saved one, which is at most a few seconds old, and the code stays the same while it is scanned.<br>• The black frame on the way to full screen was egui's: an `Area` is hidden the first time it shows, so the video's layer is now made ahead, empty (`frame.rs`). Found by filming the app's own windows with ScreenCaptureKit at 60 frames a second and looking for a dip in brightness; do that again before blaming mpv or macOS.<br>• With `SAJILO_DATA_DIR` the window's size is kept in that folder too.<br>• Watched marks and My list on devices: `home/routes/marks.rs` changes the catalog at once and reports to the controller (`HomeReport::Marked`, `Listed`); the active profile goes through the same code as the desktop, others through `Library::{set_watched_as, set_saved_watchlist}`. hls.js 1.7.5 (light) is built in at `home/web/hls.light.min.js` and served as `/hls.js`; change the version in `app.js` when replacing it, as browsers keep it.<br>• Still missing in the browser compared with the desktop: following, managing and removing downloads, settings, subtitles that are pictures (PGS).<br>• Full screen on a Mac: `full_screen.rs` adds `customWindowsToEnterFullScreenForWindow:` and its three companions to winit's window delegate, so the window itself grows (0.28 s) and draws all the way. macOS's own fade was dim for 500 ms on film. `window.rs` `Zoom` keeps the page as it was until the size first changes. The video's `Area` must keep `.fade_in(false)`: over black, egui's fade is a dark flash. Check with a film of the screen, not with screenshots. |
| 2026-12-29 | Claude | Changing from one video to another (unreleased).<br>• `launch.rs`: the loading screen ends only when mpv shows a file opened after Play (`Launch::follow`, tested). It used to end while the old video still played, which left that video's frame or an empty page.<br>• `frame.rs`: until then `active` is off, so the old video is in no player, page or mini. mpv is still drawn, as it waits for its pictures to be taken; `VideoSurface::draw_again` redraws at the change.<br>• `player_page_show` gives every video a player's page, also ones with no torrent (`now_playing_direct`).<br>• Controller: `PlayStream` and a `Play` of a torrent still loading stop what plays first.<br>• `cancelled_launch` (a called-off start that still arrives is stopped) used to stop whatever was asked for next; not while a launch or `awaiting_play` is up.<br>• `stream_picker.rs`: "Ready on this computer" only for a whole copy (`part_here`), else how much is here. |
| 2026-12-29 | Claude | Linked devices and the phone app (unreleased; see `docs/v0.8-plan.md` Part D).<br>• `linked.rs`: the code, the sealed `Meet` two devices exchange over HTTP on port 47626, and finding a device again. `link_pin.rs`: linking by a six-digit PIN. The device typing it asks every address of its /24 on 47626 and 47627 at `/linked/pin`; SPAKE2 turns the PIN into a key, and the code comes back sealed with it. Five questions per PIN, ten minutes; other subnets are not searched, so the QR code stays. `device_sync.rs`: the ledger that decides which change is newer. `controller/linked.rs`: what is done with it.<br>• Carrying on: the device taking over is given the other as its first peer (`Engine::introduce`), so the video comes over the Wi-Fi and goes on from everyone else once that device is off. `library::Origin` keeps the torrent, file and best peers of what was watched, and is synced.<br>• Not covered: the viewer's own files and direct links; devices away from home.<br>• Phone: a build without `SAJILO_TMDB_KEY` has nothing to browse until an add-on is there. `screens/welcome.dart` sets that up (link, Cinemeta, Stremio, link, free films). The engine logs to `engine.log` in the app's data folder. Accounts are in `screens/accounts.dart`; the player's options in `player/sheets.dart` and `player/options.dart`. The home server is not for the phone (owner).<br>• `mobile/integration_test/tour_test.dart` walks through the app on a simulator. |
| 2026-12-30 | Claude | 0.8.3 release (desktop; the phone app waits, owner 2026-12-30).<br>• `linked::CARRY_ON` is off: linked devices share settings and places, but Continue here, and playing the other device's copy first, wait until a picture has been seen to come up on the second device. The one try, with the phone, showed none in 60 s; cause not known.<br>• `addon/client.rs` `get_json` follows up to 4 redirects, each through the guard, never from https to http. `VideoAnswer` and `StreamParts` take both spellings of a field; serde aliases refuse an answer that has both. |
