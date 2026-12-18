from tests.fakes import FakeBackend
from tests.kvwriter import dumps, packageinfo
from yasam.games import candidate_app_ids, list_owned_games, local_art


def make_root(tmp_path, apps=(10, 20, 30, 40, 50)):
    cache = tmp_path / "appcache"
    (cache / "stats").mkdir(parents=True)
    (cache / "packageinfo.vdf").write_bytes(
        packageinfo({1: {"1": {"appids": {str(i): a for i, a in enumerate(apps)}}}}))
    return tmp_path


def test_candidates_include_schema_files(tmp_path):
    root = make_root(tmp_path, apps=(10,))
    (root / "appcache" / "stats" / "UserGameStatsSchema_77.bin").write_bytes(dumps({}))
    assert candidate_app_ids(root) == {10, 77}


def test_candidates_without_packageinfo(tmp_path):
    (tmp_path / "appcache" / "stats").mkdir(parents=True)
    assert candidate_app_ids(tmp_path) == set()


def test_lists_only_owned_games_and_apps(tmp_path):
    root = make_root(tmp_path)
    backend = FakeBackend({
        10: {"name": "Zeta", "type": "Game"},
        20: {"name": "alpha", "type": "game"},
        30: {"name": "Proton", "type": "Tool"},
        40: {"name": "Wallpaper", "type": "Application"},
        50: {"name": "Not mine", "type": "Game"},
    }, owned={10, 20, 30, 40})
    games = list_owned_games(backend, root)
    assert [(g.appid, g.name) for g in games] == [(20, "alpha"), (40, "Wallpaper"), (10, "Zeta")]


def test_has_achievements_hint(tmp_path):
    root = make_root(tmp_path, apps=(10, 20, 30))
    (root / "appcache" / "stats" / "UserGameStatsSchema_30.bin").write_bytes(dumps({}))
    backend = FakeBackend({
        10: {"name": "A", "type": "game", "community_visible_stats": "1"},
        20: {"name": "B", "type": "game"},
        30: {"name": "C", "type": "game"},
    }, owned={10, 20, 30})
    hints = {g.appid: g.has_achievements for g in list_owned_games(backend, root)}
    assert hints == {10: True, 20: False, 30: True}


def test_local_art_finds_nested_and_cover_url(tmp_path):
    root = make_root(tmp_path, apps=(10, 20))
    lib = root / "appcache" / "librarycache"
    (lib / "10").mkdir(parents=True)
    (lib / "10" / "library_600x900.jpg").write_bytes(b"x")
    (lib / "20" / "abc").mkdir(parents=True)
    (lib / "20" / "abc" / "library_600x900.jpg").write_bytes(b"x")
    assert local_art(root, 10) == lib / "10" / "library_600x900.jpg"
    assert local_art(root, 20) == lib / "20" / "abc" / "library_600x900.jpg"
    assert local_art(root, 30) is None
    backend = FakeBackend({10: {"name": "A", "type": "game"}, 20: {"name": "B", "type": "game"}}, {10, 20})
    g = list_owned_games(backend, root)[0]
    assert g.cover == lib / "10" / "library_600x900.jpg"
    assert g.cover_url.endswith("/steam/apps/10/library_600x900.jpg")
