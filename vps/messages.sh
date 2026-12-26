#!/bin/bash
# Typed astral-messages, as root: hands over what somebody wrote and was written, for
# when a law asks. Every use is written down in Astral's data.
#   astral-messages <friend code> --why "the reason"
#   astral-messages key        shows the key that opens them, to keep a copy of it
#   astral-messages key back   puts that copy back, when this VPS lost its own
set -euo pipefail
umask 077

settings=/etc/astral/messages.env
export ASTRAL_DATA=/var/lib/astral

opens() {
	set -a
	. "$settings"
	set +a
	/usr/local/bin/astral messages-key
}

if [ "${1-} ${2-}" = "key back" ]; then
	read -rsp "The key (it won't show): " key
	echo
	key=$(tr -d '[:space:]' <<<"$key")
	if ! [[ $key =~ ^[A-Za-z0-9+/]{43}=$ ]]; then
		echo "That doesn't look like the key. Nothing was changed."
		exit 1
	fi
	if ! MESSAGES_KEY=$key /usr/local/bin/astral messages-key; then
		echo "Nothing was changed."
		exit 1
	fi
	printf 'MESSAGES_KEY=%s\n' "$key" >"$settings"
	systemctl restart astral
	echo "The key is back."
	exit 0
fi

if [ ! -s "$settings" ]; then
	echo "There is no key here. If you have a copy, type astral-messages key back."
	exit 1
fi

if [ "${1-}" = key ]; then
	opens
	echo "Keep a copy of it away from this VPS. Whoever has it and Astral's data can read every message:"
	echo "$MESSAGES_KEY"
	exit 0
fi

opens >/dev/null
# Where the pictures in them are.
if [ -s /etc/astral/pictures.env ]; then
	set -a
	. /etc/astral/pictures.env
	set +a
fi
exec /usr/local/bin/astral messages "$@"
