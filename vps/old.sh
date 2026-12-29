#!/bin/bash
# Typed astral-old, as root: brings accounts, friends and messages from today's server.
# Nothing on that one is ever changed.
#   astral-old look   says in numbers what there is to bring, and brings nothing
#   astral-old on     brings it, and goes on every five minutes
#   astral-old last   once more, and then never again by itself
#   astral-old off    stops. What came stays
set -euo pipefail
umask 077

old() {
	set -a
	. /etc/astral/messages.env
	. /etc/astral/pictures.env
	set +a
	# The database that today's server brings along. It only listens on this VPS.
	PGHOST=127.0.0.1 PGPORT=5433 PGUSER=bombers PGPASSWORD=bombers PGDATABASE=bombers \
		OLD_PICTURES=${OLD_PICTURES:-/home/bombers/.config/Bombers/media} \
		ASTRAL_DATA=/var/lib/astral /usr/local/bin/astral old "$@"
}

# One run at a time.
exec 9>/run/astral-old
turn() { flock -w 600 9; }

case "${1-}" in
look)
	turn
	found=$(old look)
	echo "${found:-There is nothing new.}"
	;;
now)
	turn
	old
	;;
on)
	turn
	found=$(old look)
	echo "${found:-There is nothing new.}"
	read -rp "That is what a run would bring. Type yes to bring it: " answer
	if [ "$answer" != yes ]; then
		echo "Nothing was brought."
		exit 0
	fi
	echo "First a copy of what Astral has now: $(astral-backup)"
	old
	# Whoever is on Astral now hears of it all when they are back, a moment later.
	systemctl restart astral
	systemctl enable -q --now astral-old.timer
	echo "It's all here, and goes on every five minutes. astral-old off stops it."
	;;
last)
	systemctl disable -q --now astral-old.timer
	turn
	echo "First a copy of what Astral has now: $(astral-backup)"
	old
	echo "That was the last one."
	;;
off)
	systemctl disable -q --now astral-old.timer
	systemctl stop astral-old.service
	echo "It's off. What came stays."
	;;
*)
	echo "astral-old look, on, last or off"
	exit 1
	;;
esac
