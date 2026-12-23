#!/bin/bash
# Typed astral-update, as root: gets the newest Astral and runs it.
set -euo pipefail

new=$(mktemp -d)
trap 'rm -rf "$new"' EXIT
curl -fsSL https://github.com/tabuhana/bombers-astral-observatory/releases/latest/download/astral.tar.gz |
	tar xz -C "$new"
went=0
bash "$new/put.sh" || went=$?
astral-away check || true
exit "$went"
