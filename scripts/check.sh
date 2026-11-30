#!/bin/sh
# Run before every commit: build, clippy with warnings as errors, tests.
set -e
cd "$(dirname "$0")/.."
cargo build --release
cargo clippy --release --all-targets -- -D warnings
cargo test --release
