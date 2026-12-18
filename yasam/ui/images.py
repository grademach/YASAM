"""Threaded image loading (local files or Steam CDN URLs) into downscaled Gdk textures."""
from __future__ import annotations

import hashlib
import os
import threading
import urllib.request
from collections import OrderedDict
from collections.abc import Callable
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import gi

gi.require_version("Gdk", "4.0")
gi.require_version("GdkPixbuf", "2.0")
from gi.repository import Gdk, GdkPixbuf, GLib  # noqa: E402

CACHE_DIR = Path(os.environ.get("XDG_CACHE_HOME", Path.home() / ".cache")) / "yasam" / "img"
_pool = ThreadPoolExecutor(max_workers=6, thread_name_prefix="yasam-img")
_textures: OrderedDict[tuple, Gdk.Texture] = OrderedDict()
_failed: set[str] = set()
_lock = threading.Lock()
_MAX = 800


def _fetch(url: str) -> Path | None:
    if url in _failed:
        return None
    suffix = Path(url.split("?")[0]).suffix or ".img"
    path = CACHE_DIR / (hashlib.sha1(url.encode()).hexdigest() + suffix)
    if path.exists():
        return path
    try:
        CACHE_DIR.mkdir(parents=True, exist_ok=True)
        req = urllib.request.Request(url, headers={"User-Agent": "yasam"})
        with urllib.request.urlopen(req, timeout=15) as resp:
            data = resp.read()
        tmp = path.with_suffix(path.suffix + ".part")
        tmp.write_bytes(data)
        tmp.replace(path)
        return path
    except Exception:
        _failed.add(url)
        return None


def _load(source: str | Path, width: int, height: int) -> Gdk.Texture | None:
    path = _fetch(source) if isinstance(source, str) and source.startswith("http") else Path(source)
    if path is None:
        return None
    try:
        pb = GdkPixbuf.Pixbuf.new_from_file_at_scale(str(path), width, height, True)
    except GLib.Error:
        return None
    fmt = Gdk.MemoryFormat.R8G8B8A8 if pb.get_has_alpha() else Gdk.MemoryFormat.R8G8B8
    return Gdk.MemoryTexture.new(pb.get_width(), pb.get_height(), fmt, pb.read_pixel_bytes(), pb.get_rowstride())


def load_async(source: str | Path | None, width: int, height: int,
               on_ready: Callable[[Gdk.Texture | None], None]) -> None:
    """Calls on_ready on the main loop with a texture (or None). Cached textures return immediately."""
    if not source:
        on_ready(None)
        return
    key = (str(source), width, height)
    with _lock:
        tex = _textures.get(key)
        if tex is not None:
            _textures.move_to_end(key)
    if tex is not None:
        on_ready(tex)
        return

    def work():
        texture = _load(source, width, height)
        if texture is not None:
            with _lock:
                _textures[key] = texture
                while len(_textures) > _MAX:
                    _textures.popitem(last=False)
        GLib.idle_add(lambda: (on_ready(texture), False)[1])

    _pool.submit(work)
