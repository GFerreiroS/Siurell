#!/bin/sh
# What Siurell asks a machine over SSH before installing anything. It only reads and leaves nothing on it.
# The first argument is the address of the dashboard, to know whether this machine can reach it.
export LC_ALL=C
say() { printf '%s\t%s\n' "$1" "$2"; }
has() { command -v "$1" >/dev/null 2>&1; }

say name "$(cat /proc/sys/kernel/hostname 2>/dev/null || hostname 2>/dev/null)"
[ -r /etc/os-release ] && say system "$(. /etc/os-release && printf '%s' "${PRETTY_NAME:-}")"
[ -d /run/systemd/system ] && say systemd yes
[ -e /etc/siurell.env ] && say installed yes
has docker && say docker yes
has curl || say missing curl
has awk || say missing awk
has curl && [ "$(curl -fsS --max-time 8 "$1/healthz" 2>/dev/null)" = ok ] && say reaches yes
if [ "$(id -u)" = 0 ]; then
	say root yes
elif ! has sudo; then
	say root no
elif sudo -k -n true 2>/dev/null; then
	say root free
else
	say root password
fi
