"""Test helper: write binary KeyValues and packageinfo blobs."""
import struct


def dumps(d: dict) -> bytes:
    out = bytearray()
    for k, v in d.items():
        key = k.encode() + b"\0"
        if isinstance(v, dict):
            out += b"\x00" + key + dumps(v)
        elif isinstance(v, str):
            out += b"\x01" + key + v.encode() + b"\0"
        elif isinstance(v, bool):
            out += b"\x02" + key + struct.pack("<i", int(v))
        elif isinstance(v, int) and v > 0x7FFFFFFF:
            out += b"\x07" + key + struct.pack("<Q", v)
        elif isinstance(v, int):
            out += b"\x02" + key + struct.pack("<i", v)
        elif isinstance(v, float):
            out += b"\x03" + key + struct.pack("<f", v)
        else:
            raise TypeError(type(v))
    return bytes(out + b"\x08")


def packageinfo(packages: dict[int, dict], magic: int = 0x06565528) -> bytes:
    out = bytearray(struct.pack("<II", magic, 1))
    for pid, kv in packages.items():
        out += struct.pack("<I", pid) + b"\0" * 20 + struct.pack("<I", 7)
        if magic == 0x06565528:
            out += struct.pack("<Q", 0)
        out += dumps(kv)
    out += struct.pack("<I", 0xFFFFFFFF)
    return bytes(out)
