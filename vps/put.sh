#!/bin/bash
# Puts the Astral beside it on this VPS, the first time and every time after. If the
# new one doesn't answer, the last one comes back.
set -euo pipefail
cd "$(dirname "$0")"

program=/usr/local/bin/astral
service=/etc/systemd/system/astral.service
data=/var/lib/private/astral

answers() {
	for _ in {1..20}; do
		if curl -fsS -m 2 http://127.0.0.1:4000/health >/dev/null 2>&1; then return 0; fi
		sleep 1
	done
	return 1
}

if [ ! -s /etc/astral/discord.env ]; then
	echo "/etc/astral/discord.env is missing, so nobody could sign in. Nothing was changed."
	exit 1
fi
command -v sqlite3 >/dev/null || apt-get install -y -q sqlite3
install -d -m 700 /var/backups/astral
install -m 755 backup.sh /usr/local/bin/astral-backup
install -m 755 away.sh /usr/local/bin/astral-away
install -m 755 restore.sh /usr/local/bin/astral-restore
install -m 755 pictures.sh /usr/local/bin/astral-pictures
install -m 755 library.sh /usr/local/bin/astral-library
install -m 755 owner.sh /usr/local/bin/astral-owner
install -m 755 messages.sh /usr/local/bin/astral-messages
install -m 755 old.sh /usr/local/bin/astral-old
install -m 755 astral-update.sh /usr/local/bin/astral-update
install -m 644 astral-backup.service astral-backup.timer astral-old.service astral-old.timer /etc/systemd/system/
systemctl daemon-reload
systemctl enable -q --now astral-backup.timer

if cmp -s astral "$program" && cmp -s astral.service "$service" && answers; then
	echo "Astral is already the newest: $(cat version)"
	exit 0
fi

if [ -e "$program" ]; then
	cp -p "$program" "$program.last"
	cp -p "$service" "$service.last"
fi

key=/etc/astral/messages.env
if [ ! -s "$key" ]; then
	# A new key would open nothing of what an older one encrypted.
	if [ -e "$data/astral.db" ] &&
		sqlite3 "$data/astral.db" 'SELECT one FROM key_check' 2>/dev/null | grep -q 1; then
		echo "The key for messages is gone, so there are none until it's back: astral-messages key back"
	else
		(
			umask 077
			echo "MESSAGES_KEY=$(openssl rand -base64 32)" >"$key.new"
		)
		mv "$key.new" "$key"
		echo "Messages have a key now. Keep a copy of it: astral-messages key"
	fi
fi

install -m 644 astral.service "$service"
systemctl daemon-reload

copy=
if [ -e "$data/astral.db" ]; then copy=$(astral-backup); fi
install -m 755 astral "$program.new"
mv "$program.new" "$program"
systemctl enable -q astral
systemctl restart astral

# Long enough for one that starts and then falls over.
sleep 3
if answers; then
	echo "Astral is on: $(cat version)"
	exit 0
fi

echo "The new Astral doesn't answer. What it said:"
journalctl -u astral -n 20 --no-pager -o cat
systemctl stop astral
if [ ! -e "$program.last" ]; then
	echo "There was no Astral before this one, so it's off."
	exit 1
fi
# The new one may have changed the file in a way the last one can't read.
if [ -n "$copy" ]; then
	failed="$data/failed-$(date -u +%Y-%m-%d-%H%M%S)"
	mkdir "$failed"
	mv "$data"/astral.db* "$failed/"
	install -m 600 "$copy" "$data/astral.db"
	chown --reference="$data" "$data/astral.db"
fi
mv "$program.last" "$program"
mv "$service.last" "$service"
systemctl daemon-reload
systemctl start astral
if answers; then
	echo "The last Astral is back and answering."
else
	echo "The last Astral doesn't answer either."
fi
exit 1
