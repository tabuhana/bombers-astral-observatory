#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."

cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
# The two that are started by hand, which --all-targets leaves out.
cargo clippy -p cup --test table -p library --test shelf -- -D warnings
cargo test --workspace
