# Sajilo

A desktop player that streams shows from torrents into an mpv window.

- Starts playing before the episode is fully downloaded.
- While you watch, downloads the next episodes (2 by default).
- Deletes episodes once you have watched them (90% counts as watched).
- Remembers where you stopped and resumes there.
- Plays the next episode when one ends.

## Requirements

- [mpv](https://mpv.io), the player Sajilo opens video in: `brew install mpv`

## Run

```sh
cargo run --release -p sajilo
```

Paste a magnet link, use **Open .torrent…**, or drop a `.torrent` file on the
window. Season packs work best: Sajilo finds the episodes by names like `S01E02`,
`1x02`, `Episode 2` or `Show - 02`.

Settings (⚙) control how many episodes to download ahead, whether watched episodes
are deleted, when an episode counts as watched, autoplay, and the download folder.

Data lives in `~/Library/Application Support/Sajilo` (library and saved `.torrent`
files) and `~/Movies/Sajilo` (downloads).

Only download content you have the right to.
