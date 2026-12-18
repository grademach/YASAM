"""Runtime state of a game's achievements and stats, serializable for the worker protocol."""
from __future__ import annotations

from dataclasses import asdict, dataclass, field


@dataclass
class AchievementState:
    id: str
    name: str
    description: str
    icon_url: str
    icon_gray_url: str
    hidden: bool
    protected: bool
    achieved: bool
    unlock_time: int
    global_percent: float | None = None


@dataclass
class StatState:
    id: str
    name: str
    kind: str
    value: int | float
    min: int | float | None
    max: int | float | None
    increment_only: bool
    protected: bool


@dataclass
class GameData:
    appid: int
    name: str
    achievements: list[AchievementState] = field(default_factory=list)
    stats: list[StatState] = field(default_factory=list)
    has_schema: bool = True

    def to_dict(self) -> dict:
        return asdict(self)

    @classmethod
    def from_dict(cls, d: dict) -> GameData:
        return cls(
            appid=d["appid"],
            name=d["name"],
            achievements=[AchievementState(**a) for a in d.get("achievements", [])],
            stats=[StatState(**s) for s in d.get("stats", [])],
            has_schema=d.get("has_schema", True),
        )

    def achievement(self, ach_id: str) -> AchievementState | None:
        return next((a for a in self.achievements if a.id == ach_id), None)

    def stat(self, stat_id: str) -> StatState | None:
        return next((s for s in self.stats if s.id == stat_id), None)
