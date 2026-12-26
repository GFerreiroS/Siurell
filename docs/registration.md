# Reporting from a machine or a program

How a machine sends its status (processor, memory, disks, temperature and network) and its services, and how your own
programs can add themselves, say whether they work and show any value on their card. All it needs is `curl`.

## The easy way

In the dashboard, **Machines**, press **Connect** on the machine. It creates the key and gives you a command to paste
on it, for Linux with systemd:

```sh
curl -fsSL http://DASHBOARD/install.sh | sudo sh -s -- http://DASHBOARD KEY
```

It installs one script, [`/agent.sh`](../agent/agent.sh), as two services. Both only read and open no ports:

- `siurell-agent` reads `/proc`, `/sys` and `df` every 10 seconds and sends the result. It doesn't run as root.
- `siurell-services` tells every minute which Docker containers and systemd services are running, leaving out what any
  Linux brings (ssh, mail, printing, networking…), and how long the ones with a page take to answer. It needs root to
  talk to Docker and to know which service opens each port. The dashboard then offers to add them.

To see what they would send, without sending it:

```sh
siurell-agent --show
sudo siurell-agent --services --show
```

If they can't send, they say so once in their log (`journalctl -u siurell-agent`) and keep trying. After a minute
without reports, the dashboard shows “No signal”. To remove everything, run the installer with `--remove`,
or open the machine in the dashboard, **What Siurell has installed here**.

On a NAS, or if you'd rather not install anything, the same button gives you a `docker run` command. That one finds
containers, but not systemd services.

**Your own data.** If `/usr/local/bin/siurell-extra` exists and is executable, the script calls it on every
report and adds what it prints: a JSON object with any fields you want, displayed as described in
[Send data](#send-data-info). It must be quick and print only the JSON. For example, for an NVIDIA card:

```sh
#!/bin/sh
nvidia-smi --query-gpu=utilization.gpu,memory.used,memory.total,temperature.gpu --format=csv,noheader,nounits |
	awk -F ', ' 'NR == 1 { printf "{\"GPU\":\"%s%%\",\"GPU memory\":\"%s / %s MiB\",\"GPU temperature\":\"%s °C\"}\n", $1, $2, $3, $4 }'
```

## For your own programs

- `SIURELL_URL`: the dashboard address, for example `http://100.64.0.1:8080`.
- `SIURELL_TOKEN`: the key for **this** machine. The person creates it in the dashboard, under Settings,
  Access. It only allows touching the services of that machine.

Save them in a file that only whoever runs the script can read. Never in the repository, on the command line or
in a log:

```sh
sudo install -m 600 /dev/null /etc/siurell.env
sudoedit /etc/siurell.env
```

```sh
SIURELL_URL=http://100.64.0.1:8080
SIURELL_TOKEN=dash_…
```

## Register: `POST /api/v1/register`

Creates the service (201) or updates it (200). It is safe to repeat: it never duplicates anything.

```sh
. /etc/siurell.env
printf 'Authorization: Bearer %s\n' "$SIURELL_TOKEN" |
curl -sS --fail-with-body --max-time 10 -H @- -H 'Content-Type: application/json' \
  "$SIURELL_URL/api/v1/register" -d '{
    "id": "jellyfin",
    "name": "Jellyfin",
    "url": "http://100.64.0.2:8096/",
    "description": "Movies and TV shows",
    "icon": "film",
    "tags": ["home"],
    "network": "Tailscale",
    "ttl_seconds": 180
  }'
```

```json
{"id":"jellyfin","host_id":"orion","status":"online","created":true,"last_seen":"2026-12-24T12:00:00Z"}
```

| Field | |
|---|---|
| `id` | Required and stable: `a-z`, `0-9`, `-` and `_`, up to 64. If it changes, another service appears. |
| `name` | Required the first time. Up to 100 characters. |
| `url` | The one the person will open **from their browser**: `http` or `https`, never `localhost`. No username or password. **Leave it out if there is nothing to open**, as in a crawler or a bot: it is listed separately, under “Background”. |
| `ttl_seconds` | From 30 to 86400. How long each report is valid. Without it, the dashboard doesn't show whether it's running. |
| `network` | Name of the network it is reached through: `Tailscale`, `WireGuard`, `Office VPN`… It is only a label. |
| `info` | Any data you want to show. See [Send data](#send-data-info). |
| `description`, `version` | Short text. |
| `tags` | List of texts, without commas. |
| `icon` | One of those below. To show its real logo, see [Image](#image-put-apiv1iconid). |
| `repository` | GitHub `owner/repository`. |
| `docs_url` | Link to the documentation. |

Leaving a field out keeps its value and `null` clears it. A field that isn't in the table returns error 400. What
the person decides in the dashboard (alias, favorite, archived, tags it has changed) is never touched.

If the answer has `"ignored":true`, the person deleted that service in the dashboard and nothing was saved. It isn't an
error: take it out of your script, or leave it. They can let it back from Settings.

Icons: `server`, `database`, `hard-drive`, `container`, `box`, `cloud`, `globe`, `network`, `router`,
`wifi`, `cpu`, `monitor`, `activity`, `chart`, `thermometer`, `bell`, `shield`, `lock`, `key`, `zap`,
`git-branch`, `code`, `terminal`, `bug`, `wrench`, `bot`, `folder`, `file-text`, `archive`, `download`,
`upload`, `link`, `bookmark`, `book`, `rss`, `film`, `tv`, `music`, `headphones`, `image`, `camera`,
`gamepad`, `mail`, `message-circle`, `users`, `calendar`, `clock`, `map`, `shopping-bag`, `credit-card`,
`home`, `lightbulb`, `printer`, `utensils`, `heart`.

## Image: `PUT /api/v1/icon/ID`

The real logo of a service, instead of a drawing from the list. The service has to be registered first. The body is
the file itself: SVG, PNG, WebP, JPEG, GIF or ICO, up to 256 KB. Square, 128 pixels or more, and readable at a small
size on a white background.

```sh
. /etc/siurell.env
printf 'Authorization: Bearer %s\n' "$SIURELL_TOKEN" |
curl -sS --fail-with-body --max-time 10 -H @- -o /dev/null -w '%{http_code}\n' \
  -T logo.svg "$SIURELL_URL/api/v1/icon/jellyfin"
```

204 means it was received. **Send it once**, not on every report: the dashboard keeps it, even when the service is
down. If the person uploaded another image by hand, theirs stays.

## Report: `POST /api/v1/heartbeat`

With `ttl_seconds`, you have to report before it expires; every third of it is a good pace. If reports stop
arriving, the dashboard shows “No signal”.

```json
{"id":"jellyfin","status":"online"}
```

`status` can be `online` (default), `degraded` or `offline`. It also accepts `version` and `info`.

**Check the service before reporting**, on its own port. The machine or its IP responding says nothing about the
service, and neither does an `online` report sent without looking.

## Send data: `info`

`register` and `heartbeat` accept `info`, an object with any fields you want. They don't have to be declared
anywhere: the field name is the title and the value is displayed according to its shape.

```json
{"id": "crawler", "status": "online", "info": {
  "Matches": 12840,
  "Queue": "312 / 5000",
  "Memory (MB)": 271,
  "Last match": "2026-12-24T10:00:00Z",
  "Regions": [{"Region": "EUW", "Matches": 8120}, {"Region": "KR", "Matches": 4720}],
  "Last error": null
}}
```

| If you send | It shows |
|---|---|
| Number, text, `true` or `false` | The value |
| A number whose name ends in its unit: `"Memory (MB)": 271` | “Memory”, 271 MB |
| `"73%"` or `"412 / 931 GB"` | The value with a bar |
| Date with time, preferably in UTC: `"2026-12-24T10:00:00Z"` | “5 hours ago” |
| `http` or `https` address | A link |
| List of objects | A table |
| Object inside another | A section, up to 3 levels |

- Write field names in English, short and starting with a capital letter.
- Each `info` **fully replaces** the previous one. Leaving it out keeps it and `null` deletes it.
- Put what matters first: the first four simple values are shown on the card without opening it.
- Always use the same names and the same unit. Data is kept for two weeks, with at most one sample per minute, and
  you can see how each value has changed. For tables and lists only the latest is shown.
- Send amounts as numbers (`12840`, not `"12,840"`).
- 8 KB at most. Never passwords, keys or personal data.

## Programs without a port: crawlers, bots and tasks

There is no port to check, so the reliable way is for **the program itself to report every time it finishes a
round of work**. If it hangs, it stops reporting and “No signal” appears. Don't report from a separate thread: it
would keep saying everything is fine while the work is stuck.

`ttl_seconds` has to be longer than the slowest round. Using only the Python standard library:

```python
import json, os, urllib.error, urllib.request


def dashboard(path, **data):
    """Report to the dashboard. If it doesn't answer, the work goes on."""
    request = urllib.request.Request(
        f"{os.environ['SIURELL_URL']}/api/v1/{path}",
        json.dumps(data).encode(),
        {
            "Authorization": f"Bearer {os.environ['SIURELL_TOKEN']}",
            "Content-Type": "application/json",
        },
    )
    try:
        urllib.request.urlopen(request, timeout=10).close()
    except urllib.error.HTTPError as error:
        print("dashboard:", error.code, error.read().decode())
    except OSError as error:
        print("dashboard:", error)


# On startup, without "url" because there is nothing to open:
dashboard("register", id="crawler", name="Crawler", icon="bug", ttl_seconds=600)

# At the end of each round, at most once per minute:
dashboard("heartbeat", id="crawler", info={"Matches": 12840, "Queue": "312 / 5000"})
```

If something fails but the program goes on, send `status="degraded"` and the reason in `info`. The program needs
`SIURELL_URL` and `SIURELL_TOKEN` in its environment: with systemd, `EnvironmentFile=/etc/siurell.env`.

## Set it up with systemd

For services that do have a port.

A single script for all the services of the machine. `register` also counts as a report, so it is enough to
register what works and report what doesn't. The first time, the service has to be running.

`/usr/local/bin/siurell-register` (permissions 755):

```sh
#!/bin/sh
# Registers this machine's services in the dashboard and says whether they work.
set -u

send() { # PATH JSON
	response=$(printf 'Authorization: Bearer %s\n' "$SIURELL_TOKEN" |
		curl -sS --fail-with-body --max-time 10 -H @- -H 'Content-Type: application/json' \
			"$SIURELL_URL/api/v1/$1" -d "$2") && return
	echo "$1: $response" >&2
	return 1
}

# The service answers, not just the machine: a 401 (asks for a password) is fine, a 5xx error is not.
# -k: the certificate may be self-signed.
answers() {
	code=$(curl -sk -o /dev/null -w '%{http_code}' --max-time 5 "$1") && [ "$code" -lt 500 ]
}

# service ID LOCAL_URL JSON
service() {
	if answers "$2"; then
		send register "$3" || failed=1
	else
		send heartbeat "{\"id\":\"$1\",\"status\":\"offline\"}" || failed=1
	fi
}

failed=0
service jellyfin http://127.0.0.1:8096/ '{
  "id": "jellyfin", "name": "Jellyfin", "url": "http://100.64.0.2:8096/",
  "icon": "film", "network": "Tailscale", "ttl_seconds": 180
}'
exit "$failed"
```

`/etc/systemd/system/siurell-register.service`:

```ini
[Unit]
Description=Register services in the dashboard
Wants=network-online.target
After=network-online.target

[Service]
Type=oneshot
DynamicUser=yes
EnvironmentFile=/etc/siurell.env
ExecStart=/usr/local/bin/siurell-register
```

`/etc/systemd/system/siurell-register.timer`:

```ini
[Unit]
Description=Register services in the dashboard every minute

[Timer]
OnBootSec=30
OnUnitActiveSec=60
AccuracySec=5

[Install]
WantedBy=timers.target
```

```sh
sudo systemctl daemon-reload
sudo systemctl enable --now siurell-register.timer
sudo systemctl start siurell-register.service && echo OK
```

## Errors

Always `{"error":{"code":"…","message":"…"}}`, with the reason in English.

| Code | What to do |
|---|---|
| 400 | Malformed JSON or a field that doesn't exist. |
| 401 | The key is missing, wrong or revoked. Ask for another one; don't keep trying. |
| 404 | `heartbeat` or image for a service that isn't registered: use `register` first. |
| 413 | The image is over 256 KB. |
| 422 | A value isn't valid. The message says which one. |
| No response | The dashboard is off or can't be reached. Try again on the next report. |

## If a coding agent does it for you

1. Ask for the dashboard address and have the person save the key in `/etc/siurell.env`. Don't ask for it in the chat.
2. Use the easy way for whatever has a container or a systemd service. This page is only for the rest and for sending data.
3. Confirm with the person which programs to register and what data from each one they care about.
4. For programs without a port, add the reports to their own code. For the rest, create the script, service and timer above.
5. Run it once and check that it ends well. Stop a program and check that it shows as “Down”.
