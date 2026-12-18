"""Pure planning logic: what an action would change. Shared by the GUI and the CLI."""
from __future__ import annotations

from collections.abc import Iterable

from yasam.model import AchievementState, GameData, StatState

CHEAT_DISCLAIMER = (
    "This is a simple timestamp match, not cheat detection. It selects every unlocked achievement "
    "whose unlock time is within the chosen window of the one you picked. It does not use any "
    "advanced heuristics, so achievements you earned legitimately at the same moment will be "
    "selected too, and cheated ones unlocked at other times will not. Review the list before applying."
)


def plan_all(achs: Iterable[AchievementState], achieved: bool) -> dict[str, bool]:
    return {a.id: achieved for a in achs if not a.protected and a.achieved != achieved}


def plan_invert(achs: Iterable[AchievementState]) -> dict[str, bool]:
    return {a.id: not a.achieved for a in achs if not a.protected}


def same_time(achs: Iterable[AchievementState], anchor_id: str, tolerance_s: int = 0) -> list[AchievementState]:
    """Unlocked, editable achievements whose unlock time is within tolerance_s of the anchor's."""
    achs = list(achs)
    anchor = next((a for a in achs if a.id == anchor_id), None)
    if anchor is None:
        raise ValueError(f"Unknown achievement {anchor_id}")
    if not anchor.achieved or anchor.unlock_time <= 0:
        raise ValueError(f"{anchor.name} is not unlocked, or Steam has no unlock time for it")
    matches = [
        a for a in achs
        if a.achieved and not a.protected and a.unlock_time > 0
        and abs(a.unlock_time - anchor.unlock_time) <= max(0, tolerance_s)
    ]
    return sorted(matches, key=lambda a: (a.unlock_time, a.name.casefold()))


def _fmt(value: int | float) -> str:
    return f"{value:g}" if isinstance(value, float) else str(value)


def validate_stat(s: StatState, raw: str | int | float) -> int | float:
    try:
        number = float(str(raw).strip())
    except ValueError:
        raise ValueError(f"{s.name}: enter a number") from None
    if s.kind == "int":
        if not number.is_integer():
            raise ValueError(f"{s.name}: must be a whole number")
        value: int | float = int(number)
    else:
        value = number
    if s.min is not None and value < s.min:
        raise ValueError(f"{s.name}: must be at least {_fmt(s.min)}")
    if s.max is not None and value > s.max:
        raise ValueError(f"{s.name}: must be at most {_fmt(s.max)}")
    if s.increment_only and value < s.value:
        raise ValueError(f"{s.name}: this stat can only increase (currently {_fmt(s.value)})")
    return value


class PendingChanges:
    """Staged edits; an entry exists only while it differs from the current state."""

    def __init__(self) -> None:
        self.achievements: dict[str, bool] = {}
        self.stats: dict[str, int | float] = {}

    @property
    def count(self) -> int:
        return len(self.achievements) + len(self.stats)

    def set_achievement(self, a: AchievementState, achieved: bool) -> None:
        if a.protected:
            return
        if a.achieved == achieved:
            self.achievements.pop(a.id, None)
        else:
            self.achievements[a.id] = achieved

    def update(self, plan: dict[str, bool], game: GameData) -> None:
        for ach_id, achieved in plan.items():
            a = game.achievement(ach_id)
            if a is not None:
                self.set_achievement(a, achieved)

    def set_stat(self, s: StatState, value: int | float) -> None:
        if s.protected:
            return
        if value == s.value:
            self.stats.pop(s.id, None)
        else:
            self.stats[s.id] = value

    def target_achieved(self, a: AchievementState) -> bool:
        return self.achievements.get(a.id, a.achieved)

    def clear(self) -> None:
        self.achievements.clear()
        self.stats.clear()

    def split(self, game: GameData):
        to_unlock = [a for a in game.achievements if self.achievements.get(a.id) is True]
        to_lock = [a for a in game.achievements if self.achievements.get(a.id) is False]
        stat_changes = [(s, s.value, self.stats[s.id]) for s in game.stats if s.id in self.stats]
        return to_unlock, to_lock, stat_changes
