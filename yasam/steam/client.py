"""High-level Steam client: one instance per process, bound to one AppID (0 = none)."""
from __future__ import annotations

import ctypes as C
import struct
import time

from yasam.steam.native import Interface, Library, SteamError, set_app_id, steam_root, steamclient_path

__all__ = ["SteamClient", "SteamError"]

CB_USER_STATS_RECEIVED = 1101
CB_USER_STATS_STORED = 1102
RESULT_OK = 1


class SteamClient:
    def __init__(self, appid: int = 0):
        self.appid = appid
        set_app_id(appid)
        root = steam_root()
        self._lib = Library(steamclient_path(root))
        self._client = self._lib.create_interface("SteamClient018")
        c = self._client
        self._pipe = c.fn(0, C.c_int32)()
        if not self._pipe:
            raise SteamError("Could not connect to Steam. Start Steam and log in, then try again.")
        self._user = c.fn(2, C.c_int32, C.c_int32)(self._pipe)
        if not self._user:
            self._release()
            raise SteamError("Steam is running but no user is logged in.")
        get_iface = c.fn(9, C.c_void_p, C.c_int32, C.c_char_p)  # GetISteamUtils(pipe, ver)
        self._utils = Interface(get_iface(self._pipe, b"SteamUtils005"), "SteamUtils005")
        user_iface = c.fn(5, C.c_void_p, C.c_int32, C.c_int32, C.c_char_p)  # GetISteamUser
        self._steam_user = Interface(user_iface(self._user, self._pipe, b"SteamUser012"), "SteamUser012")
        apps_iface = c.fn(15, C.c_void_p, C.c_int32, C.c_int32, C.c_char_p)  # GetISteamApps
        self._apps1 = Interface(apps_iface(self._user, self._pipe, b"STEAMAPPS_INTERFACE_VERSION001"), "SteamApps001")
        self._apps8 = Interface(apps_iface(self._user, self._pipe, b"STEAMAPPS_INTERFACE_VERSION008"), "SteamApps008")
        stats_iface = c.fn(13, C.c_void_p, C.c_int32, C.c_int32, C.c_char_p)  # GetISteamUserStats
        self._stats = Interface(
            stats_iface(self._user, self._pipe, b"STEAMUSERSTATS_INTERFACE_VERSION013"), "SteamUserStats013")
        if not self._steam_user.fn(1, C.c_bool)():  # BLoggedOn
            self._release()
            raise SteamError("Steam is not logged in (offline mode or still connecting).")
        current = self._utils.fn(9, C.c_uint32)()  # GetAppID
        if appid and current != appid:
            self._release()
            raise SteamError(f"Steam bound this session to app {current} instead of {appid}.")

        s = self._stats
        self._get_stat_int = s.fn(0, C.c_bool, C.c_char_p, C.POINTER(C.c_int32))
        self._get_stat_float = s.fn(1, C.c_bool, C.c_char_p, C.POINTER(C.c_float))
        self._set_stat_int = s.fn(2, C.c_bool, C.c_char_p, C.c_int32)
        self._set_stat_float = s.fn(3, C.c_bool, C.c_char_p, C.c_float)
        self._set_ach = s.fn(6, C.c_bool, C.c_char_p)
        self._clear_ach = s.fn(7, C.c_bool, C.c_char_p)
        self._get_ach_time = s.fn(8, C.c_bool, C.c_char_p, C.POINTER(C.c_bool), C.POINTER(C.c_uint32))
        self._store = s.fn(9, C.c_bool)
        self._display_attr = s.fn(11, C.c_char_p, C.c_char_p, C.c_char_p)
        self._num_ach = s.fn(13, C.c_uint32)
        self._ach_name = s.fn(14, C.c_char_p, C.c_uint32)
        self._request_user_stats = s.fn(15, C.c_uint64, C.c_uint64)
        self._request_global_pct = s.fn(33, C.c_uint64)
        self._ach_pct = s.fn(36, C.c_bool, C.c_char_p, C.POINTER(C.c_float))
        self._api_call_done = self._utils.fn(11, C.c_bool, C.c_uint64, C.POINTER(C.c_bool))
        self._subscribed = self._apps8.fn(6, C.c_bool, C.c_uint32)
        self._app_data = self._apps1.fn(0, C.c_int, C.c_uint32, C.c_char_p, C.c_char_p, C.c_int)
        self._buf = C.create_string_buffer(4096)

    # lifecycle -----------------------------------------------------------------------------
    def _release(self) -> None:
        if getattr(self, "_pipe", 0):
            if getattr(self, "_user", 0):
                self._client.fn(4, None, C.c_int32, C.c_int32)(self._pipe, self._user)  # ReleaseUser
                self._user = 0
            self._client.fn(1, C.c_bool, C.c_int32)(self._pipe)  # ReleaseSteamPipe
            self._pipe = 0

    def close(self) -> None:
        self._release()

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        self.close()

    # apps ----------------------------------------------------------------------------------
    def owns(self, appid: int) -> bool:
        return bool(self._subscribed(appid))

    def app_data(self, appid: int, key: str) -> str:
        n = self._app_data(appid, key.encode(), self._buf, len(self._buf))
        return self._buf.value.decode("utf-8", "replace") if n > 0 else ""

    def language(self) -> str:
        raw = self._apps8.fn(4, C.c_char_p)()
        return (raw or b"english").decode() or "english"

    def steam_id(self) -> int:
        return self._steam_user.fn(2, C.c_uint64)()

    # stats ---------------------------------------------------------------------------------
    def _wait_callback(self, cb_id: int, timeout: float) -> bytes:
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            for got_id, payload in self._lib.pump(self._pipe):
                if got_id == cb_id and len(payload) >= 12:
                    (game_id,) = struct.unpack_from("<Q", payload, 0)
                    if game_id & 0xFFFFFF == self.appid:
                        return payload
            time.sleep(0.03)
        raise SteamError("Steam did not answer in time. Try again.")

    def request_stats(self, timeout: float = 10.0) -> None:
        self._request_user_stats(self.steam_id())
        payload = self._wait_callback(CB_USER_STATS_RECEIVED, timeout)
        (result,) = struct.unpack_from("<i", payload, 8)
        if result != RESULT_OK:
            raise SteamError(f"Steam could not load stats for this game (result {result}).")

    def achievement_ids(self) -> list[str]:
        out = []
        for i in range(self._num_ach()):
            name = self._ach_name(i)
            if name:
                out.append(name.decode("utf-8", "replace"))
        return out

    def get_achievement(self, ach_id: str) -> tuple[bool, int]:
        achieved, when = C.c_bool(), C.c_uint32()
        if not self._get_ach_time(ach_id.encode(), C.byref(achieved), C.byref(when)):
            raise SteamError(f"Unknown achievement {ach_id}")
        return achieved.value, when.value

    def achievement_attr(self, ach_id: str, key: str) -> str:
        raw = self._display_attr(ach_id.encode(), key.encode())
        return raw.decode("utf-8", "replace") if raw else ""

    def set_achievement(self, ach_id: str, achieved: bool) -> None:
        fn = self._set_ach if achieved else self._clear_ach
        if not fn(ach_id.encode()):
            raise SteamError(f"Steam refused to change {ach_id}")

    def get_stat(self, stat_id: str, kind: str) -> int | float:
        if kind == "int":
            v = C.c_int32()
            ok = self._get_stat_int(stat_id.encode(), C.byref(v))
        else:
            v = C.c_float()
            ok = self._get_stat_float(stat_id.encode(), C.byref(v))
        if not ok:
            raise SteamError(f"Unknown stat {stat_id}")
        return v.value

    def set_stat(self, stat_id: str, kind: str, value: int | float) -> None:
        ok = (self._set_stat_int(stat_id.encode(), int(value)) if kind == "int"
              else self._set_stat_float(stat_id.encode(), float(value)))
        if not ok:
            raise SteamError(f"Steam refused the value for {stat_id}")

    def store(self, timeout: float = 10.0) -> None:
        self._lib.pump(self._pipe)
        if not self._store():
            raise SteamError("Steam refused to store the changes.")
        payload = self._wait_callback(CB_USER_STATS_STORED, timeout)
        (result,) = struct.unpack_from("<i", payload, 8)
        if result != RESULT_OK:
            raise SteamError(f"Steam rejected the changes (result {result}).")

    def global_percentages(self, ids: list[str], timeout: float = 8.0) -> dict[str, float]:
        handle = self._request_global_pct()
        if not handle:
            return {}
        failed = C.c_bool()
        deadline = time.monotonic() + timeout
        while not self._api_call_done(handle, C.byref(failed)):
            if time.monotonic() > deadline:
                return {}
            self._lib.pump(self._pipe)
            time.sleep(0.03)
        if failed.value:
            return {}
        out = {}
        pct = C.c_float()
        for ach_id in ids:
            if self._ach_pct(ach_id.encode(), C.byref(pct)):
                out[ach_id] = round(float(pct.value), 1)
        return out
