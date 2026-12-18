"""Per-game worker process. Steam binds one AppID per process, so each opened game gets one.

Protocol: one JSON object per line. Requests {"id", "cmd", ...}; responses {"id", "ok", "data"|"error"}.
Commands: load; apply (achievements, stats, kinds), which answers with the reloaded game.
"""
from __future__ import annotations

import json
import os
import sys
from pathlib import Path

from yasam.service import apply, load_game
from yasam.steam.native import SteamError


def serve(client_factory, stdin, stdout, appid: int, steam_root: Path) -> None:
    client, init_error = None, None
    try:
        client = client_factory()
    except SteamError as e:
        init_error = str(e)

    def reply(msg: dict) -> None:
        stdout.write(json.dumps(msg) + "\n")
        stdout.flush()

    try:
        for line in stdin:
            if not line.strip():
                continue
            try:
                req = json.loads(line)
            except json.JSONDecodeError:
                continue
            rid = req.get("id")
            if init_error is not None:
                reply({"id": rid, "ok": False, "error": init_error})
                continue
            try:
                cmd = req.get("cmd")
                if cmd == "load":
                    data = load_game(client, appid, steam_root).to_dict()
                elif cmd == "apply":
                    apply(client, req.get("achievements", {}), req.get("stats", {}), req.get("kinds", {}))
                    data = load_game(client, appid, steam_root).to_dict()
                else:
                    reply({"id": rid, "ok": False, "error": f"Unknown command {cmd}"})
                    continue
                reply({"id": rid, "ok": True, "data": data})
            except (SteamError, KeyError, ValueError) as e:
                reply({"id": rid, "ok": False, "error": str(e).strip("'\"")})
    finally:
        if client is not None:
            client.close()


def main(argv: list[str] | None = None) -> None:
    argv = sys.argv[1:] if argv is None else argv
    appid = int(argv[0])
    # Keep the protocol on a private copy of stdout; anything Steam prints goes to stderr.
    proto = os.fdopen(os.dup(sys.stdout.fileno()), "w", buffering=1)
    os.dup2(sys.stderr.fileno(), sys.stdout.fileno())
    from yasam.steam import SteamClient, steam_root

    try:
        root = steam_root()
    except SteamError as e:
        err = str(e)

        def factory():
            raise SteamError(err)
        serve(factory, sys.stdin, proto, appid, Path("."))
        return
    serve(lambda: SteamClient(appid), sys.stdin, proto, appid, root)


if __name__ == "__main__":
    main()
