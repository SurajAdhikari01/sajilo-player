# Sajilo

A desktop player that streams shows and films from torrents into an mpv window.

- Starts playing before the episode is fully downloaded.
- While you watch, downloads the next episodes (2 by default) and deletes the
  ones you have watched (90% counts as watched).
- Remembers where you stopped, and each title's audio and subtitle tracks.
- Plays the next episode when one ends, from the same release when it can.

## Requirements

- [mpv](https://mpv.io), the player Sajilo opens video in: `brew install mpv`

## Run

```sh
cargo run --release -p sajilo
```

Paste a magnet link, use **Open .torrent…**, or drop a `.torrent` file on the
window. Season packs work best: Sajilo finds the episodes by names like `S01E02`,
`1x02`, `Episode 2` or `Show - 02`.

## Finding things to watch

Sajilo includes no indexers and no add-ons; you add your own in Settings.

- **Home**: below your own rows, rows from TMDB and your Stremio add-ons'
  catalogs, with ratings on posters and a **Because you watched** row. Move
  rows up or down, or hide them.
- **Search**: type in the field at the top (or press `/`). Library matches
  show as you type; TMDB and your add-ons are searched when you pause.
- **Indexers**: Torznab (Jackett, Prowlarr), RSS feeds and JSON APIs. Share them
  as a Sajilo template, which leaves out keys and credentials.
- **Add-ons**: install a Stremio add-on by its manifest link.

## Playing

- The stream picker ranks every add-on stream and indexer release by your
  **quality profile** (resolutions, size and seeder limits, words to reject or
  prefer). With **Auto-Play** on, Play starts the best match.
- A stream that stalls for 60 seconds is blocked and the next one plays.
- Subtitles are found by themselves when a video has none; size, position,
  backdrop and `.ass` styling are set once, or per title.
- **Skip intro**, end-credit detection and a **Level** loudness setting.

## Library

- **Home** starts with Continue watching, Next up, Upcoming episodes and your
  watchlist.
- **Library**: every title as a poster, with Watchlist, Favorites and Following
  shelves.
- **Follow** a series to get new episodes as they air: Sajilo fetches newly
  aired episodes and the next few after where you are, never the whole back
  catalog.
- An optional space limit deletes the least recently used downloads; titles
  marked Keep downloaded are never touched.

Data lives in `~/Library/Application Support/Sajilo` (library and saved `.torrent`
files) and `~/Movies/Sajilo` (downloads).

Only download content you have the right to.
