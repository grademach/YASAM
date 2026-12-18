from tests.kvwriter import dumps
from yasam import kv
from yasam.schema import icon_url, load_schema, parse_schema

ROOT = {
    "620": {
        "stats": {
            "1": {
                "type": "ACHIEVEMENTS",
                "bits": {
                    "0": {
                        "name": "ACH.A",
                        "display": {
                            "name": {"english": "Wake Up", "spanish": "Despierta", "token": "T"},
                            "desc": {"english": "Survive"},
                            "icon": "a.jpg",
                            "icon_gray": "a_gray.jpg",
                            "hidden": "1",
                        },
                    },
                    "1": {"name": "ACH.B", "permission": 2, "display": {"name": "Plain", "hidden": 0}},
                },
            },
            "2": {"type": "INT", "name": "kills", "min": 0, "max": 100, "default": 3, "incrementonly": 1,
                  "display": {"name": "Kills"}},
            "3": {"type": "FLOAT", "name": "dist", "min": "0.5", "permission": 1},
        }
    }
}


def test_parses_achievement_bits():
    s = parse_schema(ROOT, 620, "spanish")
    a, b = s.achievements
    assert (a.id, a.name, a.description, a.icon, a.icon_gray, a.hidden) == (
        "ACH.A", "Despierta", "Survive", "a.jpg", "a_gray.jpg", True)
    assert (b.name, b.description, b.hidden) == ("Plain", "", False)


def test_localized_falls_back_to_english_then_id():
    s = parse_schema(ROOT, 620, "german")
    assert s.achievements[0].name == "Wake Up"
    root = {"1": {"stats": {"1": {"type": "ACHIEVEMENTS", "bits": {"0": {"name": "X", "display": {}}}}}}}
    assert parse_schema(root, 1).achievements[0].name == "X"


def test_old_int_types():
    root = {"7": {"stats": {
        "1": {"type_int": 4, "bits": {"0": {"name": "OLD", "display": {"name": "Old"}}}},
        "2": {"type": 2, "name": "f"},
        "3": {"type": 3, "name": "avg"},
    }}}
    s = parse_schema(root, 7)
    assert [a.id for a in s.achievements] == ["OLD"]
    assert [(x.id, x.kind) for x in s.stats] == [("f", "float"), ("avg", "avgrate")]


def test_stats_limits_and_flags():
    s = parse_schema(ROOT, 620)
    kills, dist = s.stats
    assert (kills.id, kills.name, kills.kind, kills.min, kills.max, kills.default, kills.increment_only) == (
        "kills", "Kills", "int", 0, 100, 3, True)
    assert (dist.name, dist.kind, dist.min, dist.max, dist.increment_only) == ("dist", "float", 0.5, None, False)


def test_protected_permission():
    s = parse_schema(ROOT, 620)
    assert [a.protected for a in s.achievements] == [False, True]
    assert [x.protected for x in s.stats] == [False, True]


def test_load_schema_from_disk(tmp_path):
    d = tmp_path / "appcache" / "stats"
    d.mkdir(parents=True)
    (d / "UserGameStatsSchema_620.bin").write_bytes(dumps(ROOT))
    assert kv.load_binary(d / "UserGameStatsSchema_620.bin")
    s = load_schema(tmp_path, 620, "english")
    assert len(s.achievements) == 2


def test_missing_file_returns_none(tmp_path):
    assert load_schema(tmp_path, 620, "english") is None


def test_icon_url():
    assert icon_url(620, "a.jpg") == "https://cdn.steamstatic.com/steamcommunity/public/images/apps/620/a.jpg"
    assert icon_url(620, "") == ""
