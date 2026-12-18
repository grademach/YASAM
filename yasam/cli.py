"""Command-line interface. With no arguments it starts the GUI."""
from __future__ import annotations

import argparse
import sys
import textwrap
from datetime import datetime
from pathlib import Path

from yasam.changes import CHEAT_DISCLAIMER, plan_all, same_time
from yasam.model import GameData
from yasam.steam.native import SteamError


def _default_factory(appid: int):
    from yasam.steam import SteamClient

    return SteamClient(appid)


def _default_root() -> Path:
    from yasam.steam import steam_root

    return steam_root()


def _when(ts: int) -> str:
    return datetime.fromtimestamp(ts).strftime("%Y-%m-%d %H:%M:%S") if ts else ""


def _parser() -> argparse.ArgumentParser:
    p = argparse.ArgumentParser(prog="yasam", description="Steam Achievement Manager for Linux")
    sub = p.add_subparsers(dest="cmd")
    sub.add_parser("gui", help="open the graphical interface (default)")
    ls = sub.add_parser("list", help="list owned games")
    ls.add_argument("--all", action="store_true", help="include games without known achievements")
    show = sub.add_parser("show", help="show a game's achievements")
    show.add_argument("appid", type=int)
    for name, verb in (("unlock", "unlock"), ("lock", "lock")):
        c = sub.add_parser(name, help=f"{verb} achievements")
        c.add_argument("appid", type=int)
        c.add_argument("ids", nargs="*", help="achievement API names")
        c.add_argument("--all", action="store_true", help=f"{verb} every achievement")
        c.add_argument("--yes", "-y", action="store_true", help="do not ask for confirmation")
    u = sub.add_parser("uncheat", help="lock achievements unlocked at the same time as a given one")
    u.add_argument("appid", type=int)
    u.add_argument("anchor", help="an achievement API name unlocked by a cheat")
    u.add_argument("--tolerance", type=int, default=0, metavar="SECONDS")
    u.add_argument("--yes", "-y", action="store_true")
    return p


def _confirm_and_apply(client, game: GameData, plan: dict[str, bool], yes: bool, input_fn) -> int:
    from yasam.service import apply

    if not plan:
        print("Nothing to change.")
        return 0
    unlock = [a for a in game.achievements if plan.get(a.id) is True]
    lock = [a for a in game.achievements if plan.get(a.id) is False]
    for title, items in (("Unlock", unlock), ("Lock", lock)):
        if items:
            print(f"{title} ({len(items)}):")
            for a in items:
                print(f"  {a.name}  [{a.id}]")
    if not yes:
        answer = input_fn(f"Apply {len(plan)} change(s) to your Steam account? [y/N] ")
        if answer.strip().lower() not in ("y", "yes"):
            print("Aborted, nothing was changed.")
            return 1
    apply(client, plan, {})
    print(f"Stored {len(plan)} change(s).")
    return 0


def main(argv: list[str] | None = None, client_factory=None, root: Path | None = None, input_fn=input) -> int:
    args = _parser().parse_args(sys.argv[1:] if argv is None else argv)
    if args.cmd in (None, "gui"):
        from yasam.ui.app import run

        return run()
    factory = client_factory or _default_factory
    from yasam.service import load_game

    client = None
    try:
        steam_dir = root if root is not None else _default_root()
        if args.cmd == "list":
            from yasam.games import list_owned_games

            client = factory(0)
            for g in list_owned_games(client, steam_dir):
                if args.all or g.has_achievements:
                    mark = " " if g.has_achievements else "-"
                    print(f"{g.appid:>8} {mark} {g.name}")
            return 0

        client = factory(args.appid)
        game = load_game(client, args.appid, steam_dir, with_global=args.cmd == "show")
        if args.cmd == "show":
            done = sum(a.achieved for a in game.achievements)
            print(f"{game.name} ({game.appid}): {done} / {len(game.achievements)} unlocked")
            for a in game.achievements:
                box = "[x]" if a.achieved else "[ ]"
                pct = f"{a.global_percent:5.1f}%" if a.global_percent is not None else "      "
                flags = " (protected)" if a.protected else ""
                print(f"{box} {pct} {a.name}{flags}  [{a.id}]  {_when(a.unlock_time)}")
                if a.description:
                    print(f"            {a.description}")
            return 0

        if args.cmd == "uncheat":
            print(textwrap.fill(CHEAT_DISCLAIMER, 88))
            print()
            matches = same_time(game.achievements, args.anchor, args.tolerance)
            plan = {a.id: False for a in matches}
            return _confirm_and_apply(client, game, plan, args.yes, input_fn)

        target = args.cmd == "unlock"
        if args.all:
            plan = plan_all(game.achievements, target)
        else:
            if not args.ids:
                print("Give achievement IDs or --all.", file=sys.stderr)
                return 2
            unknown = [i for i in args.ids if game.achievement(i) is None]
            if unknown:
                print(f"Unknown achievement(s): {', '.join(unknown)}", file=sys.stderr)
                return 2
            protected = [i for i in args.ids if game.achievement(i).protected]
            for i in protected:
                print(f"Skipping protected achievement {i}", file=sys.stderr)
            plan = {i: target for i in args.ids
                    if i not in protected and game.achievement(i).achieved != target}
        return _confirm_and_apply(client, game, plan, args.yes, input_fn)
    except (SteamError, ValueError) as e:
        print(f"yasam: {e}", file=sys.stderr)
        return 2
    finally:
        if client is not None:
            client.close()


if __name__ == "__main__":
    sys.exit(main())
