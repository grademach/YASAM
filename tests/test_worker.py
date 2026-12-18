import io
import json
import sys
import threading

from tests.fakes import FakeClient
from yasam.steam.native import SteamError
from yasam.ui.worker_proxy import WorkerProxy
from yasam.worker import serve


def run(requests, factory, tmp_path):
    stdin = io.StringIO("".join(json.dumps(r) + "\n" for r in requests))
    stdout = io.StringIO()
    serve(factory, stdin, stdout, appid=620, steam_root=tmp_path)
    return [json.loads(line) for line in stdout.getvalue().splitlines()]


def test_serve_load_and_apply(tmp_path):
    client = FakeClient(achievements={"A": [False, 0, "Alpha", "", False]})
    out = run([{"id": 1, "cmd": "load"},
               {"id": 2, "cmd": "apply", "achievements": {"A": True}, "stats": {}, "kinds": {}}],
              lambda: client, tmp_path)
    assert out[0]["id"] == 1 and out[0]["ok"]
    assert out[0]["data"]["achievements"][0]["achieved"] is False
    assert out[1]["id"] == 2 and out[1]["ok"]
    assert out[1]["data"]["achievements"][0]["achieved"] is True
    assert client.stored == 1


def test_serve_reports_init_error(tmp_path):
    def factory():
        raise SteamError("Start Steam and log in")
    out = run([{"id": 1, "cmd": "load"}], factory, tmp_path)
    assert out == [{"id": 1, "ok": False, "error": "Start Steam and log in"}]


def test_serve_reports_command_errors(tmp_path):
    client = FakeClient(achievements={}, fail_store=True)
    out = run([{"id": 1, "cmd": "bogus"},
               {"id": 2, "cmd": "apply", "achievements": {"missing": True}, "stats": {}}],
              lambda: client, tmp_path)
    assert out[0] == {"id": 1, "ok": False, "error": "Unknown command bogus"}
    assert out[1]["ok"] is False and "missing" in out[1]["error"]


def test_proxy_reports_dead_worker():
    done = threading.Event()
    results = []

    def on_done(ok, payload):
        results.append((ok, payload))
        done.set()

    proxy = WorkerProxy(620, argv=[sys.executable, "-c", "pass"], dispatch=lambda f, *a: f(*a))
    proxy.call("load", {}, on_done)
    assert done.wait(5)
    assert results == [(False, "Worker stopped unexpectedly")]
    proxy.close()


def test_proxy_roundtrip_with_echo_worker():
    script = ("import sys, json\n"
              "for line in sys.stdin:\n"
              "    r = json.loads(line)\n"
              "    print(json.dumps({'id': r['id'], 'ok': True, 'data': r['cmd']}), flush=True)\n")
    done = threading.Event()
    results = []
    proxy = WorkerProxy(620, argv=[sys.executable, "-c", script], dispatch=lambda f, *a: f(*a))
    proxy.call("load", {}, lambda ok, p: (results.append((ok, p)), done.set()))
    assert done.wait(5)
    assert results == [(True, "load")]
    proxy.close()
