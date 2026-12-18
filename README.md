# YASAM

Yet Another Steam Achievement Manager, for Linux. View, unlock and lock achievements and edit
stats for the games on your Steam account, from a GTK4/libadwaita app or the command line.

Inspired by [gibbed's Steam Achievement Manager](https://github.com/gibbed/SteamAchievementManager).

## How it works

- Talks to the **running Steam client** through `steamclient.so`, the same way SAM does on Windows.
  No API key, no Steam Web API, no game files touched.
- Finds your games **locally**: app ids from Steam's `appcache/packageinfo.vdf`, filtered by asking
  the client which ones you own.
- Each opened game runs in its own small worker process, because Steam binds one AppID per
  process. While a game is open in YASAM, Steam shows you as playing it.
- The only network requests are images from Steam's CDN (covers not cached locally, achievement icons).

## Requirements

- Linux with the native Steam client running and logged in
- Python 3.12+, GTK 4, libadwaita 1.7+, PyGObject (from your distro, e.g. `python-gobject`, `libadwaita`)
- [uv](https://docs.astral.sh/uv/)

## Run

```sh
uv venv --system-site-packages   # so the system PyGObject is visible
uv sync
uv run yasam                     # GUI
```

Optional desktop entry: copy `data/io.github.yasam.Yasam.desktop` to `~/.local/share/applications/`
and make sure `yasam` is on your `PATH` (or edit `Exec=`).

## GUI

- **Picker:** every owned game, with cover art. Search by name or AppID. The star toggle hides games
  without achievements. `Ctrl+O` opens any AppID, `Ctrl+R` reloads.
- **Game page:** name, description, unlock date, global unlock percentage, hidden and protected tags.
  Flip switches, or use *Unlock all*, *Lock all* and *Invert* (they act on the achievements currently
  listed, so you can search or filter first).
- **Nothing is written right away.** Changes are staged in the bottom bar, and *Apply…* shows a
  confirmation listing everything that will change before it is stored on Steam.
- **Remove cheated achievements:** from a row's menu, or the eraser button. Pick an achievement you
  know was unlocked by a cheat; every unlocked achievement with the same unlock time (optionally
  within a few seconds) is staged for locking. This is a plain timestamp match, not cheat detection.
- **Stats:** edit values within the game's limits (min, max, increase only).
- Protected achievements and stats (set by the game's servers only) are read-only.

## CLI

```sh
uv run yasam list [--all]                         # owned games (--all includes ones without achievements)
uv run yasam show 620                             # achievements, state, unlock time, global %
uv run yasam unlock 620 ACH.WAKE_UP ACH.HI_FIVE   # asks [y/N] before writing
uv run yasam lock 620 --all
uv run yasam uncheat 620 ACH.HI_FIVE --tolerance 5
```

Add `--yes` to skip the confirmation.

## Development

```sh
uv run pytest
```

## Notes

Changing achievements affects your public Steam profile, and some communities or games may not like
it. Use it on your own account and at your own risk.
