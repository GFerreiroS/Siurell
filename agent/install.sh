#!/bin/sh
# Connects this machine to Siurell: its status, its Docker containers and its systemd services.
#
#   curl -fsSL http://DASHBOARD/install.sh | sudo sh -s -- http://DASHBOARD KEY
#   curl -fsSL http://DASHBOARD/install.sh | sudo sh -s -- --remove
#
# It installs /usr/local/bin/siurell-agent, /etc/siurell.env and two systemd services. It opens no ports.
set -eu

units='siurell-agent siurell-services'
say() { printf '%s\n' "$*"; }
fail() { say "$*" >&2; exit 1; }

[ "$(id -u)" = 0 ] || fail "Run it as root: put sudo before sh."
command -v systemctl >/dev/null || fail "This machine has no systemd. Use the Docker command that the dashboard shows instead."

if [ "${1:-}" = --remove ]; then
	for unit in $units; do
		systemctl disable --now "$unit" 2>/dev/null || true
		rm -f "/etc/systemd/system/$unit.service"
	done
	systemctl daemon-reload
	rm -f /usr/local/bin/siurell-agent /etc/siurell.env
	say "Removed."
	exit
fi

url=${1:-} token=${2:-}
[ -n "$url" ] && [ -n "$token" ] || fail "Usage: install.sh http://DASHBOARD KEY"
url=${url%/}
for tool in curl awk; do
	command -v "$tool" >/dev/null || fail "$tool is missing. Install it and try again."
done
case $url$token in *[!A-Za-z0-9:/._~@%[\]-]*) fail "The address or the key has characters that aren't valid." ;; esac

new=$(mktemp)
trap 'rm -f "$new"' EXIT
curl -fsS --max-time 20 "$url/agent.sh" -o "$new" || fail "Can't reach $url from this machine."
sh -n "$new" || fail "What $url sent isn't the script."
install -m 755 "$new" /usr/local/bin/siurell-agent
(umask 077 && printf 'SIURELL_URL=%s\nSIURELL_TOKEN=%s\n' "$url" "$token" >/etc/siurell.env)
chmod 600 /etc/siurell.env

cat >/etc/systemd/system/siurell-agent.service <<'END'
[Unit]
Description=Machine status for Siurell
Wants=network-online.target
After=network-online.target

[Service]
DynamicUser=yes
EnvironmentFile=/etc/siurell.env
ExecStart=/usr/local/bin/siurell-agent
Restart=always
RestartSec=10
Nice=10

[Install]
WantedBy=multi-user.target
END

cat >/etc/systemd/system/siurell-services.service <<'END'
[Unit]
Description=Running services for Siurell
Wants=network-online.target
After=network-online.target

[Service]
EnvironmentFile=/etc/siurell.env
ExecStart=/usr/local/bin/siurell-agent --services
Restart=always
RestartSec=30
Nice=10
NoNewPrivileges=yes
ProtectSystem=strict
ProtectHome=read-only
PrivateTmp=yes

[Install]
WantedBy=multi-user.target
END

systemctl daemon-reload
# shellcheck disable=SC2086
systemctl enable $units >/dev/null 2>&1
# shellcheck disable=SC2086
systemctl restart $units
sleep 2
# Containers such as Proxmox's LXC may not allow DynamicUser.
if ! systemctl is-active --quiet siurell-agent; then
	sed -i 's/^DynamicUser=yes$/User=nobody/' /etc/systemd/system/siurell-agent.service
	systemctl daemon-reload
	systemctl restart siurell-agent
	sleep 2
fi
for unit in $units; do
	systemctl is-active --quiet "$unit" || fail "Installed, but $unit doesn't start. Look at: journalctl -u $unit"
done

# La clave va por la entrada estándar para que no se vea en la lista de procesos.
code=$(printf 'Authorization: Bearer %s\n' "$token" |
	curl -sS --max-time 15 -o /dev/null -w '%{http_code}' -H @- -H 'Content-Type: application/json' \
		"$url/api/v1/latency" -d '{}') || true
case $code in
204) say "Done. This machine is already sending its status to $url" ;;
401) fail "Installed, but the dashboard doesn't accept the key. Create another one and run this again." ;;
*) fail "Installed, but the dashboard answered $code. Look at: journalctl -u siurell-agent" ;;
esac
