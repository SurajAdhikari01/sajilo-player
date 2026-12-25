# Contributing to Sajilo

Thanks for your interest in contributing to Sajilo!

## Before You Start

- Read [README.md](README.md) to understand what Sajilo does (and does not) ship with.
- Read [AGENTS.md](AGENTS.md) and [docs/HANDOFF.md](docs/HANDOFF.md) for the architecture, rules, status board, and conventions.
- Sajilo ships **no** content sources, indexers, or add-ons. Do not submit PRs that bundle or link to pirated content or unauthorized scrapers.
- Follow the [Code of Conduct](CODE_OF_CONDUCT.md).

## Development Setup

Sajilo is written in Rust (`edition = "2024"`, MSRV `1.88`) and links `libmpv`:

- **macOS (Apple silicon):** `brew install mpv`
- **Linux (Debian/Ubuntu):** `sudo apt-get install libmpv-dev libgtk-3-dev libxkbcommon-dev libwayland-dev libudev-dev pkg-config`
- **Windows (x64):** download `libmpv` dev files (see `.github/workflows/ci.yml` for the exact URL) and set `RUSTFLAGS=-L <path-to-mpv>`.

Then build and run:

```sh
cargo run
```

## Checks

Run these before opening a pull request — CI enforces all of them:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

For UI or playback changes, also run:

```sh
cargo run -- --self-test
```

## Coding Guidelines

- Keep one logical change per commit/PR.
- No `unwrap`/`expect` outside tests; silence specific lints only with `#[expect(..., reason = "...")]`.
- Put pure decision logic in `planner.rs` (or another pure module) with unit tests.
- The UI talks to the controller only through `Command`s and reads `Snapshot`s.
- New settings must use `#[serde(default)]` so existing configs keep loading.
- Adding dependencies requires an MIT-compatible license (no GPL) and a clear reason in the PR description.
- Target branch: open pull requests against `dev`.

## Reporting Bugs & Suggesting Features

- Use the [issue templates](.github/ISSUE_TEMPLATE/) to report bugs or request features.
- For security vulnerabilities, **do not** open a public issue — see [SECURITY.md](SECURITY.md).
- For accessibility barriers, see [ACCESSIBILITY.md](ACCESSIBILITY.md).

## License

By contributing, you agree that your contributions will be licensed under the [MIT License](LICENSE).
