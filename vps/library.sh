#!/bin/bash
# Typed astral-library, as root, once: asks for a key that can only read the library's
# bucket, tries it, and opens the library. Typed again, it says whether it still works.
#   astral-library new   asks for a new key
set -euo pipefail
umask 077

settings=/etc/astral/library.env
bucket=astral-library

# Prints what the bucket answered. The key goes in unseen: anyone here can read what a
# command was started with.
ask() {
	printf 'user = "%s:%s"\n' "$id" "$secret" |
		curl -sS -K - --aws-sigv4 aws:amz:auto:s3 -m 60 -o /dev/null -w '%{http_code}' "$@" ||
		true
}

# A file that isn't there is a 404 only for a key that may look.
reads() { [ "$(ask "$place/files/try")" = 404 ]; }

if [ -s "$settings" ] && [ "${1-}" != new ]; then
	. "$settings"
	place=$LIBRARY_PLACE id=$LIBRARY_ID secret=$LIBRARY_SECRET
	if reads; then
		echo "The library is open, and its bucket works."
		exit 0
	fi
	echo "The library's bucket doesn't work. Type astral-library new to give it a new key."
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
place=${BASH_REMATCH[1]}/$bucket
if ! [[ $id =~ ^[A-Za-z0-9]+$ && $secret =~ ^[A-Za-z0-9]+$ ]]; then
	echo "That key doesn't look right. Nothing was saved."
	exit 1
fi
if ! reads; then
	echo "That key can't read $bucket. Nothing was saved."
	exit 1
fi
if [ "$(ask "$place/try" -X PUT --data-binary "a try")" != 403 ]; then
	ask "$place/try" -X DELETE >/dev/null
	echo "That key can also change $bucket. Make one with Object Read only. Nothing was saved."
	exit 1
fi
printf 'LIBRARY_PLACE=%s\nLIBRARY_ID=%s\nLIBRARY_SECRET=%s\n' "$place" "$id" "$secret" >"$settings"
systemctl restart astral
for _ in {1..20}; do
	if curl -fsS -m 2 http://127.0.0.1:4000/health >/dev/null 2>&1; then
		echo "The library is open."
		exit 0
	fi
	sleep 1
done
echo "The key is saved, but Astral doesn't answer. What it said:"
journalctl -u astral -n 20 --no-pager -o cat
exit 1
