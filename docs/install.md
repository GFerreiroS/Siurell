# Installing Siurell

- [With Docker](#with-docker)
- [Settings](#settings)
- [Behind a reverse proxy](#behind-a-reverse-proxy)
- [Docker access](#docker-access)
- [Names for your containers](#names-for-your-containers)
- [Backups](#backups)
- [Forgotten password](#forgotten-password)
- [Updating](#updating)
- [Without Docker](#without-docker)

## With Docker

Copy [`compose.yaml`](../compose.yaml) to an empty folder on your server and run `docker compose up -d` there. The page
is at `http://YOUR-SERVER:8080`.

Everything it stores is in the `siurell` volume. The program runs with a read-only root and without any
capability.

## Settings

Almost everything is changed in the web app. These are the ones it needs before it starts, as environment variables:

| Variable | By default | What it does |
|---|---|---|
| `SIURELL_SELF_NAME` | The name of the machine | How the machine it runs on is called. Empty: it isn't shown. |
| `SIURELL_DOCKER` | `/var/run/docker.sock` | Where Docker is: a socket or `tcp://host:port`. Empty: it doesn't look. |
| `SIURELL_TRUSTED_PROXIES` | None | Addresses or ranges of your reverse proxy, separated by commas. |
| `SIURELL_SETUP` | From the web | `console`: the first password can only be created with `siurell set-password`. |
| `SIURELL_SSH` | On | `off`: it can't connect to other machines over SSH. Pasting the command still works. |
| `SIURELL_LISTEN` | `127.0.0.1:8080`; `0.0.0.0:8080` in the image | Addresses it answers on, separated by commas. |
| `SIURELL_DATA_DIR` | `/var/lib/siurell`; `/data` in the image | Where the database is. |
| `SIURELL_WEB_DIR` | `/usr/share/siurell/web` | The files of the web app. |
| `SIURELL_COMPONENTS` | `/usr/share/siurell/components.json` | What a system image of your own has inside. [See below](#inside-a-system-image-of-your-own). |

## Behind a reverse proxy

Siurell has to be at the root of its own name, such as `home.example.com`; it doesn't work under a path like
`example.com/siurell`. Your proxy must keep the original name, in `Host` or in `X-Forwarded-Host`: without it, changes
are rejected because they seem to come from another website.

Also tell Siurell where your proxy is with `SIURELL_TRUSTED_PROXIES`. That way it knows the address of whoever signs in,
so that someone guessing passwords doesn't lock you out, and it marks the session cookie as HTTPS only.

**Caddy**

```
home.example.com {
	reverse_proxy siurell:8080
}
```

**nginx**

```nginx
location / {
	proxy_pass http://siurell:8080;
	proxy_set_header Host $host;
	proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
	proxy_set_header X-Forwarded-Proto $scheme;
	client_max_body_size 0; # to be able to restore a backup
}
```

**Traefik**, as labels in `compose.yaml`:

```yaml
labels:
  traefik.enable: "true"
  traefik.http.routers.siurell.rule: Host(`home.example.com`)
  traefik.http.routers.siurell.entrypoints: websecure
  traefik.http.services.siurell.loadbalancer.server.port: "8080"
```

In the three cases, if the proxy is another container: `SIURELL_TRUSTED_PROXIES: 172.16.0.0/12`.

If Siurell is on `https`, the browser limits what it can check. Chrome lets it check the services of your local network
if you allow it when it asks. In other browsers, services on `http` or with their own certificate open the same, but are
shown as “Can't check”, unless their machine reports them.

## Over a VPN

Siurell works the same over Tailscale, WireGuard or any other: it only needs the machines to reach each other, and that
is up to you. When you add a service you can say which one it goes through. It is a label: it filters the list and
reminds you what to connect when nothing on it responds.

To answer only on the VPN, without Docker, add its interface to the address:
`SIURELL_LISTEN=10.8.0.1:8080%wg0`. It can start before the VPN does: it waits for it, and comes back if it restarts.

## Connecting machines over SSH

**Add machine** can sign in to a Linux machine, look at what runs on it and install the script that reports it.

- The password, the private key and the sudo password travel in the request, live in memory while it lasts, and are
  gone when it ends. They aren't written to the database, the logs or the backups, so you'll be asked again next time.
- Before you write any of them you see the fingerprint of the machine, to check it's the right one. Siurell refuses to
  go on if it changes in between.
- To look around it runs [`look.sh`](../agent/look.sh), which changes nothing. Only if you accept does it run
  [`install.sh`](../agent/install.sh), the same one the pasted command uses. Both can be read in the window itself.
- Siurell keeps no access to the machine. The machine keeps a key that can only report about itself.

What you write goes from your browser to Siurell: open it through HTTPS, a VPN or the machine itself. If you'd rather
it could never do this, for example because the web app is open to the internet, set `SIURELL_SSH=off`.

## Docker access

Siurell only asks Docker for the list of containers and which ports they open. But whoever can talk to that
socket can do anything on the machine, and `:ro` doesn't prevent it: it only protects the file. If that worries you,
put a proxy that only allows reading in between:

```yaml
services:
  siurell:
    # …the rest as it was, without the line of docker.sock
    environment:
      SIURELL_DOCKER: tcp://docker-proxy:2375
  docker-proxy:
    image: tecnativa/docker-socket-proxy
    restart: unless-stopped
    environment:
      CONTAINERS: 1
      INFO: 1
    volumes:
      - /var/run/docker.sock:/var/run/docker.sock:ro
```

Or remove the socket and add the services by hand.

## Names for your containers

Siurell knows the most common images. For the rest, or to choose something else, add labels to the container. It also
understands the ones from Homepage (`homepage.name`, `homepage.href`…).

```yaml
labels:
  siurell.name: Movies
  siurell.href: https://movies.example.com
  siurell.description: Movies and TV shows
  siurell.icon: jellyfin # name in dashboardicons.com
  siurell.group: Media
```

Without `siurell.href`, it uses the address in the Traefik rule and, if there is none, the open port.

## Backups

In **Settings**, download a copy of everything in one file. In the same place you can go back to a copy, also in a new
installation. It contains the password (hashed) and the keys of your machines: keep it somewhere safe.

To do it from a script, use [`GET /api/v1/backup`](api.md). If you copy the volume instead, stop the container first:
the database is three files that go together.

## Protecting the sign-in

- **Passkeys**, in **Settings, Access**: get in with your fingerprint, your face or a password manager such as Bitwarden,
  without the password or a code. Browsers only allow them on `https` and with a name, not an IP address, and each one
  works only at the address where you added it. Once you have one, the sign-in page asks for it as soon as it opens.
- **Two-step sign-in**, in the same place: besides the password, a code from an app on your phone. Turn it on if Siurell
  can be reached from the internet, also if you use passkeys: the password still works. It gives you eight recovery codes for when you don't have the phone.
- **Failed attempts**: every 5 in a row you have to wait longer, from 5 minutes to a day. Someone trying passwords
  doesn't lock you out: the browsers where you've already signed in have their own attempts.
- **Where you're signed in**: the list of browsers, to sign out any of them.
- **Alerts**: signing in from a new browser and too many failures show up in Activity, and in Discord if you use it.
- Passwords that anyone would try first aren't accepted.

If only you are going to use it, the best protection is that nobody else can reach it: open it only on your VPN.

Lost both the phone and the recovery codes? On the machine that runs it: `docker exec siurell siurell two-step-off`.

## Forgotten password

```sh
docker exec -it siurell siurell set-password
```

It closes every open session.

## Updating

Once a day Siurell asks GitHub if there is a new version and tells you in **Settings** and in Activity, and in Discord if
you use it. GitHub only sees your server's IP address, and nothing is installed by itself. You can turn it off in Settings.

```sh
docker compose pull && docker compose up -d
```

The database is updated on its own when it starts. It can't go back to an older version, so download a copy first.

## Without Docker

Build it (see [development.md](development.md)) and put the program in `/usr/local/bin/siurell` and the contents of
`dist/` in `/usr/share/siurell/web`. Then, `/etc/systemd/system/siurell.service`:

```ini
[Unit]
Description=Siurell
Wants=network-online.target
After=network-online.target

[Service]
DynamicUser=yes
StateDirectory=siurell
Environment=SIURELL_LISTEN=0.0.0.0:8080
ExecStart=/usr/local/bin/siurell
Restart=always
NoNewPrivileges=yes
ProtectSystem=strict
ProtectHome=yes

[Install]
WantedBy=multi-user.target
```

With this it can't see Docker containers. Connect the machine to itself, like any other, from **Machines**.

## Inside a system image of your own

If you build a whole system with Siurell in it, with Buildroot or Yocto for example, leave a list of what it has in
`SIURELL_COMPONENTS`. **Machines** then has one more tab, **Software**, with the version of each thing and the latest one:

```json
[
  {
    "id": "busybox", "name": "BusyBox", "about": "Shell and basic commands", "version": "1.38.0",
    "latest": { "project": "Buildroot/busybox" }
  },
  {
    "id": "linux", "name": "Linux", "about": "Kernel", "version": "7.3.11",
    "latest": { "page": {
      "url": "https://www.kernel.org/releases.json", "before": "\"version\": \"", "after": "\"",
      "series": true, "link": "https://www.kernel.org/"
    } }
  }
]
```

Only `id` and `version` are needed. `latest` says where to look, every 12 hours:

- `project`: a project of [release-monitoring.org](https://release-monitoring.org), by its number or as
  `distribution/package`.
- `page`: an address with every version, each one between `before` and `after`. Trial versions are skipped. With `series`,
  a version is up to date if it is the last of its own series.

For `linux`, the version shown is the one that is running.
