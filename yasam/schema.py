"""Achievement and stat definitions from Steam's UserGameStatsSchema_<appid>.bin."""
from __future__ import annotations

from dataclasses import dataclass
from pathlib import Path
from typing import Literal

from yasam.kv import load_binary

StatKind = Literal["int", "float", "avgrate"]

_TYPE_NAMES = {"INT": 1, "FLOAT": 2, "AVGRATE": 3, "ACHIEVEMENTS": 4, "GROUPACHIEVEMENTS": 5}
_KINDS: dict[int, StatKind] = {1: "int", 2: "float", 3: "avgrate"}
ICON_BASE = "https://cdn.steamstatic.com/steamcommunity/public/images/apps"


@dataclass
class AchievementDef:
    id: str
    name: str
    description: str
    icon: str
    icon_gray: str
    hidden: bool
    permission: int

    @property
    def protected(self) -> bool:
        return self.permission & 3 != 0


@dataclass
class StatDef:
    id: str
    name: str
    kind: StatKind
    min: int | float | None
    max: int | float | None
    increment_only: bool
    default: int | float
    permission: int

    @property
    def protected(self) -> bool:
        return self.permission & 3 != 0


@dataclass
class Schema:
    achievements: list[AchievementDef]
    stats: list[StatDef]


def icon_url(appid: int, icon: str) -> str:
    return f"{ICON_BASE}/{appid}/{icon}" if icon else ""


def _localized(node, language: str, fallback: str) -> str:
    if isinstance(node, dict):
        for lang in (language, "english"):
            value = node.get(lang)
            if isinstance(value, str) and value:
                return value
        return fallback
    if isinstance(node, str) and node:
        return node
    return fallback


def _int(value, default: int = 0) -> int:
    try:
        return int(float(value))
    except (TypeError, ValueError):
        return default


def _bool(value) -> bool:
    return _int(value) != 0


def _number(value, kind: StatKind):
    if value is None or value == "":
        return None
    try:
        return int(float(value)) if kind == "int" else float(value)
    except (TypeError, ValueError):
        return None


def _stat_type(stat: dict) -> int:
    raw = stat.get("type")
    if isinstance(raw, str) and raw.upper() in _TYPE_NAMES:
        return _TYPE_NAMES[raw.upper()]
    return _int(stat.get("type_int", raw))


def parse_schema(root: dict, appid: int, language: str = "english") -> Schema:
    stats_node = root.get(str(appid), {}).get("stats", {})
    achievements: list[AchievementDef] = []
    stats: list[StatDef] = []
    for stat in stats_node.values():
        if not isinstance(stat, dict):
            continue
        kind = _stat_type(stat)
        if kind in (4, 5):
            bits = stat.get("bits", {})
            for bit in bits.values() if isinstance(bits, dict) else ():
                if not isinstance(bit, dict) or not bit.get("name"):
                    continue
                ach_id = str(bit["name"])
                display = bit.get("display", {}) if isinstance(bit.get("display"), dict) else {}
                achievements.append(AchievementDef(
                    id=ach_id,
                    name=_localized(display.get("name"), language, ach_id),
                    description=_localized(display.get("desc"), language, ""),
                    icon=str(display.get("icon", "")),
                    icon_gray=str(display.get("icon_gray", "")),
                    hidden=_bool(display.get("hidden", 0)),
                    permission=_int(bit.get("permission", 0)),
                ))
        elif kind in _KINDS:
            stat_kind = _KINDS[kind]
            stat_id = str(stat.get("name", ""))
            if not stat_id:
                continue
            display = stat.get("display", {}) if isinstance(stat.get("display"), dict) else {}
            stats.append(StatDef(
                id=stat_id,
                name=_localized(display.get("name"), language, stat_id),
                kind=stat_kind,
                min=_number(stat.get("min"), stat_kind),
                max=_number(stat.get("max"), stat_kind),
                increment_only=_bool(stat.get("incrementonly", 0)),
                default=_number(stat.get("default"), stat_kind) or 0,
                permission=_int(stat.get("permission", 0)),
            ))
    return Schema(achievements, stats)


def schema_path(steam_root: Path, appid: int) -> Path:
    return Path(steam_root) / "appcache" / "stats" / f"UserGameStatsSchema_{appid}.bin"


def load_schema(steam_root: Path, appid: int, language: str = "english") -> Schema | None:
    path = schema_path(steam_root, appid)
    if not path.is_file():
        return None
    try:
        return parse_schema(load_binary(path), appid, language)
    except (ValueError, IndexError, OSError):
        return None
