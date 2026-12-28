#!/bin/bash
# All of it, or only `style` or `tests`, which GitHub does at the same time.
set -euo pipefail
cd "$(dirname "$0")/.."

if [ "${1:-style}" = style ]; then
    cargo fmt --all --check
    cargo clippy --workspace --all-targets -- -D warnings
    # The three that are started by hand, which --all-targets leaves out.
    cargo clippy -p cup --test table -p library --test shelf -p astral --test page -- -D warnings
fi
if [ "${1:-tests}" = tests ]; then
    cargo test --workspace --no-fail-fast
fi
