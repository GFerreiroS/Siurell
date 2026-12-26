<p align="center"><img src="crates/web/app/icons/rider.svg" width="112" alt=""></p>
<h1 align="center">Siurell</h1>
<p align="center">A home page for your servers: what runs on them, where it is, and whether you can reach it.</p>
<p align="center"><b><a href="https://demosiurell.gferreiro.com">Try the demo</a></b><br>
No password. You get your own copy with made-up machines: change whatever you want, it's deleted when you leave.</p>

![Siurell with the Cupertino theme](docs/img/cupertino.webp)

- **Finds your services by itself.** It reads your Docker containers and systemd services and proposes them with their
  name, logo and address. You tick the ones you want.
- **Or paste an address.** It looks up the name and the logo. It also imports from Homepage, Dashy and Homer.
- **Watches your machines.** Processor, memory, disks, temperature and network, with two weeks of history.
- **Tells you when something goes down**, in the browser and on Discord, and how long it was down.
- **Checks from where you are.** Your browser is the one that tries each service, so “reachable” means reachable for you.
- **A Home you arrange yourself.** Services, machines, calendar, weather, notes… Drag them and give them the size you want.
- **Small.** A 7 MB image, one SQLite file and about 10 MB of memory. It started life on a board with 512 MB.

No configuration files, no accounts, no telemetry.

## Install

With Docker, on amd64, arm64 or armv7:

```sh
curl -fsSLO https://raw.githubusercontent.com/GFerreiroS/Siurell/main/compose.yaml
docker compose up -d
```

Open `http://YOUR-SERVER:8080`, choose a password, and it will show you the containers it has found.

Do this on a network you trust: until you choose the password, anyone who can open the page could choose it. If you
prefer, set `SIURELL_SETUP: console` and create it with `docker exec -it siurell siurell set-password`.

[Every setting, reverse proxies, backups and how to run it without Docker](docs/install.md).

## Add your other machines

In the web app, go to **Machines** and press **Add machine**. Give it an address and a user, and Siurell signs in once
over SSH, shows you what is running there and, if you say so, installs a [small script](agent/agent.sh) that sends
the status of the machine and its services. Your password or key is used in that moment and never saved.

If you'd rather not give it SSH, it also gives you one command to paste on the machine: one for any Linux with systemd,
and another for Docker. Either way the script opens no ports and takes no orders: it only sends.

Programs of your own can also report by themselves with a couple of lines and show any value you want on their card. See
[Reporting from a machine or a program](docs/registration.md).

## Six themes, and yours

Each one has its own menu, search, drawings and Home, and you can change the main color and the background.

| Cupertino | Game | Mosaic |
|---|---|---|
| ![](docs/img/cupertino.webp) | ![](docs/img/game.webp) | ![](docs/img/mosaic.webp) |

| Desktop | Paper | Neobrutalism |
|---|---|---|
| ![](docs/img/desktop.webp) | ![](docs/img/paper.webp) | ![](docs/img/brutal.webp) |

**Make your own** with the mouse: pick anything on the page and change its color, shape, letter, animation or place while
you watch. A theme is a small file you can share, and there is room for your own CSS. See [Themes](docs/themes.md).

![The theme editor](docs/img/editor.webp)

## The rest

![History of a machine](docs/img/machine.webp)

- Sign in with a passkey, or with a password and a code from your phone.
- Ctrl+K opens anything: services, machines, settings or a web search.
- Calendar with the public holidays of almost any country, and import and export of `.ics` files.
- Follow GitHub repositories: releases, issues and failing builds.
- Everything the web app does is in a documented [API](docs/api.md).
- Install it on your phone or computer from the browser menu.

## Is it for me?

Siurell is for one person or one household, with one password. It has no users with different permissions. It shows and
watches your services, but it doesn't start, stop or update them. If you need alerts by many channels or checks from
several places, use it together with something like Uptime Kuma.

## Help and contributing

Try it without installing anything on your servers: `scripts/demo.py` starts one full of made-up machines. See
[CONTRIBUTING.md](CONTRIBUTING.md) to build it and send changes, and [SECURITY.md](SECURITY.md) to report a
vulnerability.

## License

[GNU AGPL 3.0 or later](LICENSE). The work of others it carries is in [CREDITS.md](CREDITS.md).

A *siurell* is a clay whistle from Mallorca, painted white with strokes of red and green.
