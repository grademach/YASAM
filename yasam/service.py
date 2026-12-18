"""Game-level operations on a SteamClient bound to that game. Used by the worker and the CLI."""
from __future__ import annotations

from pathlib import Path

from yasam.model import AchievementState, GameData, StatState
from yasam.schema import icon_url, load_schema
from yasam.steam.native import SteamError


def load_game(client, appid: int, steam_root: Path, with_global: bool = True) -> GameData:
    client.request_stats()
    language = client.language()
    name = client.app_data(appid, "name") or f"App {appid}"
    ids = client.achievement_ids()
    percents = client.global_percentages(ids) if with_global and ids else {}
    schema = load_schema(steam_root, appid, language)
    known = set(ids)
    achievements: list[AchievementState] = []

    if schema is not None:
        defs = [d for d in schema.achievements if d.id in known]
        defined = {d.id for d in defs}
        for d in defs:
            achieved, when = client.get_achievement(d.id)
            achievements.append(AchievementState(
                id=d.id, name=d.name, description=d.description,
                icon_url=icon_url(appid, d.icon), icon_gray_url=icon_url(appid, d.icon_gray),
                hidden=d.hidden, protected=d.protected, achieved=achieved, unlock_time=when,
                global_percent=percents.get(d.id)))
        missing = [i for i in ids if i not in defined]
    else:
        missing = ids

    for ach_id in missing:
        achieved, when = client.get_achievement(ach_id)
        achievements.append(AchievementState(
            id=ach_id, name=client.achievement_attr(ach_id, "name") or ach_id,
            description=client.achievement_attr(ach_id, "desc"), icon_url="", icon_gray_url="",
            hidden=client.achievement_attr(ach_id, "hidden") == "1", protected=False,
            achieved=achieved, unlock_time=when, global_percent=percents.get(ach_id)))

    stats: list[StatState] = []
    for d in schema.stats if schema else []:
        try:
            value = client.get_stat(d.id, "int" if d.kind == "int" else "float")
        except (SteamError, KeyError):
            continue
        stats.append(StatState(id=d.id, name=d.name, kind=d.kind, value=value, min=d.min, max=d.max,
                               increment_only=d.increment_only, protected=d.protected))
    return GameData(appid=appid, name=name, achievements=achievements, stats=stats,
                    has_schema=schema is not None)


def apply(client, achievements: dict[str, bool], stats: dict[str, int | float],
          kinds: dict[str, str] | None = None) -> None:
    """Write staged changes and store them. kinds maps stat id to "int"/"float"/"avgrate"."""
    kinds = kinds or {}
    for ach_id, achieved in achievements.items():
        client.set_achievement(ach_id, achieved)
    for stat_id, value in stats.items():
        kind = kinds.get(stat_id, "int" if isinstance(value, int) else "float")
        client.set_stat(stat_id, "int" if kind == "int" else "float", value)
    if achievements or stats:
        client.store()
