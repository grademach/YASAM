import pytest

from tests.kvwriter import dumps
from yasam import kv


def test_roundtrip_nested():
    data = dumps({"620": {"stats": {"1": {"name": "x"}}, "gamename": "Portal"}})
    root, end = kv.parse_binary(data)
    assert root == {"620": {"stats": {"1": {"name": "x"}}, "gamename": "Portal"}}
    assert end == len(data)


def test_keys_lowercased():
    root, _ = kv.parse_binary(dumps({"Display": {"Name": "A"}}))
    assert root == {"display": {"name": "A"}}


def test_int_float_uint64():
    root, _ = kv.parse_binary(dumps({"i": -5, "f": 1.5, "q": 76561198000000000}))
    assert root == {"i": -5, "f": 1.5, "q": 76561198000000000}


def test_duplicate_subsections_merge():
    data = b"\x00bits\x00\x01a\x00x\x00\x08\x00bits\x00\x01b\x00y\x00\x08\x08"
    root, _ = kv.parse_binary(data)
    assert root == {"bits": {"a": "x", "b": "y"}}


def test_unknown_type_raises():
    with pytest.raises(ValueError):
        kv.parse_binary(b"\x63key\x00\x08")


def test_load_binary(tmp_path):
    p = tmp_path / "s.bin"
    p.write_bytes(dumps({"a": "b"}))
    assert kv.load_binary(p) == {"a": "b"}
