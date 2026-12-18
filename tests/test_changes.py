import pytest

from tests.factories import ach, game, stat
from yasam.changes import PendingChanges, plan_all, plan_invert, same_time, validate_stat
from yasam.model import GameData


def test_plan_all_skips_protected_and_noops():
    achs = [ach("a"), ach("b", achieved=True, t=5), ach("c", protected=True)]
    assert plan_all(achs, True) == {"a": True}
    assert plan_all(achs, False) == {"b": False}


def test_invert():
    achs = [ach("a"), ach("b", achieved=True, t=5), ach("c", protected=True)]
    assert plan_invert(achs) == {"a": True, "b": False}


def test_pending_drops_noop():
    a = ach("a", achieved=True, t=1)
    p = PendingChanges()
    p.set_achievement(a, False)
    assert p.achievements == {"a": False} and p.count == 1
    p.set_achievement(a, True)
    assert p.achievements == {} and p.count == 0


def test_pending_ignores_protected():
    p = PendingChanges()
    p.set_achievement(ach("a", protected=True), True)
    p.set_stat(stat("s", protected=True), 5)
    assert p.count == 0


def test_pending_split():
    a, b = ach("a"), ach("b", achieved=True, t=3)
    s = stat("kills", value=1)
    g = game([a, b], [s])
    p = PendingChanges()
    p.update({"a": True, "b": False}, g)
    p.set_stat(s, 9)
    to_unlock, to_lock, stat_changes = p.split(g)
    assert [x.id for x in to_unlock] == ["a"]
    assert [x.id for x in to_lock] == ["b"]
    assert stat_changes == [(s, 1, 9)]
    assert p.count == 3
    p.clear()
    assert p.count == 0


def test_same_time_exact():
    achs = [ach("a", True, 1000), ach("b", True, 1000), ach("c", True, 1001), ach("d"),
            ach("e", True, 1000, protected=True)]
    assert [x.id for x in same_time(achs, "a")] == ["a", "b"]


def test_same_time_tolerance():
    achs = [ach("a", True, 1000), ach("b", True, 1030), ach("c", True, 970), ach("d", True, 1100)]
    assert [x.id for x in same_time(achs, "a", tolerance_s=30)] == ["c", "a", "b"]


def test_same_time_rejects_locked_anchor():
    with pytest.raises(ValueError):
        same_time([ach("a")], "a")
    with pytest.raises(ValueError):
        same_time([ach("a", achieved=True, t=0)], "a")
    with pytest.raises(ValueError):
        same_time([ach("a", True, 5)], "missing")


def test_validate_stat_bounds():
    s = stat("k", value=5, min=0, max=10)
    assert validate_stat(s, "7") == 7
    with pytest.raises(ValueError, match="at most 10"):
        validate_stat(s, 11)
    with pytest.raises(ValueError, match="at least 0"):
        validate_stat(s, -1)
    with pytest.raises(ValueError, match="number"):
        validate_stat(s, "abc")


def test_validate_stat_increment_only():
    s = stat("k", value=5, increment_only=True)
    assert validate_stat(s, 6) == 6
    with pytest.raises(ValueError, match="only increase"):
        validate_stat(s, 4)


def test_validate_stat_int_fraction():
    with pytest.raises(ValueError, match="whole number"):
        validate_stat(stat("k"), "1.5")
    assert validate_stat(stat("f", kind="float"), "1.5") == 1.5


def test_gamedata_roundtrip():
    g = game([ach("a", True, 3, pct=12.5)], [stat("s", 2, min=0, max=4)])
    assert GameData.from_dict(g.to_dict()) == g
