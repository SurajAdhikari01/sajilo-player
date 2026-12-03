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

## Releasing an update

Installed copies check GitHub for a newer release when they start and offer
**Update & restart**, which downloads the package for their platform, swaps it in
and relaunches. To ship one:

1. Bump `version` in the root `Cargo.toml` (for example `0.1.1`) and add a
   `CHANGELOG.md` entry.
2. Commit, then tag and push: `git tag -a v0.1.1 -m "Sajilo 0.1.1" && git push origin main v0.1.1`.

The release workflow builds macOS, Windows and Linux packages and publishes the
release; people get the update prompt on their next start. TMDB posters and
episode names work out of the box when the repository secret `TMDB_API_KEY` is
set, since the release builds include it.

Only download content you have the right to.

## License

MIT. See [LICENSE](LICENSE) and [NOTICE](NOTICE).
