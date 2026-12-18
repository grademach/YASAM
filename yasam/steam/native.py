"""Low-level access to the running Steam client through steamclient.so.

Steam's interfaces are C++ classes; on Linux (Itanium ABI) a virtual call is a plain C call
through the object's vtable with `this` as the first argument, and overloads keep their
declaration order (unlike MSVC, which SAM targets).
"""
from __future__ import annotations

import ctypes as C
import os
from pathlib import Path


class SteamError(RuntimeError):
    pass


def steam_root() -> Path:
    home = Path.home()
    candidates = [
        home / ".steam" / "root",
        home / ".steam" / "steam",
        home / ".local" / "share" / "Steam",
        home / ".var" / "app" / "com.valvesoftware.Steam" / ".local" / "share" / "Steam",
    ]
    for c in candidates:
        if (c / "linux64" / "steamclient.so").exists() or (c / "appcache").is_dir():
            return c.resolve()
    raise SteamError("Could not find a Steam installation. Is Steam installed?")


def steamclient_path(root: Path) -> Path:
    for p in (root / "linux64" / "steamclient.so", Path.home() / ".steam" / "sdk64" / "steamclient.so"):
        if p.exists():
            return p
    raise SteamError("Could not find steamclient.so in the Steam installation.")


class CallbackMsg(C.Structure):
    _fields_ = [("user", C.c_int32), ("id", C.c_int32), ("param", C.c_void_p), ("size", C.c_int32)]


class Interface:
    """A C++ interface pointer with typed vtable calls."""

    def __init__(self, ptr: int, name: str):
        if not ptr:
            raise SteamError(f"Steam did not provide {name}")
        self.ptr = ptr
        self.name = name
        self._vtable = C.cast(ptr, C.POINTER(C.POINTER(C.c_void_p)))[0]
        self._cache: dict[int, object] = {}

    def fn(self, slot: int, restype, *argtypes):
        f = self._cache.get(slot)
        if f is None:
            f = C.CFUNCTYPE(restype, C.c_void_p, *argtypes)(self._vtable[slot])
            self._cache[slot] = f
        return lambda *args: f(self.ptr, *args)


class Library:
    def __init__(self, path: Path):
        try:
            self.lib = C.CDLL(str(path))
        except OSError as e:
            raise SteamError(f"Could not load {path}: {e}") from e
        self.lib.CreateInterface.restype = C.c_void_p
        self.lib.CreateInterface.argtypes = [C.c_char_p, C.c_void_p]
        self.lib.Steam_BGetCallback.restype = C.c_bool
        self.lib.Steam_BGetCallback.argtypes = [C.c_int32, C.POINTER(CallbackMsg), C.POINTER(C.c_int32)]
        self.lib.Steam_FreeLastCallback.restype = C.c_bool
        self.lib.Steam_FreeLastCallback.argtypes = [C.c_int32]

    def create_interface(self, version: str) -> Interface:
        return Interface(self.lib.CreateInterface(version.encode(), None), version)

    def pump(self, pipe: int) -> list[tuple[int, bytes]]:
        """Drain pending callbacks; returns (callback id, payload bytes)."""
        out = []
        msg = CallbackMsg()
        call = C.c_int32()
        while self.lib.Steam_BGetCallback(pipe, C.byref(msg), C.byref(call)):
            payload = C.string_at(msg.param, msg.size) if msg.param and msg.size > 0 else b""
            out.append((msg.id, payload))
            self.lib.Steam_FreeLastCallback(pipe)
        return out


def set_app_id(appid: int) -> None:
    if appid:
        os.environ["SteamAppId"] = str(appid)
        os.environ["SteamGameId"] = str(appid)
    else:
        os.environ.pop("SteamAppId", None)
        os.environ.pop("SteamGameId", None)
