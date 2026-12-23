#!/bin/bash
# Typed astral-away, as root: sends the newest copy of Astral's data to the bucket and
# makes sure it got there. The first time, it asks for the bucket's key.
#   astral-away list               the copies that are there
#   astral-away get <copy> <file>  brings one back
#   astral-away check              says so when copies stopped going there
set -euo pipefail
umask 077

settings=/etc/astral/bucket.env
bucket=astral-backups
kept=/var/backups/astral
sent=$kept/last-sent

if [ "${1-}" = check ]; then
	if [ ! -s "$settings" ]; then
		echo "Copies of Astral's data are only on this VPS. Type astral-away to send them to the bucket too."
	elif [ -z "$(find "$sent" -mtime -2 2>/dev/null)" ]; then
		echo "No copy of Astral's data has reached the bucket for two days. Type astral-away to see why."
	fi
	exit 0
fi

if [ ! -s "$settings" ]; then
	if [ ! -t 0 ]; then
		echo "$settings is missing, so copies stay on this VPS. Type astral-away to make it."
		exit 1
	fi
	read -rp "The S3 endpoint (starts with https://): " place
	read -rp "Access Key ID: " id
	read -rsp "Secret Access Key (it won't show): " secret
	echo
	place=$(tr -d '[:space:]' <<<"$place")
	id=$(tr -d '[:space:]' <<<"$id")
	secret=$(tr -d '[:space:]' <<<"$secret")
	if ! [[ $place =~ ^(https://[a-z0-9.]+\.r2\.cloudflarestorage\.com)(/.*)?$ ]]; then
		echo "That endpoint doesn't look right. Nothing was saved."
		exit 1
	fi
	place=${BASH_REMATCH[1]}
	if ! [[ $id =~ ^[A-Za-z0-9]+$ && $secret =~ ^[A-Za-z0-9]+$ ]]; then
		echo "That key doesn't look right. Nothing was saved."
		exit 1
	fi
	new=true
else
	new=false
	. "$settings"
	place=$BUCKET_PLACE id=$BUCKET_ID secret=$BUCKET_SECRET
fi

# The key goes in unseen: anyone here can read what a command was started with.
ask() {
	local path=$1
	shift
	printf 'user = "%s:%s"\n' "$id" "$secret" |
		curl -fsS -K - --aws-sigv4 aws:amz:auto:s3 -m 300 --retry 5 "$@" "$place/$bucket$path"
}

list() {
	ask "?list-type=2" | grep -oE '<Key>[^<]+</Key>' | sed -E 's/<\/?Key>//g' | sort || true
}

if $new; then
	if ! ask "?list-type=2" >/dev/null; then
		echo "The bucket didn't let that key in. Nothing was saved."
		exit 1
	fi
	printf 'BUCKET_PLACE=%s\nBUCKET_ID=%s\nBUCKET_SECRET=%s\n' "$place" "$id" "$secret" >"$settings"
	echo "The key works, and is saved where only root can read it."
fi

case "${1-}" in
list)
	list
	;;
get)
	ask "/$2" -o "$3"
	;;
"")
	copy=$(find "$kept" -maxdepth 1 -name '*.db' | sort | tail -1)
	name=$(basename "$copy")
	back=$(mktemp)
	trap 'rm -f "$back"' EXIT
	# The bucket keeps what it has, so sending the same one again is turned down.
	# What counts is that what is there is the same.
	why=$(ask "/$name" -T "$copy" 2>&1 >/dev/null) || true
	if ask "/$name" -o "$back" 2>/dev/null && cmp -s "$copy" "$back"; then
		touch "$sent"
		echo "The newest copy is in the bucket: $name"
	else
		echo "The copy didn't reach the bucket. ${why:-What is there is different.}"
		exit 1
	fi
	;;
*)
	echo "astral-away sends the newest copy. It also knows list, get and check."
	exit 1
	;;
esac
