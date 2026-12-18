"""Detect the games the logged-in account owns, using only the Steam client's local caches."""
from __future__ import annotations

import re
from dataclasses import dataclass
from pathlib import Path
from typing import Protocol

from yasam.packageinfo import UnsupportedFormat, package_app_ids

STORE_ART = "https://shared.cloudflare.steamstatic.com/store_item_assets/steam/apps"
_KEEP_TYPES = {"game", "application"}
_SCHEMA_RE = re.compile(r"UserGameStatsSchema_(\d+)\.bin$")


class AppsBackend(Protocol):
    def owns(self, appid: int) -> bool: ...
    def app_data(self, appid: int, key: str) -> str: ...


@dataclass
class GameInfo:
    appid: int
    name: str
    type: str
    has_achievements: bool
    cover: Path | None
    cover_url: str


def _schema_ids(steam_root: Path) -> set[int]:
    stats = Path(steam_root) / "appcache" / "stats"
    if not stats.is_dir():
        return set()
    return {int(m.group(1)) for p in stats.iterdir() if (m := _SCHEMA_RE.search(p.name))}


def candidate_app_ids(steam_root: Path) -> set[int]:
    ids = _schema_ids(steam_root)
    try:
        ids |= package_app_ids((Path(steam_root) / "appcache" / "packageinfo.vdf").read_bytes())
    except (OSError, UnsupportedFormat, ValueError, IndexError):
        pass
    return ids


def local_art(steam_root: Path, appid: int, name: str = "library_600x900.jpg") -> Path | None:
    base = Path(steam_root) / "appcache" / "librarycache" / str(appid)
    direct = base / name
    if direct.is_file():
        return direct
    if base.is_dir():
        return next((p for p in sorted(base.rglob(name)) if p.is_file()), None)
    return None


def store_art_url(appid: int, name: str = "library_600x900.jpg") -> str:
    return f"{STORE_ART}/{appid}/{name}"


def list_owned_games(backend: AppsBackend, steam_root: Path) -> list[GameInfo]:
    with_schema = _schema_ids(steam_root)
    games = []
    for appid in candidate_app_ids(steam_root):
        if not backend.owns(appid):
            continue
        kind = backend.app_data(appid, "type").lower()
        if kind not in _KEEP_TYPES:
            continue
        name = backend.app_data(appid, "name") or f"App {appid}"
        has_ach = backend.app_data(appid, "community_visible_stats") == "1" or appid in with_schema
        games.append(GameInfo(appid, name, kind, has_ach, local_art(steam_root, appid), store_art_url(appid)))
    games.sort(key=lambda g: (g.name.casefold(), g.appid))
    return games
