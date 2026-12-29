# librqbit, patched for Sajilo

This is librqbit 9.1.0 as published on crates.io, plus three changes from open
pull requests on https://github.com/ikatson/rqbit. The root `Cargo.toml`
points the build here with `[patch.crates-io]`.

| PR | What it changes |
|---|---|
| #777 | An open stream no longer holds a blocking permit, so streams waiting for pieces can't stop received pieces from being written. |
| #693 | `ManagedTorrent::stream_with_readahead(file_id, bytes)` sets how far ahead of a stream pieces are queued (default 32 MiB). |
| #696 | Up to two other peers help download the first four pieces a stream still needs, so one slow peer can't hold up playback. |

Sajilo's own changes on top, in the spirit of libtorrent's piece deadlines:

- **Urgent window in bytes** (`piece_tracker::urgent_pieces`): the next 4 MiB a
  stream needs (4–32 pieces) may get helper peers, not a fixed four pieces.
- **Background streams** (`ManagedTorrent::stream_in_background`): the first
  16 MiB after every foreground stream's position come before any background
  stream's pieces. Sajilo's priming reads are background.
- **Incoming peers** (`session::task_listener`): a peer that hangs up before
  it is accepted no longer stops all incoming connections for 10 seconds, and
  a failed handshake no longer holds up the others.
- **A failed start** (`torrent_state::start`) leaves the torrent in an error
  that can be retried, not in an empty state it never leaves.
- **Pieces being checked when paused** (`ChunkTracker::requeue_missing`): they
  are asked for again, instead of staying stuck until a restart (rqbit #773).
- **Requests per peer** (`request_window`): about a second of the peer's speed,
  32 to 128 chunks, so an urgent piece doesn't wait behind a slow peer's long
  queue (rqbit #687).
- **Dropped peers** (`reconnect_wait`): while a video is streamed with fewer
  than five peers, one that worked before is tried again within 30 seconds
  and any other within 2 minutes, not after 1, 6 and 36 minutes.
- **Pausing** (`TorrentStateLive::spawn`): peers' tasks that end because the
  torrent was paused no longer log an error each.

- **Late writes** (`storage/filesystem/late.rs`): on exFAT and FAT, which fill
  gaps with zeros, a piece far into a file is kept in memory and saved by a
  thread that fills the file in steps. Before, the first pieces of a large video
  waited 10 to 50 seconds. The piece map isn't written while any piece is only
  in memory (`bitv.rs`).

The test helper in `src/tests/e2e_stream.rs` merges #777 and #693 by hand.
The web UI is left out: Sajilo doesn't enable the `webui` feature.

To update: start from the new published crate, reapply whatever these PRs
still haven't merged, and drop this folder once a release has all three. Sajilo's own changes would
then need a new home (an upstream PR, or keeping this copy).
- `TorrentStateLive::first_unavailable`: the first piece neither this computer
  nor any connected peer has, to leave a version before playback gets there.
- `storage/filesystem/hiccup.rs`: a read or write that fails with an I/O error (EIO; the
  matching Windows codes) is tried again for about six seconds. One such error from a USB
  drive used to stop the torrent.
