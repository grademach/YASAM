from yasam.model import AchievementState, GameData, StatState


def ach(id, achieved=False, t=0, protected=False, pct=None):
    return AchievementState(id=id, name=id.title(), description="", icon_url="", icon_gray_url="",
                            hidden=False, protected=protected, achieved=achieved, unlock_time=t,
                            global_percent=pct)


def stat(id, value=0, kind="int", min=None, max=None, increment_only=False, protected=False):
    return StatState(id=id, name=id, kind=kind, value=value, min=min, max=max,
                     increment_only=increment_only, protected=protected)


def game(achs=(), stats=()):
    return GameData(appid=620, name="Portal 2", achievements=list(achs), stats=list(stats), has_schema=True)
