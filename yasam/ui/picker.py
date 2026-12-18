"""Game picker: a searchable grid of every owned game."""
from __future__ import annotations

import threading
from collections.abc import Callable

from gi.repository import Adw, Gio, GLib, GObject, Gtk, Pango

from yasam.games import GameInfo
from yasam.ui import images

COVER_W, COVER_H = 168, 252


class GameItem(GObject.Object):
    def __init__(self, info: GameInfo):
        super().__init__()
        self.info = info


class GameCard(Gtk.Box):
    def __init__(self):
        super().__init__(orientation=Gtk.Orientation.VERTICAL, spacing=8)
        self.appid = 0
        self.frame = Gtk.Overlay(css_classes=["cover"], overflow=Gtk.Overflow.HIDDEN)
        self.frame.set_size_request(COVER_W, COVER_H)
        self.frame.set_halign(Gtk.Align.CENTER)
        self.placeholder = Gtk.Label(wrap=True, justify=Gtk.Justification.CENTER,
                                     css_classes=["cover-placeholder"], valign=Gtk.Align.CENTER)
        self.frame.set_child(self.placeholder)
        self.picture = Gtk.Picture(content_fit=Gtk.ContentFit.COVER, can_shrink=True)
        self.frame.add_overlay(self.picture)
        self.name = Gtk.Label(xalign=0, ellipsize=Pango.EllipsizeMode.END, max_width_chars=18,
                              css_classes=["game-name"])
        self.sub = Gtk.Label(xalign=0, css_classes=["game-sub"])
        text = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=2)
        text.set_size_request(COVER_W, -1)
        text.set_halign(Gtk.Align.CENTER)
        text.append(self.name)
        text.append(self.sub)
        self.append(self.frame)
        self.append(text)

    def bind(self, info: GameInfo) -> None:
        self.appid = info.appid
        self.name.set_label(info.name)
        self.set_tooltip_text(f"{info.name} ({info.appid})")
        self.sub.set_label(f"{info.appid}" + ("" if info.has_achievements else " · no achievements"))
        self.placeholder.set_label(info.name)
        self.picture.set_paintable(None)
        appid = info.appid

        def ready(texture, fallback=True):
            if self.appid != appid:
                return
            if texture is None and fallback and info.cover is not None:
                images.load_async(info.cover_url, COVER_W * 2, COVER_H * 2, lambda t: ready(t, False))
                return
            self.picture.set_paintable(texture)

        images.load_async(info.cover or info.cover_url, COVER_W * 2, COVER_H * 2, ready)


class PickerPage(Adw.NavigationPage):
    def __init__(self, on_open: Callable[[GameInfo], None], load_games: Callable[[], list[GameInfo]]):
        super().__init__(title="YASAM", tag="picker")
        self._on_open = on_open
        self._load_games = load_games
        self._only_ach = True
        self._query = ""

        self.store = Gio.ListStore(item_type=GameItem)
        self.filter = Gtk.CustomFilter.new(self._match)
        self.filtered = Gtk.FilterListModel(model=self.store, filter=self.filter)
        self.filtered.connect("items-changed", lambda *_: self._update_subtitle())

        factory = Gtk.SignalListItemFactory()
        factory.connect("setup", lambda _f, li: li.set_child(GameCard()))
        factory.connect("bind", lambda _f, li: li.get_child().bind(li.get_item().info))
        self.grid = Gtk.GridView(model=Gtk.NoSelection(model=self.filtered), factory=factory,
                                 single_click_activate=True, max_columns=14, min_columns=2,
                                 css_classes=["games-grid"])
        self.grid.connect("activate", self._activate)

        self.search = Gtk.SearchEntry(placeholder_text="Search games or AppID", hexpand=True)
        self.search.set_size_request(320, -1)
        self.search.connect("search-changed", self._search_changed)
        self.search.connect("activate", lambda *_: self._activate_first())
        clamp = Adw.Clamp(maximum_size=420, child=self.search)

        toggle = Gtk.ToggleButton(icon_name="starred-symbolic", active=True,
                                  tooltip_text="Only games with achievements")
        toggle.connect("toggled", self._toggle_filter)

        menu = Gio.Menu()
        menu.append("Open AppID…", "win.open-appid")
        menu.append("Reload games", "win.reload")
        menu.append("About YASAM", "win.about")
        menu_btn = Gtk.MenuButton(icon_name="open-menu-symbolic", menu_model=menu, primary=True,
                                  tooltip_text="Main menu")

        self.title = Adw.WindowTitle(title="YASAM", subtitle="")
        header = Adw.HeaderBar(title_widget=clamp)
        header.pack_start(toggle)
        header.pack_end(menu_btn)

        self.stack = Gtk.Stack(transition_type=Gtk.StackTransitionType.CROSSFADE)
        spinner = Adw.StatusPage(title="Finding your games", description="Asking the Steam client what you own",
                                 paintable=Adw.SpinnerPaintable(widget=None))
        self.stack.add_named(spinner, "loading")
        spinner.get_paintable().set_widget(spinner)
        self.error = Adw.StatusPage(icon_name="dialog-warning-symbolic", title="Steam isn't available")
        retry = Gtk.Button(label="Try again", halign=Gtk.Align.CENTER, css_classes=["pill", "suggested-action"])
        retry.connect("clicked", lambda *_: self.reload())
        self.error.set_child(retry)
        self.stack.add_named(self.error, "error")
        self.empty = Adw.StatusPage(icon_name="edit-find-symbolic", title="No games match")
        self.stack.add_named(self.empty, "empty")
        scroller = Gtk.ScrolledWindow(child=self.grid, hscrollbar_policy=Gtk.PolicyType.NEVER, vexpand=True)
        self.stack.add_named(scroller, "grid")

        view = Adw.ToolbarView(content=self.stack)
        view.add_top_bar(header)
        self.status_bar = Gtk.Label(css_classes=["game-sub"], margin_top=6, margin_bottom=6)
        view.add_bottom_bar(self.status_bar)
        self.set_child(view)
        self.reload()

    # data ---------------------------------------------------------------------------------
    def reload(self) -> None:
        self.stack.set_visible_child_name("loading")

        def work():
            try:
                games, error = self._load_games(), None
            except Exception as e:  # SteamError and anything unexpected
                games, error = [], str(e)
            GLib.idle_add(lambda: (self._loaded(games, error), False)[1])

        threading.Thread(target=work, daemon=True).start()

    def _loaded(self, games: list[GameInfo], error: str | None) -> None:
        if error:
            self.error.set_description(error)
            self.stack.set_visible_child_name("error")
            return
        self.store.splice(0, self.store.get_n_items(), [GameItem(g) for g in games])
        self._update_subtitle()
        self.search.grab_focus()

    def _match(self, item: GameItem) -> bool:
        info = item.info
        if self._only_ach and not info.has_achievements:
            return False
        if not self._query:
            return True
        return self._query in info.name.casefold() or self._query == str(info.appid)

    def _update_subtitle(self) -> None:
        if self.stack.get_visible_child_name() == "error":
            return
        total, shown = self.store.get_n_items(), self.filtered.get_n_items()
        with_ach = sum(1 for i in range(total) if self.store.get_item(i).info.has_achievements)
        self.status_bar.set_label(f"{total} owned games · {with_ach} with achievements · {shown} shown")
        if total:
            self.stack.set_visible_child_name("grid" if shown else "empty")

    # events -------------------------------------------------------------------------------
    def _search_changed(self, entry: Gtk.SearchEntry) -> None:
        self._query = entry.get_text().strip().casefold()
        self.filter.changed(Gtk.FilterChange.DIFFERENT)

    def _toggle_filter(self, button: Gtk.ToggleButton) -> None:
        self._only_ach = button.get_active()
        self.filter.changed(Gtk.FilterChange.DIFFERENT)

    def _activate(self, _grid, position: int) -> None:
        self._on_open(self.filtered.get_item(position).info)

    def _activate_first(self) -> None:
        if self.filtered.get_n_items():
            self._activate(None, 0)
