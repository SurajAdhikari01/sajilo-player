## Summary

<!-- Describe what this PR changes and why. -->

## Type of change

- [ ] Bug fix
- [ ] New feature
- [ ] Documentation / CI
- [ ] Refactor / cleanup

## Checklist

- [ ] Targets `dev`
- [ ] `cargo fmt --all --check` passes
- [ ] `cargo clippy --workspace --all-targets -- -D warnings` passes
- [ ] `cargo test --workspace` passes
- [ ] `cargo run -- --self-test` passes (if UI or playback changed)
- [ ] No new `unwrap`/`expect` outside tests
- [ ] New settings use `#[serde(default)]` (if applicable)
- [ ] No piracy sources, indexers, or GPL dependencies added
