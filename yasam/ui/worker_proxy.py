"""GUI-side handle on a worker process. Callbacks run on the GTK main loop by default."""
from __future__ import annotations

import itertools
import json
import subprocess
import sys
import threading
from collections.abc import Callable

DEAD = "Worker stopped unexpectedly"


def _glib_dispatch(fn, *args):
    from gi.repository import GLib

    GLib.idle_add(lambda: (fn(*args), False)[1])


class WorkerProxy:
    def __init__(self, appid: int, argv: list[str] | None = None, dispatch: Callable | None = None):
        self.appid = appid
        self._dispatch = dispatch or _glib_dispatch
        self._ids = itertools.count(1)
        self._pending: dict[int, Callable[[bool, object], None]] = {}
        self._lock = threading.Lock()
        self._dead = False
        self._proc = subprocess.Popen(
            argv or [sys.executable, "-m", "yasam.worker", str(appid)],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, bufsize=1,
        )
        threading.Thread(target=self._read, daemon=True).start()

    def _read(self) -> None:
        assert self._proc.stdout is not None
        for line in self._proc.stdout:
            try:
                msg = json.loads(line)
            except json.JSONDecodeError:
                continue
            with self._lock:
                cb = self._pending.pop(msg.get("id"), None)
            if cb is not None:
                ok = bool(msg.get("ok"))
                self._dispatch(cb, ok, msg.get("data") if ok else msg.get("error", "Unknown error"))
        with self._lock:
            self._dead = True
            pending, self._pending = list(self._pending.values()), {}
        for cb in pending:
            self._dispatch(cb, False, DEAD)

    @property
    def alive(self) -> bool:
        return not self._dead and self._proc.poll() is None

    def call(self, cmd: str, payload: dict, on_done: Callable[[bool, object], None]) -> None:
        rid = next(self._ids)
        with self._lock:
            if self._dead:
                self._dispatch(on_done, False, DEAD)
                return
            self._pending[rid] = on_done
        try:
            assert self._proc.stdin is not None
            self._proc.stdin.write(json.dumps({"id": rid, "cmd": cmd, **payload}) + "\n")
            self._proc.stdin.flush()
        except (BrokenPipeError, OSError, ValueError):
            with self._lock:
                cb = self._pending.pop(rid, None)
            if cb is not None:
                self._dispatch(cb, False, DEAD)

    def close(self) -> None:
        try:
            if self._proc.stdin:
                self._proc.stdin.close()
            self._proc.wait(timeout=3)
        except (subprocess.TimeoutExpired, OSError):
            self._proc.kill()
