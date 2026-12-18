"""Reader for Steam's appcache/packageinfo.vdf: which app ids belong to the cached packages."""
from __future__ import annotations

import struct

from yasam.kv import parse_binary

_V27 = 0x06565527
_V28 = 0x06565528
_TERMINATOR = 0xFFFFFFFF


class UnsupportedFormat(ValueError):
    pass


def package_app_ids(data: bytes) -> set[int]:
    if len(data) < 8:
        raise UnsupportedFormat("file too short")
    magic, _universe = struct.unpack_from("<II", data, 0)
    if magic not in (_V27, _V28):
        raise UnsupportedFormat(f"unknown packageinfo magic {magic:#x}")
    header = 20 + 4 + (8 if magic == _V28 else 0)  # sha1, change number, [token]
    i = 8
    apps: set[int] = set()
    while i + 4 <= len(data):
        (pid,) = struct.unpack_from("<I", data, i)
        i += 4
        if pid == _TERMINATOR:
            break
        kv, i = parse_binary(data, i + header)
        sections = [kv[str(pid)]] if isinstance(kv.get(str(pid)), dict) else [kv]
        for section in sections:
            appids = section.get("appids")
            if isinstance(appids, dict):
                apps.update(int(v) for v in appids.values() if str(v).isdigit() and int(v) > 0)
    return apps
