# Agent instructions

- Format Rust changes with `cargo fmt --all`. Before committing, run `cargo fmt --all -- --check`, `cargo clippy --locked --all-targets -- -D warnings`, and `cargo test --locked`.
- Keep setup, usage, and deployment documentation in `README.md`.
- Keep real OMDb credentials out of commits, build contexts, and test fixtures. Use mock responses or a dummy key when verifying logs; application request logs intentionally include the configured key.
- Commit each major feature separately, including the lockfile when dependencies change.
