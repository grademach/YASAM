"""Reader for Valve's binary KeyValues format (as used in appcache/*.vdf and stats schemas)."""
from __future__ import annotations

import struct
from pathlib import Path

_NONE, _STRING, _INT32, _FLOAT32, _POINTER, _WSTRING, _COLOR, _UINT64, _END, _INT64, _END_ALT = (
    0, 1, 2, 3, 4, 5, 6, 7, 8, 10, 11,
)


def _cstr(data: bytes, i: int) -> tuple[str, int]:
    end = data.index(b"\0", i)
    return data[i:end].decode("utf-8", "replace"), end + 1


def parse_binary(data: bytes, offset: int = 0) -> tuple[dict, int]:
    """Parse one KeyValues section starting at offset. Returns (dict, offset after the end marker).

    Keys are lowercased; duplicate subsection keys are merged.
    """
    result: dict = {}
    i = offset
    while True:
        kind = data[i]
        i += 1
        if kind in (_END, _END_ALT):
            return result, i
        key, i = _cstr(data, i)
        key = key.lower()
        if kind == _NONE:
            value, i = parse_binary(data, i)
            existing = result.get(key)
            if isinstance(existing, dict):
                existing.update(value)
                continue
        elif kind == _STRING:
            value, i = _cstr(data, i)
        elif kind in (_INT32, _POINTER):
            (value,) = struct.unpack_from("<i", data, i)
            i += 4
        elif kind == _FLOAT32:
            (value,) = struct.unpack_from("<f", data, i)
            i += 4
        elif kind == _COLOR:
            (value,) = struct.unpack_from("<I", data, i)
            i += 4
        elif kind == _UINT64:
            (value,) = struct.unpack_from("<Q", data, i)
            i += 8
        elif kind == _INT64:
            (value,) = struct.unpack_from("<q", data, i)
            i += 8
        elif kind == _WSTRING:
            end = i
            while data[end:end + 2] != b"\0\0":
                end += 2
            value = data[i:end].decode("utf-16-le", "replace")
            i = end + 2
        else:
            raise ValueError(f"unknown KeyValues type {kind} at offset {i - 1}")
        result[key] = value


def load_binary(path: Path) -> dict:
    root, _ = parse_binary(Path(path).read_bytes())
    return root
