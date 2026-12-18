# YASAM

Steam Achievement Manager for Linux. Unlock, lock and edit stats for games on your Steam account.
Inspired by [gibbed's SAM](https://github.com/gibbed/SteamAchievementManager).

## Requirements

Steam running and logged in, Python 3.12+, GTK 4, libadwaita 1.7+, PyGObject, [uv](https://docs.astral.sh/uv/).

## Run

```sh
uv venv --system-site-packages
uv sync
uv run yasam
```

## CLI

```sh
yasam list [--all]
yasam show <appid>
yasam unlock <appid> (<ID>... | --all) [--yes]
yasam lock <appid> (<ID>... | --all) [--yes]
yasam uncheat <appid> <ID> [--tolerance SECONDS] [--yes]
```

Changes are always confirmed before they're written to Steam.
