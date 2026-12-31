# Third-party notices

Sajilo's own code is under the MIT License (see `LICENSE`). The release
packages also contain, or talk to, the following third-party software and
services.

## Bundled in the release packages

### mpv (libmpv)

- Used for all video playback. Linked dynamically; the macOS app bundles the
  Homebrew build and the Windows installer bundles the shinchiro build.
- License: GPL-2.0-or-later as built in those packages (mpv can also be built
  under LGPL-2.1-or-later). The license texts are included next to the library
  in each package (`Contents/Resources/licenses` on macOS, the install folder on
  Windows) when the upstream build ships them, and are at
  <https://github.com/mpv-player/mpv/blob/master/Copyright>.
- Source: <https://github.com/mpv-player/mpv>. Windows build scripts and exact
  source: <https://github.com/shinchiro/mpv-winbuild-cmake>. macOS build recipe:
  <https://github.com/Homebrew/homebrew-core/blob/master/Formula/m/mpv.rb>.

Because a GPL library is bundled, the **packaged binaries as a whole are
distributed under the terms of the GPL**. Sajilo's MIT source is compatible
with this. On request, the exact source of every bundled library version is
available from the project's GitHub issues.

### hls.js

- Plays home-sharing streams in phone, tablet and computer browsers. The light
  build of version 1.7.5 is part of the app and served from the computer.
- License: Apache-2.0. Source: <https://github.com/video-dev/hls.js>.

### FFmpeg and other mpv dependencies

- Pulled in by mpv (FFmpeg, libass, libplacebo, LuaJIT and others), each under
  its own free license (LGPL/GPL/MIT/BSD/ISC). FFmpeg:
  <https://ffmpeg.org/legal.html>, source at <https://ffmpeg.org/download.html>.

### ffmpeg and ffprobe programs

- Shipped beside the app for phone playback, seek previews, subtitle timing
  and speech to text. Built LGPL-only (no `--enable-gpl`, no x264), under the
  GNU LGPL 2.1 or later; the license files ship with them.
- macOS: FFmpeg 8.1.4 built from the official source tarball by
  `scripts/build-ffmpeg-macos.sh`.
- Windows: BtbN's `win64-lgpl-shared` 8.1 build
  (<https://github.com/BtbN/FFmpeg-Builds>), in the install folder's
  `ffmpeg` subfolder. Source: <https://ffmpeg.org/download.html>.

### Video shaders

Bundled unmodified in `crates/torrent/shaders/`; each file keeps its own
license header.

- **Anime4K v4.0.1** (`Anime4K_Clamp_Highlights`, `Restore_CNN_M`,
  `Upscale_CNN_x2_M`, `Upscale_CNN_x2_S`): MIT License, Copyright (c)
  2019-2021 bloc97 (<https://github.com/bloc97/Anime4K>).
  `Anime4K_AutoDownscalePre_x2` / `_x4`: The Unlicense (public domain).
- **FSR** (`FSR.glsl`, FidelityFX Super Resolution 1.0) and **CAS**
  (`CAS-scaled.glsl`, Contrast Adaptive Sharpening): MIT License, Copyright
  (c) 2017-2021 Advanced Micro Devices, Inc.; ported to mpv by agyild
  (2022 revisions of <https://gist.github.com/agyild>).

### Rust crates

- Every crate Sajilo is built from is under a license allowed by `deny.toml`
  (MIT, Apache-2.0, BSD, ISC, Zlib, MPL-2.0, Unicode and similar). Run
  `cargo deny check licenses` to list them. Notable ones: egui/eframe,
  librqbit (BitTorrent engine), tokio, axum, reqwest, rustls, mdns-sd.

## Services Sajilo talks to

- **TMDB**: posters, titles, cast and episode data. *This product uses the TMDB
  API but is not endorsed or certified by TMDB.* <https://www.themoviedb.org>
- **TVmaze**: episode schedules when no TMDB key is set (CC BY-SA).
  <https://www.tvmaze.com/api>
- **Wikipedia**: summaries when no TMDB key is set (CC BY-SA).
- **OpenSubtitles**: subtitle search, only with the viewer's own API key.
- **IntroDB**: community-timed intro, recap and credits segments, looked up
  by IMDb id (can be turned off in Settings). Thanks to its contributors.
  <https://introdb.app>
- **iptv-org**: the public directory of free-to-air TV channels used by Live TV.
  Sajilo does not host or vouch for any stream. <https://github.com/iptv-org/iptv>
- **GitHub Releases**: update checks.

Sajilo ships with **no** torrent indexers, trackers lists, or add-ons. Everything
it plays comes from sources the viewer adds.
