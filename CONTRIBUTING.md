# Contributing

Thanks for wanting to help. The easiest and most useful contributions:

- **Add an app it doesn't recognize**: one line in [`crates/shared/src/apps.txt`](crates/shared/src/apps.txt) with
  its image, name, logo in [Dashboard Icons](https://dashboardicons.com), port and a short description.
- **Report something that doesn't work**, saying how you installed it and what you expected.
- **Suggest an idea** in an issue before writing a big change, so that nobody works for nothing.

To build it, see [docs/development.md](docs/development.md). Before sending a change:

1. The checks at the end of that guide pass.
2. If it changes how something looks, add a screenshot. Check it in the six themes, light and dark, and on a phone.
   `scripts/demo.py` has data for it.
3. If it adds a route, describe it in `docs/openapi.yaml` and `crates/shared/src/endpoints.rs`.

What it isn't meant to be: a tool to manage containers, a dashboard with many users, or a program that phones home.

## Versions

Three numbers, as in `1.4.2`:

- The first changes with a rewrite or a big milestone. `1.0.0` will be the first version considered finished.
- The second, when there are new features: one, or several that were ready around the same time.
- The third, for everything else: fixes, changes to a feature that was already there, and small things.

## License

Your changes are published under the same license, the [AGPL 3.0 or later](LICENSE).
