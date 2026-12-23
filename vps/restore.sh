#!/bin/bash
# Typed astral-restore, as root: puts Astral's data back from the bucket, the newest copy
# or the one named. What was there is kept aside.
#   astral-restore --try    only shows that the copy is good, and changes nothing
set -euo pipefail
umask 077

data=/var/lib/private/astral
try=false
if [ "${1-}" = --try ]; then
	try=true
	shift
fi

name=${1:-$(astral-away list | tail -1)}
if [ -z "$name" ]; then
	echo "There is no copy in the bucket."
	exit 1
fi
new=$(mktemp -d)
trap 'rm -rf "$new"' EXIT
astral-away get "$name" "$new/astral.db"
if [ "$(sqlite3 "$new/astral.db" 'PRAGMA integrity_check')" != ok ]; then
	echo "$name is damaged. Nothing was changed. The others: astral-away list"
	exit 1
fi
people=$(sqlite3 "$new/astral.db" 'SELECT count(*) FROM people')
echo "$name is good. People in it: $people"
if $try; then exit 0; fi

read -rp "Put it back in place of what Astral has now? Type yes: " answer
if [ "$answer" != yes ]; then
	echo "Nothing was changed."
	exit 0
fi

answers() {
	for _ in {1..20}; do
		if curl -fsS -m 2 http://127.0.0.1:4000/health >/dev/null 2>&1; then return 0; fi
		sleep 1
	done
	return 1
}

systemctl stop astral
aside="$data/before-$(date -u +%Y-%m-%d-%H%M%S)"
mkdir "$aside"
find "$data" -maxdepth 1 -name 'astral.db*' -exec mv -t "$aside" {} +
install -m 600 "$new/astral.db" "$data/astral.db"
chown --reference="$data" "$data/astral.db"
systemctl start astral
if answers; then
	echo "Astral is back with $name. What it had before is in $aside"
	exit 0
fi

echo "Astral doesn't answer with that copy, so what it had goes back."
systemctl stop astral
rm -f "$data"/astral.db*
find "$aside" -name 'astral.db*' -exec mv -t "$data" {} +
rmdir "$aside"
systemctl start astral
if answers; then echo "Astral is on, as it was."; else echo "Astral doesn't answer. See journalctl -u astral"; fi
exit 1
