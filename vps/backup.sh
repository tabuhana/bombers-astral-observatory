#!/bin/bash
# Copies everything Astral keeps, while it runs, and says where the copy is.
set -euo pipefail
umask 077

kept=/var/backups/astral
copy="$kept/$(date -u +%Y-%m-%d-%H%M%S).db"

sqlite3 /var/lib/astral/astral.db "VACUUM INTO '$copy.new'"
[ "$(sqlite3 "$copy.new" 'PRAGMA integrity_check')" = ok ]
mv "$copy.new" "$copy"
find "$kept" -name '*.db*' -mtime +14 -delete
echo "$copy"
