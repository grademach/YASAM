from tests.fakes import FakeClient
from yasam.cli import main


def make(tmp_path, **kw):
    client = FakeClient(achievements={
        "A": [False, 0, "Alpha", "first", False],
        "B": [True, 1000, "Beta", "", False],
        "C": [True, 1000, "Gamma", "", False],
        "D": [True, 5000, "Delta", "", False],
    }, **kw)
    return client, dict(client_factory=lambda appid: client, root=tmp_path)


def test_show_lists_achievements(tmp_path, capsys):
    client, deps = make(tmp_path)
    assert main(["show", "620"], **deps) == 0
    out = capsys.readouterr().out
    assert "Alpha" in out and "Beta" in out and "1 / 4" not in out and "3 / 4 unlocked" in out


def test_unlock_prompts_and_aborts_on_no(tmp_path, capsys):
    client, deps = make(tmp_path)
    assert main(["unlock", "620", "A"], input_fn=lambda _: "n", **deps) == 1
    assert client.stored == 0
    assert "Unlock (1)" in capsys.readouterr().out


def test_unlock_yes_applies(tmp_path):
    client, deps = make(tmp_path)
    assert main(["unlock", "620", "A", "--yes"], **deps) == 0
    assert client.achs["A"][0] is True and client.stored == 1


def test_unknown_id_is_error(tmp_path, capsys):
    client, deps = make(tmp_path)
    assert main(["unlock", "620", "NOPE", "--yes"], **deps) == 2
    assert "NOPE" in capsys.readouterr().err
    assert client.stored == 0


def test_lock_all_confirmed(tmp_path):
    client, deps = make(tmp_path)
    assert main(["lock", "620", "--all"], input_fn=lambda _: "y", **deps) == 0
    assert [v[0] for v in client.achs.values()] == [False] * 4


def test_nothing_to_do(tmp_path, capsys):
    client, deps = make(tmp_path)
    assert main(["unlock", "620", "B", "--yes"], **deps) == 0
    assert "Nothing to change" in capsys.readouterr().out
    assert client.stored == 0


def test_uncheat_lists_same_time_and_applies(tmp_path, capsys):
    client, deps = make(tmp_path)
    assert main(["uncheat", "620", "B", "--yes"], **deps) == 0
    out = capsys.readouterr().out
    assert "advanced heuristics" in out
    assert client.achs["B"][0] is False and client.achs["C"][0] is False and client.achs["D"][0] is True


def test_steam_error_is_reported(tmp_path, capsys):
    from yasam.steam.native import SteamError

    def factory(appid):
        raise SteamError("Start Steam and log in")
    assert main(["show", "620"], client_factory=factory, root=tmp_path) == 2
    assert "Start Steam" in capsys.readouterr().err
