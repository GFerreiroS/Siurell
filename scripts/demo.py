#!/usr/bin/env python3
"""A Siurell full of made-up machines and services, to try it or to take screenshots.

    cd crates/web && trunk build && cd ../.. && cargo build --release -p siurell-server
    scripts/demo.py            # http://127.0.0.1:8090, password "demo-password"

Everything lives in a temporary folder that is deleted on exit (Ctrl+C).

With --public it is the demo that anyone can visit: see demo/compose.yaml.
"""

import argparse
import datetime
import http.cookiejar
import http.server
import json
import math
import os
import pathlib
import random
import shutil
import signal
import sqlite3
import subprocess
import tempfile
import threading
import time
import urllib.error
import urllib.request

ROOT = pathlib.Path(__file__).resolve().parent.parent
PASSWORD = "demo-password"
DAY = 86400

# name, id, address, cores, memory (GiB), disks (mount, GiB, used), system, processor, idle load, temperature
MACHINES = [
    ("Attic", "attic", "192.168.1.10", 4, 32, [("/", 118, 0.41), ("/tank", 14900, 0.68)], "Debian GNU/Linux 13", "Intel(R) N100", 14, 47),
    ("Workshop", "workshop", "192.168.1.20", 12, 64, [("/", 931, 0.37)], "Ubuntu 26.04 LTS", "AMD Ryzen 5 7600", 22, 56),
    ("Raspberry Pi", "raspberry-pi", "192.168.1.30", 4, 8, [("/", 59, 0.52)], "Raspberry Pi OS 13", "Cortex-A76", 9, 51),
    ("Cloud", "cloud", "203.0.113.7", 2, 4, [("/", 40, 0.83)], "Alpine Linux 3.24", "ARM Neoverse-N1", 31, None),
]

# machine, name, page?, section, favourite, usual response (ms), description
SERVICES = [
    ("attic", "Jellyfin", 1, "Media", 1, 18, "Movies and TV shows"),
    ("attic", "Immich", 1, "Media", 1, 32, "Photos and videos"),
    ("attic", "Audiobookshelf", 1, "Media", 0, 21, "Audiobooks and podcasts"),
    ("attic", "Nextcloud", 1, "Home", 1, 74, "Files, calendar and contacts"),
    ("attic", "Paperless-ngx", 1, "Home", 0, 41, "Documents"),
    ("workshop", "Forgejo", 1, "Work", 1, 12, "Git repositories"),
    ("workshop", "Grafana", 1, "Work", 0, 26, "Charts"),
    ("workshop", "Open WebUI", 1, "Work", 0, 38, "Chat with your own models"),
    ("workshop", "code-server", 1, "Work", 0, 15, "Visual Studio Code in the browser"),
    ("raspberry-pi", "Home Assistant", 1, "Home", 1, 28, "Smart home"),
    ("raspberry-pi", "AdGuard Home", 1, "Home", 0, 9, "Blocks ads for the whole network"),
    ("raspberry-pi", "Zigbee2MQTT", 1, "Home", 0, 17, "Zigbee devices"),
    ("cloud", "Vaultwarden", 1, "Home", 1, 61, "Passwords"),
    ("cloud", "Uptime Kuma", 1, "Work", 0, 58, "Watches services"),
    ("attic", "PostgreSQL", 0, None, 0, 0, "Database"),
    ("attic", "Nightly backup", 0, None, 0, 0, "Copies everything to the cloud"),
    ("raspberry-pi", "Mosquitto", 0, None, 0, 0, "MQTT messages"),
    ("cloud", "Caddy", 0, None, 0, 0, "Web server"),
]

# Their logos in dashboardicons.com. Without --icons, Siurell finds them on its own.
ICONS = {
    "Paperless-ngx": "paperless-ngx",
    "code-server": "coder",
    "Zigbee2MQTT": "zigbee2mqtt",
    "PostgreSQL": "postgresql",
    "Mosquitto": "mqtt",
    "Nightly backup": None,
}

INFO = {
    "Jellyfin": {"Playing": 2, "Movies": 846, "Shows": 97, "Transcoding": "35%"},
    "Immich": {"Photos": 48210, "Videos": 3127, "Storage": "412 / 931 GB"},
    "Forgejo": {"Repositories": 38, "Open issues": 12, "Runners": "2 / 3"},
    "Home Assistant": {"Living room (°C)": 21.4, "Power (W)": 486, "Lights on": 3, "Devices": 64},
    "AdGuard Home": {"Blocked": "18%", "Queries today": 41872},
    "Nightly backup": {"Copied (GB)": 12.6, "Took (min)": 23, "Space left": "61%"},
}


class Page(http.server.BaseHTTPRequestHandler):
    """Every demo service opens this page, so the browser sees them all answer."""

    def do_GET(self):
        body = b"<!doctype html><title>Demo</title><p>This service only exists in the demo.</p>"
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    do_HEAD = do_GET

    def log_message(self, *_):
        pass


class Api:
    def __init__(self, base):
        self.base, self.csrf = base, ""
        self.open = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar())).open

    def __call__(self, method, path, body=None, token=None):
        headers = {"Content-Type": "application/json", "X-CSRF-Token": self.csrf}
        if token:
            headers = {"Content-Type": "application/json", "Authorization": f"Bearer {token}"}
        data = None if body is None else json.dumps(body).encode()
        request = urllib.request.Request(f"{self.base}/api/v1{path}", data, headers, method=method)
        try:
            with self.open(request, timeout=30) as response:
                text = response.read()
        except urllib.error.HTTPError as error:
            raise SystemExit(f"{method} {path}: {error.code} {error.read().decode()}")
        return json.loads(text) if text else None

    def upload(self, path, data):
        headers = {"Content-Type": "application/octet-stream", "X-CSRF-Token": self.csrf}
        self.open(urllib.request.Request(f"{self.base}/api/v1{path}", data, headers, method="PUT"), timeout=30).close()


def icon(name):
    return ICONS.get(name, name.lower().replace(" ", "-"))


def fetch_icons(folder):
    folder.mkdir(parents=True, exist_ok=True)
    for _, name, *_ in SERVICES:
        if icon(name):
            url = f"https://cdn.jsdelivr.net/gh/homarr-labs/dashboard-icons/png/{icon(name)}.png"
            with urllib.request.urlopen(url, timeout=30) as response:
                (folder / f"{icon(name)}.png").write_bytes(response.read())


def iso(at):
    return datetime.datetime.fromtimestamp(at, datetime.UTC).strftime("%Y-%m-%dT%H:%M:%SZ")


def report(machine, at):
    """What a machine would say at that moment: quiet at night, busier in the evening."""
    name, _, _, cores, memory, disks, system, processor, idle, heat = machine
    hour = (at % DAY) / 3600
    wave = 0.5 + 0.5 * math.sin((hour - 14) / 24 * 2 * math.pi)
    noise = random.Random(f"{name}{int(at) // 60}")
    cpu = min(96, idle * (0.5 + 1.3 * wave) + abs(noise.gauss(0, 5)) + (38 if noise.random() < 0.02 else 0))
    total = memory * 1048576
    out = {
        "cpu": round(cpu, 1),
        "cores": [round(max(0, min(100, noise.gauss(cpu, 9))), 1) for _ in range(cores)],
        "mem_total_kib": total,
        "mem_used_kib": int(total * (0.38 + idle / 100 + 0.12 * wave + noise.uniform(-0.01, 0.01))),
        "disks": [{"mount": m, "total_kib": size * 1048576, "used_kib": int(size * 1048576 * used)} for m, size, used in disks],
        "load": round(cpu / 100 * cores, 2),
        "net_rx": round(abs(noise.gauss(900_000, 700_000)) * (0.3 + wave)),
        "net_tx": round(abs(noise.gauss(300_000, 250_000)) * (0.3 + wave)),
        "uptime_secs": 41 * DAY + int(at % DAY),
        "hostname": machine[1],
        "os": system,
        "cpu_model": processor,
        "kernel": "6.18.4",
        "arch": "aarch64" if machine[1] in ("cloud", "raspberry-pi") else "x86_64",
    }
    if heat:
        out["temp_c"] = round(heat + cpu / 9 + noise.uniform(-1, 1), 1)
    return out


def info_at(name, at):
    """The values that make sense as a chart move a little."""
    noise, out = random.Random(f"{name}{int(at) // 300}"), {}
    for key, value in INFO[name].items():
        if isinstance(value, (int, float)) and value < 1000:
            value = round(value * noise.uniform(0.85, 1.15), 1 if isinstance(value, float) else None)
        out[key] = value
    return out


def history(db_path, ids, now):
    """Two weeks of measurements, written straight into the database while the server is stopped."""
    db = sqlite3.connect(db_path)
    start = now - 14 * DAY
    for machine in MACHINES:
        rows = []
        for at in range(start, now - 60, 300):
            rows.append((machine[1], iso(at - at % 60), json.dumps(report(machine, at))))
        for at in range(now - 6 * 3600, now - 60, 60):
            rows.append((machine[1], iso(at - at % 60), json.dumps(report(machine, at))))
        db.executemany("INSERT OR REPLACE INTO machine_info VALUES (?, ?, ?)", rows)
    long_ago = iso(now - 45 * DAY)
    db.execute("UPDATE services SET created_at = ?", (long_ago,))
    db.execute("UPDATE hosts SET created_at = ?", (long_ago,))
    db.execute("UPDATE _sqlx_migrations SET installed_on = ?", (long_ago.replace("T", " ").rstrip("Z"),))
    for host, name, page, _, favourite, usual, _ in SERVICES:
        service, noise = ids[name], random.Random(name)
        if page:
            rows = [
                (host, service, at - at % 60, max(2, int(usual * noise.lognormvariate(0, 0.28))))
                for at in range(start, now, 600)
            ]
            db.executemany("INSERT OR REPLACE INTO latency VALUES (?, ?, ?, ?)", rows)
            opens = [(host, service, now // DAY - d, noise.randint(1, 9 if favourite else 2)) for d in range(20)]
            db.executemany("INSERT OR REPLACE INTO service_opens VALUES (?, ?, ?, ?)", opens)
        if name in INFO:
            rows = [
                (host, service, iso(at - at % 300), json.dumps(info_at(name, at))) for at in range(start, now, 1800)
            ]
            db.executemany("INSERT OR REPLACE INTO service_info VALUES (?, ?, ?, ?)", rows)

    def event(kind, host, name, title, detail, began, minutes):
        service = ids.get(name)
        end = None if minutes is None else iso(began + minutes * 60)
        db.execute(
            "INSERT INTO events (kind, host_id, service_id, title, detail, started_at, ended_at, told_start, told_end)"
            " VALUES (?, ?, ?, ?, ?, ?, ?, 1, 1)",
            (kind, host, service, title, detail, iso(began), end),
        )
        if service:
            finish = None if minutes is None else began + minutes * 60
            db.execute("INSERT INTO downtime VALUES (?, ?, ?, ?)", (host, service, began, finish))

    event("service", "workshop", "Grafana", "Grafana", "Down", now - 5 * 3600, 14)
    event("service", "raspberry-pi", "Zigbee2MQTT", "Zigbee2MQTT", "Down", now - 2 * DAY, 47)
    event("machine", "cloud", None, "Cloud", "No signal", now - 6 * DAY, 9)
    event("service", "attic", "Nextcloud", "Nextcloud", "Down", now - 9 * DAY, 128)
    db.commit()
    db.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--port", type=int, default=8090)
    parser.add_argument("--binary", default=str(ROOT / "target/release/siurell"))
    parser.add_argument("--web", default=str(ROOT / "dist"))
    parser.add_argument("--public", metavar="URL", help="open it to visitors at this address, each with their own copy")
    parser.add_argument("--icons", type=pathlib.Path, help="folder with the logos, if it can't reach the internet")
    parser.add_argument("--fetch-icons", type=pathlib.Path, metavar="FOLDER", help="save the logos there and exit")
    args = parser.parse_args()
    if args.fetch_icons:
        return fetch_icons(args.fetch_icons)
    signal.signal(signal.SIGTERM, lambda *_: (_ for _ in ()).throw(KeyboardInterrupt))

    data = pathlib.Path(tempfile.mkdtemp(prefix="siurell-demo-"))
    environment = {k: v for k, v in os.environ.items() if not k.startswith("SIURELL_")} | {
        "SIURELL_DATA_DIR": str(data),
        "SIURELL_WEB_DIR": args.web,
        "SIURELL_LISTEN": f"127.0.0.1:{args.port}",
        "SIURELL_SELF_NAME": "",
        "SIURELL_DOCKER": "",
    }
    base = f"http://127.0.0.1:{args.port}"

    def start():
        child = subprocess.Popen([args.binary], env=environment, stdout=subprocess.DEVNULL)
        for _ in range(100):
            if child.poll() is not None:
                raise SystemExit("Siurell didn't start. Is the port taken?")
            try:
                urllib.request.urlopen(f"{base}/healthz", timeout=2).close()
                return child
            except OSError:
                time.sleep(0.1)
        raise SystemExit("Siurell doesn't answer.")

    def stop(child):
        child.terminate()
        child.wait(15)

    pages = http.server.ThreadingHTTPServer(("127.0.0.1", args.port + 1), Page)
    threading.Thread(target=pages.serve_forever, daemon=True).start()
    child = start()
    try:
        api = Api(base)
        api("POST", "/setup", {"password": PASSWORD})
        api.csrf = api("POST", "/login", {"password": PASSWORD})["csrf_token"]
        keys, ids = {}, {}
        for machine in MACHINES:
            api("POST", "/hosts", {"id": machine[1], "name": machine[0], "address": machine[2]})
            keys[machine[1]] = api("POST", "/tokens", {"host_id": machine[1]})["secret"]
        for host, name, page, section, favourite, _, description in SERVICES:
            slug = name.lower().replace(" ", "-")
            url = f"http://{slug}.localhost:{args.port + 1}/" if page else None
            if page and args.public:
                url = f"{args.public.rstrip('/')}/example/{slug}"
            body = {"host_id": host, "id": slug, "name": name, "url": url, "description": description}
            ids[name] = api("POST", "/services", body)["id"]
            api("PATCH", f"/services/{host}/{ids[name]}", {"favorite": bool(favourite), "section": section})
            if args.icons and icon(name):
                api.upload(f"/services/{host}/{ids[name]}/icon", (args.icons / f"{icon(name)}.png").read_bytes())
        now = int(time.time())

        def day(offset):
            return (datetime.date.today() + datetime.timedelta(offset)).isoformat()

        for title, offset, hours in [
            ("Bin day", 1, None),
            ("Dentist", 2, ("10:00", "10:45")),
            ("Dinner with Ana", 4, ("20:30", "23:00")),
            ("Renew the domain", 9, None),
            ("Trip to the mountains", 12, None),
        ]:
            start_at, end_at = (day(offset), day(offset)) if not hours else (f"{day(offset)}T{hours[0]}", f"{day(offset)}T{hours[1]}")
            event = {"title": title, "all_day": not hours, "start": start_at, "end": end_at, "repeat": "never", "zone": "Europe/Lisbon"}
            api("POST", "/calendar/events", event)
        api("PUT", "/weather", {"name": "Lisbon", "region": "Portugal", "latitude": 38.72, "longitude": -9.13})
        if not args.icons:
            api("PUT", "/holidays", {"country": "PT"})
        if not args.icons:
            time.sleep(8)  # the logos arrive on their own
        stop(child)
        history(next(data.glob("*.db")), ids, now)
        if args.public:
            environment |= {"SIURELL_DEMO": "1", "SIURELL_SSH": "off", "SIURELL_LISTEN": f"0.0.0.0:{args.port}"}
            environment |= {k: v for k, v in os.environ.items() if k == "SIURELL_TRUSTED_PROXIES"}
        child = start()
        print(f"{base}  password: {PASSWORD}  (Ctrl+C to stop)", flush=True)
        while child.poll() is None:
            at = time.time()
            if args.public and at - now > DAY:
                break  # Docker starts it again, with today's dates
            for machine in MACHINES:
                api("POST", "/machine", report(machine, at), keys[machine[1]])
            for host, name, *_ in SERVICES:
                body = {"id": ids[name], "name": name, "ttl_seconds": 60}
                if name in INFO:
                    body["info"] = info_at(name, at)
                api("POST", "/register", body, keys[host])
            time.sleep(10)
    except KeyboardInterrupt:
        pass
    finally:
        if child.poll() is None:
            stop(child)
        pages.shutdown()
        shutil.rmtree(data, ignore_errors=True)


if __name__ == "__main__":
    main()
