# Instructions for AI coding agents

Read `docs/HANDOFF.md` first: it has the project state, architecture, rules,
the status board and detailed specs for every planned item. Update its status
board and agent log as you work.

The essentials (full list in HANDOFF.md §3):
- Check after every change, commit only when green:
  `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`
- No `unwrap`/`expect` outside tests; silence lints only with `#[expect(..., reason = "...")]`.
- Pure decisions in `planner.rs` (or a pure module) with unit tests.
- The UI talks to the controller only through `Command`s and reads `Snapshot`s.
- New settings use `#[serde(default)]`. New crates: say why, MIT-compatible licence (no GPL), 3-day publish-age cooldown.
- Work on branch `dev`, one item per commit. Never push, tag or release without the owner's OK.
- Don't change behaviour that works.
