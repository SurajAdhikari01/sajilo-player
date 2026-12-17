# Sajilo

Desktop app that streams shows from torrents into mpv, prefetching upcoming
episodes and deleting watched ones.

## Layout

- `crates/torrent`: core library (episode parsing, planner, librqbit engine, HTTP
  stream server, mpv control, library persistence, controller loop). No UI code.
- `crates/sajilo`: egui desktop app; talks to the controller only through
  `Command`s and `Snapshot`s.

## Rules

- Keep download and cleanup decisions in `planner.rs` as pure functions with tests.
- Lints are strict (see root `Cargo.toml`): no `unwrap`/`expect` outside tests, and
  silence a lint only with `#[expect(..., reason = "...")]`.
- New crates go through the 3-day publish-age cooldown in `.cargo/config.toml`.
- When you run `sed`, write its output to a file, then show only the lines
  that matter (for example with `grep -n` or a narrow line range), not the
  whole output.
- Never read `crates/sajilo/src/ui/player_menu.rs` whole. Search it with
  `grep -n`, or read only the line range you need.

## Commands

- Run: `cargo run -p sajilo` (needs `brew install mpv`)
- Check: `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`

## Handoff

The plan, status board and specs live in `docs/HANDOFF.md`; keep it updated.
