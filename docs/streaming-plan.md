# Streaming plan: faster starts, fewer stalls, no dead ends

Status: **proposed 2026-12-12.** Nothing here is built yet.

Goal: a cold torrent stream (nothing on disk yet) should feel like Stremio or
better:
- it starts in a few seconds;
- it rarely stalls;
- it never leaves the viewer looking at a spinner with nothing happening.

Items are numbered S0–S14. They follow the project rules: decisions go in
`planner.rs` as pure functions with tests, and lints stay strict.

---

## 1. What the data says

Source: `~/Library/Application Support/Sajilo/lab/plays.jsonl` on the owner's
Mac, 233 recorded plays. "Cold" means less than half the file was on disk when
Play was pressed.

| | Plays | Never reached frame 1 | Median start | p90 start | Worst | Stalls |
|---|---|---|---|---|---|---|
| **Warm** (prefetched) | 147 | 12 (8%) | **0.5 s** | 3.0 s | 21 s | 14 in 46 h watched |
| **Cold** (streamed) | 86 | **47 (55%)** | **14 s** | **39 s** | **94 s** | 16 in 7 h watched |

What this tells us:
- **Prefetching already works.** An episode on disk starts in half a second,
  and the binge-ahead planner deserves the credit. The more plays are warm, the
  better the app feels (see S13–S14).
- **Cold starts are the problem.** They are slow, and more than half never
  showed a frame. Some of those are viewers giving up or switching. But runs
  like `S04E08` failing **8 times in a row** and `S04E01` 7 times match the
  report that "some episodes never load".
- **Stalls mid-episode are a smaller problem** (about 2 per hour on cold
  streams). Commit `d9952f0` already tuned how failover handles them.
- Some records say `startup_ms: None` yet show 580 s or more watched. So the
  measurement itself misses some starts (S0).

---

## 2. Root causes found in the code (most likely first)

### 2.1 Stream permits run out, so adds and streams wait for minutes ★

Every `ManagedTorrent::stream()` in librqbit 9.1 takes a permit from one
session-wide semaphore. It holds that permit **for as long as the
`FileStream` lives**:
- `librqbit-9.1.0/src/torrent_state/streaming.rs:351`: `_blocking_permit`;
- `session.rs:690`: the semaphore has `runtime_worker_threads.unwrap_or(8)`
  permits, which is **8** for us, because `engine.rs` doesn't set it.

The same semaphore also guards other work, and that work stalls once the
permits are gone:
- **adding a torrent**: `session.rs:1337`, `add_torrent` waits for a permit;
- opening and flushing piece maps: `bitv.rs:55, 78, 91`, run while a torrent
  initializes;
- reading chunks to upload to peers: `peer_connection.rs:441`.

Sajilo opens many long-lived streams:

| Who | Streams each | Lives until |
|---|---|---|
| Race candidate (`prime_for_race`) | 2–3 (head, tail, resume point) | piece arrives, abort, or **180 s** |
| Race: 3 candidates | **6–9** | same |
| Pre-warm: up to 2 titles × candidates | 2–3 each | same; a pre-warm **paused at its 6 MB cap** never finishes its tail read, so it holds the permit the full 180 s |
| Stream server (mpv) | 1 per open HTTP request | the request ends |
| RAR header read, subtitle sync, Whisper, cast, LAN | 1+ each | read ends |

A race that resumes part-way in already needs 3 × 3 = **9 permits**, one more
than there are. When the permits run out:
- mpv's request waits inside `handle.stream()`;
- the next race candidate's `add_torrent` waits;
- uploads stop, and peers choke us in return.

The waiting ends only when pieces arrive or the 180 s prime timeout fires.
**This fits "episode never loads", and fits that resumed episodes fail more
often.** S0 adds a log line that confirms or rules it out.

### 2.2 No incoming connections, and no uTP

`engine.rs` leaves `SessionOptions.listen` at `None`. As a result:
- Sajilo **accepts no incoming peers**;
- it does **no UPnP port mapping**;
- it has **no uTP socket**, and librqbit makes outgoing uTP connections only
  through the listener's socket, so every connection is outgoing TCP.

Two peers that are both behind NAT can never connect to each other, which cuts
the reachable swarm sharply. Other clients listen by default: Stremio's engine
(torrent-stream, port 6881), qBittorrent and Transmission.

### 2.3 One piece, one peer: the first frame waits on one peer

In librqbit, a whole piece goes to one peer (`piece_tracker.rs`
`reserve_piece`). A reader can't read a piece until it is complete and its hash
checks out (`streaming.rs` `poll_read` checks `have`). Large releases use 8–16
MiB pieces.

So the first frame waits for **one peer** to deliver 8–16 MiB. At 500 KB/s from
that peer, that alone is 16–32 s, which matches the 14 s median and 39 s p90.
Stealing only kicks in when a peer is 10× or 3× slower than the requester's
average, and only once the requester has a history. libtorrent solves exactly
this with *time-critical pieces*: the fastest peers get the urgent blocks, and
a block that runs late is requested again from another peer.

### 2.4 The race picks the first candidate to finish ~2 MB, then deletes the rest

`tick_race` crowns the first candidate whose `file_progress` reaches
`race_start_bytes` (≤ 2 MiB plus headers), then discards the others.

Problems:
- **The 2 MB measures luck, not throughput.** One fast peer wins over a
  200-seed swarm.
- `file_progress` counts **all** bytes of the file. Tail and resume-window
  bytes count too, so "ready" can fire before the head can actually be played.
- **The runner-ups are deleted**, so a later failover starts from zero.
- `fail_over` calls `play_stream(next)`, which loads **one** source on its own,
  with no race. Each failover costs another full cold start.

### 2.5 Torrents in the library have no watchdog

`watch_stream` skips any candidate whose torrent is already in the library.
`start_stream_race` plays those directly, without a race. These are exactly the
**prefetched or partly downloaded episodes and season packs**. If that swarm is
dead, nothing ever times out and nothing fails over. The only way out is the
"Try another" button after 12 s.

### 2.6 mpv settings that cause stutter and false endings

Measured on the local mpv 0.42 with `mpv --list-options`:
- `cache-pause-wait` defaults to **1 s**. When the download runs slower than
  the video, mpv plays 1 s, pauses, plays 1 s, and so on. That feels worse than
  one longer wait.
- `network-timeout` defaults to **60 s**. A local stream server that waits more
  than 60 s for a piece makes ffmpeg give up. mpv then reports `eof-reached`.
  `on_finished` takes that as the real end: it **marks the episode watched,
  sets the resume point to 0 and autoplays the next one**. This is a risk
  found by reading the code, not yet seen happen. S5 guards against it either
  way.

### 2.7 Smaller causes

- **No extra trackers.** Magnets from indexers or add-ons often carry few or
  no `tr=` entries, so finding the file list depends on DHT warming up (fine
  after the first minutes, slow on first launch). `SessionOptions.trackers` is
  unused.
- **Fixed 32 MiB look-ahead per stream** (`PER_STREAM_BUF_DEFAULT`), whatever
  the bitrate. That is about 13 s of 1080p remux and 4 s of 4K. Streams also
  take turns in random order, so a priming stream gets as many turns as the
  play head.
- **Blocks are permanent and blind to the cause.** A release that failed for a
  local reason, such as permits (2.1), stays blocked for that video for good.
- **The UI freezes too.** `sajilo.log` shows `slow frame` warnings of
  250–1300 ms on the Title screen. That's a separate bug, but viewers feel it
  as "the app is slow to play".

---

## 3. How others solve it

| Project | Engine | What they do that we don't |
|---|---|---|
| **Stremio** (server.js / enginefs) | torrent-stream | Peer search over DHT and trackers that keeps searching until it has `min 40` peers and stops at `max 150`. Listens for incoming peers. Keeps a torrent alive for a while after the last reader leaves (the Go clone uses 300 s), so seeks and replays stay warm. Pushes debrid hard. |
| **stremio-server-go** (open-source clone) | anacrolix/torrent | 50 peers per torrent. Uses DHT, PEX and web seeds. Lets you set DHT bootstrap nodes. |
| **TorrServer** | anacrolix/torrent | Per-reader `SetReadahead(bytes)`, plus a preload buffer before playback starts. `SetResponsive()` lets reads return before a piece's hash is checked. |
| **libtorrent players** (Popcorn Time forks, Tribler, many Android apps) | libtorrent | `set_piece_deadline` makes pieces *time-critical*. They are ordered by deadline and given to the **fastest peers**. A block that runs past the average time plus half a deviation is **requested again from another peer**. This beats plain sequential download, because sequential lets a slow peer hold up an urgent piece. |
| **WebTorrent** | own | `torrent.critical(start, end)` marks a range as critical, and `select(..., priority)` gives ranges a priority. |

What to take from them:
1. **Listen, and gather peers until a minimum is reached** (Stremio). That's
   S2 and S3.
2. **Treat the play head as a deadline**: several peers on the blocking piece,
   and repeated requests when it runs late (libtorrent). That's S11.
3. **Read-ahead sized by bitrate, per reader** (anacrolix). That's S12.
4. **Keep things warm**: after a stream ends, and for the runner-up source
   (Stremio). That's S7 and S13.

Sources:
- [libtorrent streaming](https://libtorrent.org/streaming.html)
- [libtorrent block request time-outs](https://blog.libtorrent.org/2011/11/block-request-time-outs/)
- [Stremio enginefs](https://github.com/Stremio/enginefs)
- [stremio-server-go](https://pkg.go.dev/github.com/M0Rf30/stremio-server-go)
- [peer-search](https://www.npmjs.com/package/peer-search)
- [torrent-stream](https://github.com/jleal52/torrent-stream)
- [anacrolix/torrent Reader](https://pkg.go.dev/github.com/anacrolix/torrent@v1.52.3)
- [WebTorrent streaming](https://www.mintlify.com/webtorrent/webtorrent/guides/streaming)

---

## 4. Targets

These are measured by `lab/plays.jsonl` and the benchmark in S0.

| Metric (cold plays) | Now | Target |
|---|---|---|
| Median time to first frame | 14 s | **≤ 4 s** |
| p90 time to first frame | 39 s | **≤ 10 s** |
| Never reached frame 1 (abandoned plays not counted) | ~55% | **≤ 5%** |
| Stalls per hour watched | ~2.3 | **≤ 0.5** |
| Spinner with no progress and no way out | possible | **never**: within 20 s, every loading state ends in playback, an automatic switch, or a clear choice for the viewer |

---

## 5. The plan

### Phase 0: Measure first (½ day)

**S0. Startup diagnostics and a repeatable benchmark**. **Done 2026-12-12**
(`PlayRecord`: `resumed`, `race_ms`, `peers_at_start`, `piece_len`,
`open_streams_peak`, `stream_wait_ms`; position before frame 1 no longer counts
as watch time; `examples/stream_bench.rs`, plus `metadata_ms` and `failovers`).
- Add fields to `PlayRecord` (`lab.rs`):
  - `t_metadata_ms`, `t_first_piece_ms`, `t_race_won_ms`;
  - `candidates_raced`, `winner_rank`, `failovers`;
  - `peers_at_start`, `piece_len`, `resumed`;
  - `stream_wait_ms`: how long `handle.stream()` waited.
- Fix `startup_ms` staying `None` for plays that did start. It is set from
  `PlayerEvent::Started`, so find the path that skips it (probably resume, or
  `pending_play`).
- Count the streams that are open (an atomic in `Engine`, counted up on open
  and down on drop through a wrapper type). Log a `WARN` when `stream()` takes
  more than 1 s. **This confirms or rules out 2.1 within a day of normal use.**
- `cargo run -p torrent --example stream_bench`: plays a fixed list of legal
  public torrents (Sintel, Cosmos Laundromat, Big Buck Bunny, already in the
  lab data) through the real engine and stream server, with a headless reader
  standing in for mpv. It prints time to metadata, time to the first 2 MB,
  bytes per second over 60 s, and stalls. Run it before and after every item
  below.

### Phase 1: Quick wins, no librqbit changes (2–3 days)

**S1. Stop permits running out** (fixes 2.1). **Done 2026-12-12.**
- `engine.rs` sets `SessionOptions.runtime_worker_threads` to
  `STREAM_PERMITS = 64`. Despite its name, it only sizes that semaphore.
  tokio's own pool of blocking threads (512) is far larger.
- Priming reads stay parallel: head, tail and resume window arrive from
  different peers at once, and with 64 permits that is affordable. Every stream
  is now opened through `Engine::stream` and counted.
- `Engine::stop_priming` aborts a torrent's priming reads when:
  - it is paused (pre-warm cap, library);
  - a race lets go of it but the library keeps it;
  - its video shows its first frame.
- `PRIME_TIMEOUT` went from 180 s to 60 s.
- Done when: `stream_wait_ms` in `plays.jsonl` stays under 50 ms on cold
  plays, and `stream_bench --extra-streams 10` opens the player's stream at
  once.

**S2. Listen for peers, with UPnP and uTP** (fixes 2.2). **Done 2026-12-12.**
- Built: `engine::Network` (bind device, proxy, `PeerTransport`, public
  trackers) replaces the two loose arguments of `start_with_vpn`.
  `listener_attempts` lists the fallbacks. The bound port is saved in
  `session/listen-port`. `Settings.peer_transport` is hidden; to compare,
  `stream_bench --tcp-only`.
- First bench (Sintel, 20 s, one run each, 2026-12-12): default 23 peers,
  18.3 MiB/s; `--tcp-only` 9 peers, 14.6 MiB/s; `--no-trackers` 0 peers at the
  end, 8.4 MiB/s. File list 1.3–1.6 s in all three. uTP stays on.
- `SessionOptions.listen = Some(ListenerOptions { mode: TcpAndUtp, listen_addr:
  [::]:<saved port>, enable_upnp_port_forwarding: true, .. })`.
- Save the port the way the DHT port is saved. If binding fails, try a random
  port, then TCP only, then no listener at all (the same pattern as the DHT
  port fix in `6429506`).
- **VPN Guard:** with a SOCKS5 proxy set, keep `listen = None`. Incoming
  connections would get around the proxy. With an interface bound
  (`bind_device_name`), librqbit binds the listener to it too, so that is
  allowed.
- librqbit still marks uTP "TODO once stable". Add a hidden setting
  `peer_transport: tcp_and_utp | tcp`, measure both with the S0 bench, and
  keep uTP on only if it doesn't hurt.
- Done when: the bench's median peer count at 10 s is ≥ 1.5× what it is now.

**S3. Bundled public trackers** (fixes part of 2.7). **Done 2026-12-12.**
- Built: `engine::PUBLIC_TRACKERS` through `SessionOptions.trackers`. librqbit
  9.1 already skips session trackers for private torrents (`make_peer_rx`).
  Turn off with `Settings.public_trackers` (Settings → Advanced);
  `stream_bench --no-trackers` compares.
- A `const DEFAULT_TRACKERS: &[&str]` of about 10 long-lived UDP and HTTPS
  trackers, passed through `SessionOptions.trackers`.
- Check that librqbit leaves private torrents (`private=1`) alone. If it
  doesn't, add the trackers to the magnet in `streams::magnet` instead, and
  skip private ones.
- A setting to turn it off (Advanced).
- Done when: the median time to metadata for magnets from indexers drops on
  the bench.

**S4. mpv cache settings that adapt** **Done 2026-12-12.**
- Built: `planner::cache_pause_wait(rate_bps, bitrate_bps)`, without the
  buffered-seconds input: mpv only uses the wait once it has run dry, when
  nothing is buffered. It is linear from 1 s at 1.3× the bitrate to 8 s at
  0.5× or less, in half seconds. `check_failover` sets it every second, since
  a reload resets mpv to 1 s. `Player::load` sets `network-timeout=0` for
  `http://127.0.0.1:` URLs and 60 s otherwise.
- Make `cache-pause-wait` adapt: `planner::cache_pause_wait(rate_bps,
  bitrate_bps, buffered_secs) -> f64`. It returns 1 s when the download keeps
  up (≥ 1.3× the bitrate) and up to 8 s when it can't, so playback makes one
  longer pause instead of stopping every second. Apply it to mpv from
  `check_failover`, which already works out the download rate.
- For playback through `stream_server` URLs, set `network-timeout=0` (no
  timeout). The controller's watchdog decides when to give up, not ffmpeg.
- Test it with fixed rate and bitrate pairs.

**S5. Never treat a stall as the end of the episode** (fixes 2.6). **Done 2026-12-12.**
- Built as planned: `planner::is_real_end` and `Controller::reload_false_end`.
  The reload resumes at `resume_at` (position − 5 s) once past 15 s, else
  seeks to position − 2 s. After `FALSE_END_RELOADS = 3` early ends at the
  same spot (within 30 s), the end is believed, so a file shorter than its
  header says can't loop.
- `planner::is_real_end(position, duration, file_complete) -> bool`. It is
  true when the position is within 90 s of the duration or past 92%, or when
  the file is complete.
- Otherwise `PlayerEvent::Finished` counts as a stall: reload the same URL at
  `position − 2 s` and let the failover watchdog decide.
- Tests cover a stall at 10 minutes, credits, and an unknown duration.

**S6. A watchdog on every torrent stream** (fixes 2.5). **Done 2026-12-12**, without the S8 race.
- Built: `Failover.keep` marks a torrent the library held. Failing over
  stops streaming it and re-plans it, but doesn't delete it. The next source
  plays through `play_stream` until S8 makes failover race.
- **Changed 2026-12-25 (0.7.2), at the owner's request:** real swarms are slow,
  so the deadlines below were too short. Now 60 s for the file list
  (`METADATA_TIMEOUT`), 60 s without a byte with a peer connected
  (`QUIET_WITH_PEERS`), 30 s with none (`QUIET_ALONE`), plus what is buffered,
  at most 120 s. A freeze that still gets data switches only after 120 s.
- Deadlines in `planner::stalled`: `METADATA_TIMEOUT` 45 s → 20 s, and before
  the first frame `STARTUP_IDLE_TIMEOUT` = 10 s with no new byte. After the
  first frame the buffer-aware `stall_timeout` applies as before.
  `startup_verdict` became these two limits, not a new function.
- `watch_stream` also watches torrents the library holds. For those,
  `fail_over` doesn't delete the download. It plays the next source through a
  race (S8) and leaves the library copy alone.
- A firm start-up deadline: `planner::startup_verdict(elapsed, bytes_growing,
  peers, metadata) -> Wait | Race | AskViewer`. With no metadata at 15 s, or no
  new byte for 10 s and no first frame, race the next sources automatically.
  The "Try another" button stays as it is.
- Done when: the bench's "dead swarm" case (a magnet with no seeders) reaches
  a working source or a clear message within 20 s.

### Phase 2: A smarter start-up race (3–4 days)

**S7. Pick the winner on throughput and keep a standby** **Race part done 2026-12-12**; the standby moves to S8.
- Built: `Engine::contiguous_from(handle, file, offset)` reads the have-bits
  (pure helper `contiguous_run`, tested). `planner::race_ready` now takes the
  gapless run from the start and from the resume window. Once one source is
  ready, `planner::race_winner` gives the rest `RACE_GRACE_SECS = 1 s` (none
  when nothing else is loading), then crowns the best `planner::race_score`:
  rate over bitrate capped at 4, + 0.01 a peer (≤ 50), + 0.0002 a listed
  seeder (≤ 500).
- Fix the "ready" check: count **the contiguous bytes from the start of the
  file** (from the piece map, `Engine::piece_maps` or a new
  `contiguous_from(file, 0)`), not `file_progress`.
- When the first candidate is ready, give the others ≤ 1 s more. Then crown
  the one with the best `planner::race_score(rate_bps, bitrate_bps, peers,
  seeders)`, whose main factor is the projected rate divided by the bitrate.
- Keep the runner-up as a **hot standby** for 60 s: its file stays selected
  and it is paused once the winner keeps up at ≥ 1.5× the bitrate. A failover
  then resumes it rather than starting cold.
- All of this lives in pure planner functions with tests.

**S8. Fail over through a race** **Done 2026-12-12**, with S7's standby.
- Built: `crown_race_winner` keeps the best-ranked loser that has its file
  list as `Controller.standby` (`race::Standby`). `check_standby` runs each
  second on `planner::standby_action(age, winner_keeps_up)`: it pauses the
  standby once the winner downloads at ≥ `STANDBY_PAUSE_RATIO` (1.5×) the
  bitrate, and drops it after `STANDBY_SECS` (60 s) or once the winner is no
  longer watched. `fail_over` first tries `play_standby` (same video, not
  blocked, resumed if paused, then `play_raced`). Otherwise it calls
  `start_stream_race` on the picker's list, with the loading bar kept at
  SwitchingSource.
- `fail_over` uses the standby (S7) when there is one. Otherwise it calls
  `start_stream_race` with the next 2–3 sources instead of `play_stream` with
  just one.
- After a failover, start from `position − 2 s` (already done through
  `pending_seek_after_start`).

**S9. Blocks that know the cause and expire** **Done 2026-12-12.**
- Built: `planner::stall_verdict(stall, peers)`. No file list, or no peer
  connected the whole time, means `Block`; a data stall with peers means
  `Demote`. `Failover.peers` keeps the most peers connected at once.
  `Blocked` gains `expires_at` (`STALL_BLOCK_SECS`, 24 h) and `demoted`, both
  serde defaults. `Library::blocked` skips demoted and expired blocks;
  `Library::demoted` puts those releases after the rest in `rank_streams`;
  expired blocks are dropped once a minute. Blocks the viewer sets never
  expire. "Missing episode" blocks are left out: a race already drops a
  torrent that lacks the episode.
- Keep `Stall::NoData` with `peers > 0` apart from "dead swarm" (peers = 0,
  nothing seen).
- Only a dead swarm or a missing episode blocks a release, and the block lasts
  **24 h**. A slow swarm only moves the release down the ranking.
- Add `Blocked.expires_at` with a serde default, so old blocks still load.

**S10. Rank sources by how healthy the swarm is** **Done 2026-12-12.**
- Already built before this plan: `streams::seeders_in` reads Torrentio's
  `👤 N` and "Seeders: N", indexers give Torznab `seeders`, and `rank` uses
  seeders (in tens, up to 1000) as the tie-break inside a quality tier.
- Built: `streams::rank_for_link(candidates, profile, Option<Link>)`. Inside
  a quality tier, it puts torrents whose size over the runtime outruns
  `Link.rate_bps` after the lighter ones, ahead of the seeder tie-break.
  `Controller.link_rate_bps` is the smoothed rate of the last stream after
  20 s of playback. It lasts for the session only. Runtime is 2700 s for an
  episode, 6600 s for a film.
- Use seeder counts from add-on titles (Torrentio's `👤 123`) and from Torznab
  `seeders` in `QualityProfile` ranking, as a tie-break inside a quality tier.
  Check what `streams.rs` already parses first.
- Prefer smaller files of the same quality when the measured rate is low: a
  4 GB 1080p x265 over a 12 GB remux.

### Phase 3: Fix it at the source, in librqbit (1–2 weeks, upstream as PRs)

librqbit 9.1.0 is the latest release. Patch a fork through
`[patch.crates-io]`, pinned to a commit, and open PRs to `ikatson/rqbit` so the
fork can go away later.

**Built 2026-12-12, differently.** Open upstream PRs already covered most of
S11 and S12, so Sajilo vendors librqbit 9.1.0 in `vendor/librqbit` with three
of them applied (see `vendor/librqbit/SAJILO.md`), patched in through
`[patch.crates-io]`. No PRs of our own.
- #777: an open stream holds no blocking permit, which removes 2.1 at the root.
- #693: `stream_with_readahead`, used for S12 below.
- #696: up to two other peers help with the first four pieces a stream still
  needs, once the piece has been in flight as long as that peer's average
  (at most 1 s). That is S11's "several peers at once", without re-requests
  per block.
- Left out: #702 (steal the play-head piece from a slower peer). It competes
  with #696 in the same code, so only one of them goes in.
- Bench (public films, 128–256 KiB pieces, one run each): first 2 MiB in
  3.1–5.8 s, against 3.6–5.5 s before; within noise. These films can't show
  the gain on 8–16 MiB pieces; `lab/plays.jsonl` from real plays will.

**Follow-up 2026-12-12: piece deadlines, libtorrent-style.** Two changes of
our own in the vendored copy:
- The urgent window is 4 MiB (4–32 pieces), not four pieces. Four 128 KiB
  pieces were about a second of video, so small-piece torrents got no helpers.
- Streams are foreground or background. Every foreground stream's next 16 MiB
  come before any background piece. Priming reads are background, which is
  S12's stream priority and stands in for S13's `prioritize_range`.
- Still not built: re-requesting single late blocks. Helpers fetch the whole
  late piece instead, which covers the same case at piece granularity.

**S11. Time-critical pieces for the play head** (fixes 2.3, the biggest
structural win)
- Every piece under an active stream's read position, plus the next N, is
  time-critical.
- Its blocks may go to **several peers at once**, fastest first. Duplicate
  blocks are dropped when they arrive, as in endgame mode.
- A block outstanding longer than the average plus half a deviation is
  requested again from another peer, as libtorrent does.
- Expected effect: the time to first frame stops depending on a single peer.
  On 8–16 MiB pieces that is roughly a 3–5× cut in time to the first piece.

**S12. Read-ahead per stream, and stream priority** **Done 2026-12-12 (read-ahead).**
`Engine::stream` (the player) queues `planner::play_readahead`: 30 s at the
estimated bitrate, 32–256 MiB. Priming reads and RAR header reads queue only
their own range (`range_readahead`, at most 32 MiB). No priority levels:
librqbit has none, and the smaller windows keep priming off the play head.
- `stream_with_opts(file_id, StreamOpts { readahead_bytes, priority })`.
- The play head uses `readahead = bitrate × 30 s`, clamped to 32–256 MiB.
  Priming streams are `Background` and only get pieces the play head doesn't
  need.
- Take the permit for each `pread` instead of for the stream's whole life. That
  removes 2.1 at the root.

**S13 (part).** Add `prioritize_range(file, range)` so priming doesn't need a
`FileStream` at all.

Not planned: reading pieces before their hash is checked (anacrolix
`SetResponsive`). Bad data reaches the decoder as glitches, and S11 gets most
of the benefit safely.

### Phase 4: Make cold starts rare (2–3 days)

The warm median is 0.5 s. Every play that becomes warm is a win.

**S13. Keep torrents warm after a stream** **Already true; checked 2026-12-12.**
- A stream's torrent joins the library through `register`, and nothing pauses
  it when playback stops: only `enforce_seeding_policy` does, and only once the
  download is complete. So going back and pressing Play again finds it
  connected. Pre-warms (`PREWARM_TTL`, 20 s) and the S8 standby (60 s) are the
  only torrents dropped on a timer. `planner::keep_warm` wasn't needed.
- When a stream ends or the viewer goes back, keep the torrent connected for
  5 minutes, like Stremio's idle reclaim. Re-entering, seeking back or
  replaying is then instant.
- `planner::keep_warm(since_last_read, disk_budget) -> bool`.

**S14. Pre-warm the episode the viewer will press next** **Done 2026-12-12.**
- Opening a title page already sent `PrewarmTitle`, for `watch::up_next` at
  its resume point.
- Built: `Controller.warm_start` notes a torrent a pre-warm or the standby
  handed over. `play` turns it into `PlayRecord.hover_prefetched` and the new
  `standby_used`.
- Built: `planner::next_needs_warming(position, duration, next_run, next_len)`.
  At 85% through, when the next video in the same torrent holds less than
  30 s (estimated bitrate) without a gap from its start, `warm_next_episode`
  calls `Engine::prime` on it, once per video.
- Opening a title page pre-warms its **Continue** episode at its resume point,
  not only hovering a card. `PlayRecord.hover_prefetched` exists but nothing
  sets it, so how often a pre-warm pays off is unknown today. Set it.
- At 85% through an episode, make sure the next one has at least 30 s of
  buffer (`binge_ahead` exists; add a check that it got there, and move it up
  the queue if not).
- Record whether a pre-warm or standby handle was used in `PlayRecord`, so S0
  shows how well it works.

---

## 6. Order and effort

| Order | Item | Effort | Expected effect |
|---|---|---|---|
| 1 | S0 diagnostics and bench | ½ day | Proves 2.1; a baseline for every later change |
| 2 | S1 permits | ½ day | **Fixes episodes that never load** (if S0 confirms) |
| 3 | S5 false ending, S6 watchdog | 1 day | No more endless spinners or episodes marked watched by mistake |
| 4 | S2 listen/UPnP/uTP, S3 trackers | 1 day | More peers, faster metadata |
| 5 | S4 adaptive mpv cache | ½ day | Smoother playback on slow swarms |
| 6 | S7–S10 race, standby, blocks, ranking | 3–4 days | Faster start, instant failover |
| 7 | S13–S14 keep warm, smarter pre-warm | 2–3 days | More plays at the 0.5 s warm speed |
| 8 | S11–S12 librqbit fork and PRs | 1–2 weeks | Fixes first-piece latency at the root |

Do steps 1–5 first. They are small, need no new crates, and from the data and
the code they should remove most of the reported failures. Then re-measure.
Steps 6–8 decide whether Sajilo is *as fast as* Stremio or **faster**.

## 7. Risks

- **uTP in librqbit is labelled not yet stable.** It sits behind a setting, is
  measured, and falls back to TCP.
- **Listening and UPnP open a port.** It stays off whenever a SOCKS5 proxy is
  set, and the privacy section in Settings says so.
- **A librqbit fork is a maintenance cost.** Keep the patch small, aim for
  upstream, and pin to a commit. The 3-day crate cooldown doesn't apply to a
  git dependency, so review the diff by hand.
- **A larger semaphore allows more blocking threads at once.** Each one is a
  short `pread`. 64 is far below tokio's 512-thread blocking pool.
