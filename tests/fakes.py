"""Fakes for the Steam client used across tests."""
from yasam.steam.native import SteamError


class FakeBackend:
    def __init__(self, apps: dict[int, dict], owned: set[int]):
        self.apps = apps
        self.owned = owned

    def owns(self, appid):
        return appid in self.owned

    def app_data(self, appid, key):
        return str(self.apps.get(appid, {}).get(key, ""))


class FakeClient:
    """Steam client for one game: achievements {id: [achieved, time, name, desc, hidden]}."""

    def __init__(self, appid=620, achievements=None, stats=None, percents=None, fail_store=False):
        self.appid = appid
        self.achs = achievements if achievements is not None else {}
        self.stats = stats if stats is not None else {}
        self.percents = percents or {}
        self.fail_store = fail_store
        self.stored = 0
        self.calls = []
        self.closed = False

    def language(self):
        return "english"

    def app_data(self, appid, key):
        return "Portal 2" if key == "name" else ""

    def request_stats(self, timeout=10.0):
        self.calls.append("request_stats")

    def achievement_ids(self):
        return list(self.achs)

    def get_achievement(self, ach_id):
        a = self.achs[ach_id]
        return a[0], a[1]

    def achievement_attr(self, ach_id, key):
        a = self.achs[ach_id]
        return {"name": a[2], "desc": a[3], "hidden": "1" if a[4] else "0"}.get(key, "")

    def set_achievement(self, ach_id, achieved):
        if ach_id not in self.achs:
            raise SteamError(f"Unknown achievement {ach_id}")
        self.calls.append(("set_achievement", ach_id, achieved))
        self.achs[ach_id][0] = achieved
        self.achs[ach_id][1] = 1700000000 if achieved else 0

    def get_stat(self, stat_id, kind):
        return self.stats[stat_id]

    def set_stat(self, stat_id, kind, value):
        self.calls.append(("set_stat", stat_id, value))
        self.stats[stat_id] = value

    def store(self, timeout=10.0):
        if self.fail_store:
            raise SteamError("Steam rejected the changes (result 8).")
        self.stored += 1
        self.calls.append("store")

    def global_percentages(self, ids, timeout=8.0):
        return {i: p for i, p in self.percents.items() if i in ids}

    def close(self):
        self.closed = True
