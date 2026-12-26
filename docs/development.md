# Development guide

An Axum server with SQLite serves the API and a Leptos web app (rendered in the browser). Everything is Rust.

## Run it

You need Rust and [Trunk](https://trunkrs.dev).

```sh
rustup target add wasm32-unknown-unknown
(cd crates/web && trunk build --cargo-profile web)
cargo build --release -p siurell-server
scripts/demo.py   # http://127.0.0.1:8090, password "demo-password"
```

`scripts/demo.py` fills it with made-up machines and services in a temporary folder. To open one to visitors, each with
their own copy, see [`demo/compose.yaml`](../demo/compose.yaml). To start empty:

```sh
mkdir -p /tmp/siurell
SIURELL_DATA_DIR=/tmp/siurell SIURELL_WEB_DIR=dist cargo run -p siurell-server
```

Restart the server after building the web app: it computes the hashes of the scripts for the security policy when it
starts, and without that you get a blank page.

## Where things are

| Where | What |
|---|---|
| `crates/shared` | Types of the API and common rules. It is the contract: the server and the web app use it. |
| `crates/shared/src/apps.txt` | Known apps: image, name, logo, port and description. One line each. |
| `crates/shared/src/endpoints.rs` | Every route, as shown in the web app. A test checks it against the router and `openapi.yaml`. |
| `crates/server/src/app.rs` | State, router and `testing::TestApp`, a whole application with SQLite in memory. |
| `crates/server/src/auth.rs` | Session. The `Admin` extractor protects each private route. |
| `crates/server/src/api/` | One module per resource. |
| `crates/server/src/docker.rs`, `agent.rs` | Reading containers, and `siurell agent`, which sends them. |
| `crates/web/src/store.rs`, `api.rs` | Global state and calls: `store.get/post/patch/delete`. |
| `crates/web/src/reach.rs` | Checks from the browser whether each service can be reached. |
| `crates/web/src/pages/`, `styles/` | One page, one Rust file and one CSS file. |
| `crates/web/styles/themes/` | One file per built-in theme, over the base styles. |
| `crates/shared/src/theme.rs` | What a person's own theme can say, and its limits. |
| `crates/web/src/dress.rs` | Turns one of those into CSS. |
| `crates/web/src/studio.rs`, `styles/studio.css` | The editor. It lives in a shadow root, so the theme doesn't change it. |
| `migrations/` | SQLite schema. A published migration never changes: add another one. |
| `agent/` | The script for machines with systemd and its installer. |

Comments and test names are in Spanish, the language it was first written in. What people see is in English. New
comments in English are welcome.

## Decisions

- **The server never opens the address of a service to see if it works.** The browser checks that it can be reached, and
  its machine says whether it is running. The server only opens an address when the person asks for its name and logo.
- **Nothing from third parties in the web app**: no CDN, fonts or scripts from outside. The security policy also blocks
  `style="…"` attributes: use classes or `style:property=value`.
- The session cookie is `HttpOnly; SameSite=Strict`, and `Secure` when the request comes over HTTPS.
- The status of a service is `unknown` if it doesn't register with `ttl_seconds`. `stale` is computed when reading.
- `SIURELL_LISTEN` accepts `IP:PORT%INTERFACE` to answer only on one interface.
- Each address answers 64 connections at a time and the rest wait. An idle one is closed after 30 seconds.
- Measurements are kept in memory and written in batches, to spare SD cards.

## Check

```sh
cargo fmt --check
cargo clippy --workspace --exclude siurell-web --all-targets
cargo clippy -p siurell-web --target wasm32-unknown-unknown --all-targets
cargo test --workspace
cargo build -p siurell-server && sh tests/api.sh   # end to end, with the real server
```
