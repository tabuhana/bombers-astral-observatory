#!/bin/bash
# Typed astral-owner and a friend code, as root: makes that person the owner of Astral,
# who picks the admins, in place of whoever was.
set -euo pipefail

ASTRAL_DATA=/var/lib/astral exec /usr/local/bin/astral owner "$@"
