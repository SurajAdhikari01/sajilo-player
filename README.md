# Sajilo

A desktop app for watching shows from torrents. It streams into an mpv window, so
playback starts in seconds. While you watch, it downloads the next episodes, and it
deletes the ones you have finished.

## Quick start

```sh
brew install mpv
cargo run --release
```

Paste a magnet link, choose **Open .torrent…**, or drop a `.torrent` file onto the
window, then press **▶ Play** on an episode. See [crates/sajilo](crates/sajilo/README.md)
for features and settings.

## Project layout

```
crates/
  torrent/   core library: episodes, planner, torrent engine, streaming, mpv, library
  sajilo/    desktop app (egui)
```

## Development

```sh
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Only download content you have the right to.

## License

MIT. See [LICENSE](LICENSE) and [NOTICE](NOTICE).
