# Agent instructions

- Format Rust changes with `cargo fmt --all`. Before committing, run `cargo fmt --all -- --check`, `cargo clippy --locked --all-targets -- -D warnings`, and `cargo test --locked`.
- Keep setup, usage, and deployment documentation in `README.md`.
- Keep real OMDb credentials out of commits, build contexts, logs, and test fixtures. Use mock responses for automated checks.
- Commit each major feature separately, including the lockfile when dependencies change.
