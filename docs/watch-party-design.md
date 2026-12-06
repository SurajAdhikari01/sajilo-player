# Watch parties: design (for approval, no code yet)

Status: **proposal**. Nothing here is built. The only existing piece is the
`sajilo://party/<code>` link, which Sajilo already parses and answers with
"Watch parties aren't in this version of Sajilo yet."

## 1. What it is

Two to eight people, each on their own computer with Sajilo, watch the same
video at the same moment. When anyone plays, pauses or seeks, everyone follows.
A small chat and emoji reactions sit beside the player.

Each person streams the video **from their own torrent or source**. No video
passes between viewers. Only small control messages are shared.

### Goals

- Start a party from the player in one click, and share a link or a 6-letter code.
- Join from the link (`sajilo://party/ABC123`) or by typing the code.
- Keep everyone within about 0.5 s of each other while playing.
- Let anyone play, pause or seek. The host can lock controls to "host only".
- Handle someone still buffering: everyone waits, with a "waiting for Sam…" note.
- Text chat and reactions.
- Work across Windows, macOS and Linux, through home routers, with no port forwarding.

### Non-goals (for the first version)

- Voice or video chat.
- Relaying the video itself (legal exposure, bandwidth and cost).
- Parties with more than 8 people.
- Accounts or friend lists: the code is the invitation.
- Syncing IPTV live channels (they're live anyway). Parties are for library titles.

## 2. The main decision: how peers reach each other

| Option | How it works | Pros | Cons |
|---|---|---|---|
| **A. Small relay server (recommended)** | Every client opens a WebSocket to `wss://party.<domain>/<code>`. The server fans messages out to the room. | Works behind any NAT. Simple clients. Easy to debug. Tiny, stateless rooms held in memory. | Someone has to run and pay for a server (very little: messages are a few bytes per second). It's a dependency on our infrastructure. |
| B. Peer-to-peer with WebRTC data channels | Peers exchange offers through a signalling server, then talk directly. | Lower latency. The server only does signalling. | Still needs a signalling server, plus STUN, and TURN for the roughly 10–20% of networks that block direct connections. Heavy crates (`webrtc-rs` is large). Much more to debug. |
| C. Reuse the BitTorrent DHT / libp2p | Find peers by a code-derived key, then hole-punch. | No server we run. | Slow discovery (seconds to minutes). Hole punching is unreliable. libp2p is a big dependency. Over-engineered for 8 people. |
| D. LAN only | mDNS, like Chromecast discovery. | No server. | Useless for friends in other houses, which is the main use. |

**Recommendation: A.** One small open-source relay (`crates/party-relay`, about
300 lines of axum + tokio) that anyone can self-host. Sajilo ships with a
default URL and lets you change it in Settings → Watch party → Server. The
relay never sees which video you're watching unless clients send it (see §5).

**Your decision needed:** who hosts the default relay, and on what domain?
Options are a small VPS, Fly.io or Cloudflare (which would need a
Durable-Objects port of the relay), or no default at all (self-host only).

## 3. Protocol

JSON messages over one WebSocket per client. The server adds `from` (a peer id
it assigns) and relays everything else unchanged to the rest of the room.

```text
client → server   {"t":"hello","name":"Asha","version":"0.3.0"}
server → client   {"t":"welcome","you":"p2","peers":[{"id":"p1","name":"Suraj","host":true}]}
server → all      {"t":"joined","id":"p2","name":"Asha"} / {"t":"left","id":"p2"}

any → all   {"t":"media","title":"tmdb:tv:1399","kind":"series","video":"1:2","name":"S1E2"}
any → all   {"t":"state","playing":true,"pos":754.2,"at":1733400000123,"seq":17}
any → all   {"t":"ready","ready":false}            // buffering / caught up
any → all   {"t":"chat","text":"…"}  {"t":"react","emoji":"😂"}
host → all  {"t":"lock","host_only":true}
any ↔ server {"t":"ping","at":…} / {"t":"pong","at":…,"server":…}   // clock offset
```

- **Rooms** are created on first join. They're forgotten 10 minutes after the
  last person leaves. Codes are 6 characters from a 31-letter alphabet with no
  look-alikes (0/O, 1/I/L): about 887 million codes.
- **Limits** enforced by the server: 8 peers, 4 KB per message, 20 messages a
  second per peer, chat text up to 500 characters.
- **`seq`** is a Lamport-style counter. On conflicting `state` messages, the
  highest `(seq, peer id)` wins, so two people pressing pause together settle
  on one result.

## 4. Keeping in sync

1. **Clock offset.** Each client pings the server five times at join and every
   30 s after that, and keeps the offset from the lowest-latency sample (NTP
   style). `at` timestamps are converted to server time.
2. **Applying a `state`.** The expected position is
   `pos + (now_server - at)` if playing, or `pos` if paused.
   - Drift under 0.5 s: do nothing.
   - 0.5–3 s: nudge mpv's `speed` to 0.95× or 1.05× until caught up. This is
     invisible, and mpv corrects audio pitch.
   - Over 3 s: hard seek.
3. **Heartbeat.** While playing, whoever last changed the state sends `state`
   every 5 s, so late joiners and drifting clocks converge.
4. **Buffering.** When mpv reports `paused-for-cache`, the client sends
   `ready:false`. If anyone isn't ready, everyone pauses and shows "Waiting for
   Asha…". When all are ready again, the last controller resumes. After 20 s,
   the host gets a "Continue without Asha" button.
5. **Different sources.** Positions are video-relative, so different releases
   of the same episode stay in sync if their intros match. If durations differ
   by more than 5 s, a small note says "Asha's copy is a different cut". The
   pure-function sync logic stays the same.

All of the above goes in `torrent::party::sync` as **pure functions with unit
tests**: `offset_from_samples`, `expected_position`, `correction(drift) ->
Nothing | Speed(f64) | Seek(f64)`, `resolve(states) -> State`, and
`room_ready(peers)`. The rest follows the controller pattern:
`Command::StartParty`, `JoinParty(code)`, `LeaveParty`, `PartyChat(text)`, and
replies through `CatalogReply`, published as `Snapshot.party:
Option<PartyView>`.

## 5. Privacy and safety

- What the relay sees: room code, display names, chat, and the title id and
  episode (`tmdb:tv:1399`, `1:2`). It needs no IP logging and has no
  persistence. Document this in Settings.
- **Option (recommended):** encrypt payloads end to end, with a key derived
  from a secret part of the link (`sajilo://party/ABC123#k=…`). The relay then
  routes only by code and can't read titles or chat. This adds one small crate
  (`chacha20poly1305`, RustCrypto). Your call: v1 or later.
- Kids profiles: joining a party whose title fails `kids_allowed` is blocked
  with the existing kids message.
- Private session (Phase 3): progress from a party isn't recorded when private
  session is on.
- Chat is plain text only: no links rendered as clickable, no images.

## 6. UI

- **Player, "…" menu → "Start a watch party"** opens a panel showing the code,
  a "Copy link" button and who's here.
- **Joining:** open the link, or Home → "Join a party" and type the code. If
  you don't have the title yet, the existing `sajilo://watch` flow opens the
  title, finds streams and starts playback. When you're ready, it syncs to the
  room.
- **In the player:** a side drawer for chat and reactions (toggle with `C`),
  avatars with a buffering spinner, and a toast when someone joins, leaves,
  pauses or seeks ("Asha paused").
- **Settings → Watch party:** display name (defaults to the profile name), relay
  server URL, and "Only the host controls playback" as the default.
- **Accessibility:** chat and peer list carry accesskit labels. Toasts are
  announced.

## 7. Failure handling

| Situation | Behaviour |
|---|---|
| Relay unreachable | "Couldn't reach the party server". Retry with back-off (1, 2, 5, 10 s). Playback continues on its own. |
| Connection drops mid-party | Reconnect with the same peer id within 60 s, which the server holds. Then resync from the next `state`. |
| Host leaves | The oldest remaining peer becomes host. |
| Version mismatch | Protocol version in `hello`. The server rejects incompatible clients with "Update Sajilo to join". |
| Title not found for a joiner | "Asha couldn't find this video". They stay in chat. The room isn't blocked. |

## 8. Testing

- Unit tests for every function in `party::sync` (drift bands, conflict
  resolution, clock offset with jittered samples, readiness).
- A relay integration test: start the relay on `127.0.0.1:0` and connect three
  `tokio-tungstenite` clients. Check fan-out, limits and room expiry.
- A two-instance manual test script in `scripts/party-smoke.sh`: two Sajilo
  windows with separate `SAJILO_DATA_DIR`s on one machine.

## 9. New crates (if approved)

- `tokio-tungstenite` (client and relay WebSocket). It's small and maintained,
  and axum's `ws` feature uses it anyway, so it's likely already in the tree.
- Optional: `chacha20poly1305` for end-to-end encryption (§5).
- No WebRTC or libp2p.

## 10. Plan and size

1. `party::sync` pure logic and tests (about 1 day).
2. Relay crate and integration test (about 1 day).
3. Controller wiring and the mpv speed nudge (about 1–2 days).
4. UI: start/join, drawer, toasts, settings (about 2 days).
5. Optional end-to-end encryption (about half a day).

## 11. Questions for you

1. Relay hosting: do you run a default relay, or is it self-host only? Which domain?
2. End-to-end encryption in v1, or later?
3. Should anyone control playback by default, or only the host?
4. Party size cap: is 8 right?
5. Is chat needed in v1, or ship sync first and add chat later?
