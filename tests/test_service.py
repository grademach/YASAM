import pytest

from tests.fakes import FakeClient
from tests.kvwriter import dumps
from yasam.service import apply, load_game
from yasam.steam.native import SteamError

SCHEMA = {"620": {"stats": {
    "1": {"type": "ACHIEVEMENTS", "bits": {
        "0": {"name": "A", "display": {"name": "Alpha", "desc": "First", "icon": "a.jpg",
                                       "icon_gray": "ag.jpg", "hidden": 1}},
        "1": {"name": "B", "permission": 2, "display": {"name": "Beta"}},
    }},
    "2": {"type": "INT", "name": "kills", "min": 0, "max": 10, "display": {"name": "Kills"}},
}}}


def root_with_schema(tmp_path):
    d = tmp_path / "appcache" / "stats"
    d.mkdir(parents=True)
    (d / "UserGameStatsSchema_620.bin").write_bytes(dumps(SCHEMA))
    return tmp_path


def test_load_game_merges_schema_and_state(tmp_path):
    client = FakeClient(achievements={"A": [True, 123, "", "", False], "B": [False, 0, "", "", False]},
                        stats={"kills": 4}, percents={"A": 12.5})
    g = load_game(client, 620, root_with_schema(tmp_path))
    assert g.name == "Portal 2" and g.has_schema
    a, b = g.achievements
    assert (a.id, a.name, a.description, a.hidden, a.achieved, a.unlock_time, a.global_percent) == (
        "A", "Alpha", "First", True, True, 123, 12.5)
    assert a.icon_url.endswith("/620/a.jpg") and a.icon_gray_url.endswith("/620/ag.jpg")
    assert (b.protected, b.global_percent) == (True, None)
    assert [(s.id, s.value, s.max) for s in g.stats] == [("kills", 4, 10)]


def test_load_game_without_schema(tmp_path):
    client = FakeClient(achievements={"X": [False, 0, "Ex", "Desc", True]})
    g = load_game(client, 620, tmp_path, with_global=False)
    assert not g.has_schema and g.stats == []
    (x,) = g.achievements
    assert (x.name, x.description, x.hidden, x.icon_url) == ("Ex", "Desc", True, "")


def test_load_game_skips_schema_achievements_unknown_to_steam(tmp_path):
    client = FakeClient(achievements={"A": [False, 0, "", "", False]}, stats={})
    g = load_game(client, 620, root_with_schema(tmp_path), with_global=False)
    assert [a.id for a in g.achievements] == ["A"]
    assert g.stats == []


def test_apply_sets_and_stores():
    client = FakeClient(achievements={"A": [False, 0, "", "", False]}, stats={"kills": 1})
    apply(client, {"A": True}, {"kills": 5}, kinds={"kills": "int"})
    assert client.calls == [("set_achievement", "A", True), ("set_stat", "kills", 5), "store"]


def test_apply_propagates_store_failure():
    client = FakeClient(achievements={"A": [False, 0, "", "", False]}, fail_store=True)
    with pytest.raises(SteamError):
        apply(client, {"A": True}, {})


def test_apply_rolls_back_on_failure():
    client = FakeClient(achievements={"A": [False, 0, "", "", False], "B": [True, 5, "", "", False]},
                        stats={"kills": 1})
    with pytest.raises(SteamError):
        apply(client, {"A": True, "B": False, "MISSING": True}, {"kills": 3}, kinds={"kills": "int"})
    assert client.achs["A"][0] is False and client.achs["B"][0] is True
    assert client.stats["kills"] == 1
    assert client.stored == 0
