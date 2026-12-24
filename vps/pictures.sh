#!/bin/bash
# Typed astral-pictures, as root, once: asks for the key of the pictures bucket, tries
# it, and turns pictures on. Typed again, it says whether the bucket still works.
#   astral-pictures new   asks for a new key
set -euo pipefail
umask 077

settings=/etc/astral/pictures.env
bucket=astral-pictures

# The key goes in unseen: anyone here can read what a command was started with.
ask() {
	printf 'user = "%s:%s"\n' "$id" "$secret" |
		curl -fsS -K - --aws-sigv4 aws:amz:auto:s3 -m 60 "$@"
}

works() {
	local try back
	try=$place/try-$(date +%s)
	back=$(mktemp)
	ask "$try" -X PUT --data-binary "a picture" -o /dev/null &&
		ask "$try" -o "$back" &&
		[ "$(cat "$back")" = "a picture" ] &&
		ask "$try" -X DELETE -o /dev/null &&
		! ask "$try" -o /dev/null 2>/dev/null
	local went=$?
	rm -f "$back"
	return "$went"
}

if [ -s "$settings" ] && [ "${1-}" != new ]; then
	. "$settings"
	place=$PICTURES_PLACE id=$PICTURES_ID secret=$PICTURES_SECRET
	if works; then
		echo "Pictures are on, and the bucket works."
		exit 0
	fi
	echo "The bucket doesn't work. Type astral-pictures new to give it a new key."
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
if ! works; then
	echo "That key can't put a file in $bucket, read it and delete it. Nothing was saved."
	exit 1
fi
printf 'PICTURES_PLACE=%s\nPICTURES_ID=%s\nPICTURES_SECRET=%s\n' "$place" "$id" "$secret" >"$settings"
systemctl restart astral
for _ in {1..20}; do
	if curl -fsS -m 2 http://127.0.0.1:4000/health >/dev/null 2>&1; then
		echo "Pictures are on."
		exit 0
	fi
	sleep 1
done
echo "The key is saved, but Astral doesn't answer. What it said:"
journalctl -u astral -n 20 --no-pager -o cat
exit 1
