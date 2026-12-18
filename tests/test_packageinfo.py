import pytest

from tests.kvwriter import packageinfo
from yasam.packageinfo import UnsupportedFormat, package_app_ids


def test_package_app_ids_v28():
    data = packageinfo({
        0: {"0": {"packageid": 0, "appids": {"0": 10, "1": 20}}},
        55: {"55": {"packageid": 55, "appids": {"0": 30}}},
    })
    assert package_app_ids(data) == {10, 20, 30}


def test_package_app_ids_v27_without_token():
    data = packageinfo({5: {"5": {"appids": {"0": 99}}}}, magic=0x06565527)
    assert package_app_ids(data) == {99}


def test_unsupported_magic():
    with pytest.raises(UnsupportedFormat):
        package_app_ids(b"\x01\x02\x03\x04\x00\x00\x00\x00")
