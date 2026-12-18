"""One game's achievements and stats, with staged changes and confirmation."""
from __future__ import annotations

import weakref

from gi.repository import Adw, Gio, GLib, GObject, Gtk, Pango

from yasam.changes import PendingChanges, validate_stat
from yasam.games import GameInfo, local_art, store_art_url
from yasam.model import AchievementState, GameData
from yasam.ui import images
from yasam.ui.dialogs import RemoveCheatedDialog, confirm_changes, fmt_time, fmt_value
from yasam.ui.worker_proxy import WorkerProxy

ICON = 56


class AchItem(GObject.Object):
    def __init__(self, state: AchievementState):
        super().__init__()
        self.state = state


class AchRow(Gtk.Box):
    def __init__(self, page: GamePage):
        super().__init__(spacing=14, css_classes=["ach-card"])
        self._page = weakref.ref(page)
        self.state: AchievementState | None = None
        self._binding = False

        self.icon = Gtk.Picture(content_fit=Gtk.ContentFit.COVER, css_classes=["ach-icon"],
                                overflow=Gtk.Overflow.HIDDEN, valign=Gtk.Align.CENTER)
        self.icon.set_size_request(ICON, ICON)
        self.append(self.icon)

        text = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=3, hexpand=True, valign=Gtk.Align.CENTER)
        top = Gtk.Box(spacing=8)
        self.name = Gtk.Label(xalign=0, ellipsize=Pango.EllipsizeMode.END, css_classes=["ach-name"])
        self.tags = Gtk.Box(spacing=6, valign=Gtk.Align.CENTER)
        top.append(self.name)
        top.append(self.tags)
        self.desc = Gtk.Label(xalign=0, wrap=True, wrap_mode=Pango.WrapMode.WORD_CHAR, css_classes=["ach-desc"])
        self.meta = Gtk.Label(xalign=0, css_classes=["ach-meta"])
        text.append(top)
        text.append(self.desc)
        text.append(self.meta)
        self.append(text)

        pct_box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=4, valign=Gtk.Align.CENTER)
        self.pct = Gtk.Label(xalign=1, css_classes=["pct-label"])
        self.pct_bar = Gtk.ProgressBar(css_classes=["pct"])
        pct_box.append(self.pct)
        pct_box.append(self.pct_bar)
        self.pct_box = pct_box
        self.append(pct_box)

        self.switch = Gtk.Switch(valign=Gtk.Align.CENTER)
        self.switch.connect("notify::active", self._toggled)
        self.append(self.switch)

        self.more = Gtk.MenuButton(icon_name="view-more-symbolic", valign=Gtk.Align.CENTER,
                                   css_classes=["flat", "circular"], tooltip_text="More")
        self.append(self.more)

    def bind(self, state: AchievementState) -> None:
        self.state = state
        self.name.set_label(state.name)
        self.desc.set_label(state.description or ("Hidden achievement" if state.hidden else ""))
        self.desc.set_visible(bool(self.desc.get_label()))
        if state.global_percent is not None:
            self.pct.set_label(f"{state.global_percent:.1f}%")
            self.pct.set_tooltip_text(f"{state.global_percent:.1f}% of players have this")
            self.pct_bar.set_fraction(min(1.0, state.global_percent / 100))
            self.pct.remove_css_class("rare") if state.global_percent >= 10 else self.pct.add_css_class("rare")
            self.pct_box.set_visible(True)
        else:
            self.pct_box.set_visible(False)
        menu = Gio.Menu()
        item = Gio.MenuItem.new("Remove cheated (same unlock time)…", None)
        item.set_action_and_target_value("page.uncheat", GLib.Variant.new_string(state.id))
        menu.append_item(item)
        copy = Gio.MenuItem.new("Copy API name", None)
        copy.set_action_and_target_value("page.copy-id", GLib.Variant.new_string(state.id))
        menu.append_item(copy)
        self.more.set_menu_model(menu)
        self.refresh()

    def refresh(self) -> None:
        page, s = self._page(), self.state
        if page is None or s is None:
            return
        target = page.pending.target_achieved(s)
        changed = target != s.achieved
        self._binding = True
        self.switch.set_active(target)
        self._binding = False
        self.switch.set_sensitive(not s.protected)
        self.switch.set_tooltip_text("Protected: this game only lets its servers change it" if s.protected else None)
        while (child := self.tags.get_first_child()) is not None:
            self.tags.remove(child)
        for label, cls, show in (("Hidden", "tag", s.hidden), ("Protected", "tag warning", s.protected),
                                 ("Will unlock" if target else "Will lock", "tag accent", changed)):
            if show:
                self.tags.append(Gtk.Label(label=label, css_classes=cls.split()))
        self.set_css_classes(["ach-card", "pending"] if changed else ["ach-card"])
        if s.achieved:
            self.meta.set_label(f"Unlocked {fmt_time(s.unlock_time)}" if s.unlock_time else "Unlocked")
        else:
            self.meta.set_label("Locked")
        url = s.icon_url if target else (s.icon_gray_url or s.icon_url)
        self.icon.set_paintable(None)
        sid = s.id
        images.load_async(url, ICON * 2, ICON * 2,
                          lambda tex: self.icon.set_paintable(tex) if self.state and self.state.id == sid else None)

    def _toggled(self, switch: Gtk.Switch, _pspec) -> None:
        page = self._page()
        if self._binding or page is None or self.state is None:
            return
        page.stage({self.state.id: switch.get_active()})


class GamePage(Adw.NavigationPage):
    def __init__(self, window, info: GameInfo):
        super().__init__(title=info.name, tag=f"game-{info.appid}")
        self.window = window
        self.info = info
        self.game: GameData | None = None
        self.pending = PendingChanges()
        self._rows: weakref.WeakSet[AchRow] = weakref.WeakSet()
        self._mode = "all"
        self._query = ""
        self.worker: WorkerProxy | None = None

        actions = Gio.SimpleActionGroup()
        for name, cb, ptype in (("uncheat", self._uncheat_action, "s"), ("copy-id", self._copy_id, "s"),
                                ("uncheat-any", lambda *_: self.open_uncheat(None), None),
                                ("reload", lambda *_: self.load(), None)):
            act = Gio.SimpleAction(name=name, parameter_type=GLib.VariantType.new(ptype) if ptype else None)
            act.connect("activate", cb)
            actions.add_action(act)
        self.insert_action_group("page", actions)

        self.view_stack = Adw.ViewStack(vexpand=True)
        switcher = Adw.ViewSwitcher(stack=self.view_stack, policy=Adw.ViewSwitcherPolicy.WIDE)
        self.header = Adw.HeaderBar(title_widget=switcher)
        menu = Gio.Menu()
        menu.append("Remove cheated achievements…", "page.uncheat-any")
        menu.append("Reload from Steam", "page.reload")
        self.header.pack_end(Gtk.MenuButton(icon_name="open-menu-symbolic", menu_model=menu, tooltip_text="Game menu"))

        self.stack = Gtk.Stack(transition_type=Gtk.StackTransitionType.CROSSFADE)
        loading = Adw.StatusPage(title="Loading achievements", description="Talking to Steam as this game")
        loading.set_paintable(Adw.SpinnerPaintable(widget=loading))
        self.stack.add_named(loading, "loading")
        self.error = Adw.StatusPage(icon_name="dialog-warning-symbolic", title="Couldn't load this game")
        retry = Gtk.Button(label="Try again", halign=Gtk.Align.CENTER, css_classes=["pill", "suggested-action"])
        retry.connect("clicked", lambda *_: self.load())
        self.error.set_child(retry)
        self.stack.add_named(self.error, "error")
        self.stack.add_named(self._build_content(), "content")

        self.toolbar = Adw.ToolbarView(content=self.stack)
        self.toolbar.add_top_bar(self.header)
        self.toolbar.add_bottom_bar(self._build_pending_bar())
        self.toolbar.set_reveal_bottom_bars(False)
        self.set_child(self.toolbar)
        self.load()

    # layout -------------------------------------------------------------------------------
    def _build_content(self) -> Gtk.Widget:
        box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
        box.append(self._build_hero())
        box.append(self.view_stack)

        # achievements tab
        self.store = Gio.ListStore(item_type=AchItem)
        self.filter = Gtk.CustomFilter.new(self._match)
        self.filtered = Gtk.FilterListModel(model=self.store, filter=self.filter)
        factory = Gtk.SignalListItemFactory()
        factory.connect("setup", self._setup_row)
        factory.connect("bind", lambda _f, li: li.get_child().bind(li.get_item().state))
        self.list = Gtk.ListView(model=Gtk.NoSelection(model=self.filtered), factory=factory,
                                 css_classes=["ach-list"])
        ach_box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
        ach_box.append(Adw.Clamp(maximum_size=1000, child=self._build_filter_bar()))
        self.ach_stack = Gtk.Stack()
        self.ach_stack.add_named(Gtk.ScrolledWindow(
            child=Adw.ClampScrollable(maximum_size=1000, child=self.list, margin_start=16, margin_end=16),
            vexpand=True, hscrollbar_policy=Gtk.PolicyType.NEVER), "list")
        self.no_match = Adw.StatusPage(icon_name="edit-find-symbolic", title="No achievements match")
        self.ach_stack.add_named(self.no_match, "empty")
        ach_box.append(self.ach_stack)
        self.filtered.connect("items-changed", lambda *_: self._update_empty())
        page = self.view_stack.add_titled_with_icon(ach_box, "achievements", "Achievements", "starred-symbolic")
        self.ach_page = page

        # stats tab
        self.stats_page = Adw.PreferencesPage()
        self.stats_group = Adw.PreferencesGroup(
            title="Stats", description="Edit a value and press the check mark to stage it. Nothing is written until you apply.")
        self.stats_page.add(self.stats_group)
        self.stats_view_page = self.view_stack.add_titled_with_icon(
            self.stats_page, "stats", "Stats", "view-list-bullet-symbolic")
        return box

    def _build_hero(self) -> Gtk.Widget:
        overlay = Gtk.Overlay(css_classes=["hero"], overflow=Gtk.Overflow.HIDDEN)
        overlay.set_size_request(-1, 210)
        self.hero_pic = Gtk.Picture(content_fit=Gtk.ContentFit.COVER, can_shrink=True)
        overlay.set_child(self.hero_pic)
        overlay.add_overlay(Gtk.Box(css_classes=["hero-shade"]))
        text = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8, valign=Gtk.Align.END,
                       margin_start=28, margin_end=28, margin_bottom=22)
        self.hero_title = Gtk.Label(label=self.info.name, xalign=0, ellipsize=Pango.EllipsizeMode.END,
                                    css_classes=["hero-title"])
        self.hero_sub = Gtk.Label(xalign=0, css_classes=["hero-sub"])
        self.hero_bar = Gtk.ProgressBar(halign=Gtk.Align.START)
        self.hero_bar.set_size_request(360, -1)
        text.append(self.hero_title)
        text.append(self.hero_sub)
        text.append(self.hero_bar)
        overlay.add_overlay(text)

        try:
            from yasam.steam import steam_root

            local = local_art(steam_root(), self.info.appid, "library_hero.jpg")
        except Exception:
            local = None
        url = store_art_url(self.info.appid, "library_hero.jpg")

        def ready(tex, fallback=True):
            if tex is None and fallback and local is not None:
                images.load_async(url, 1920, 620, lambda t: ready(t, False))
            else:
                self.hero_pic.set_paintable(tex)

        images.load_async(local or url, 1920, 620, ready)
        return overlay

    def _build_filter_bar(self) -> Gtk.Widget:
        bar = Gtk.Box(spacing=10, margin_top=14, margin_bottom=10, margin_start=16, margin_end=16)
        self.search = Gtk.SearchEntry(placeholder_text="Search achievements", hexpand=True)
        self.search.connect("search-changed", self._search_changed)
        bar.append(self.search)
        group = Adw.ToggleGroup(css_classes=["round"])
        for name, label in (("all", "All"), ("locked", "Locked"), ("unlocked", "Unlocked")):
            group.add(Adw.Toggle(name=name, label=label))
        group.set_active_name("all")
        group.connect("notify::active-name", self._mode_changed)
        bar.append(group)
        bulk = Gtk.Box(css_classes=["linked"])
        for label, tip, cb in (
            ("Unlock all", "Unlock every achievement in the list", lambda *_: self._bulk(True)),
            ("Lock all", "Lock every achievement in the list", lambda *_: self._bulk(False)),
            ("Invert", "Flip every achievement in the list", lambda *_: self._invert()),
        ):
            b = Gtk.Button(label=label, tooltip_text=tip)
            b.connect("clicked", cb)
            bulk.append(b)
        bar.append(bulk)
        cheat = Gtk.Button(icon_name="edit-clear-all-symbolic", tooltip_text="Remove cheated achievements…")
        cheat.connect("clicked", lambda *_: self.open_uncheat(None))
        bar.append(cheat)
        return bar

    def _build_pending_bar(self) -> Gtk.Widget:
        bar = Gtk.ActionBar()
        self.pending_label = Gtk.Label(css_classes=["heading"])
        bar.pack_start(self.pending_label)
        apply = Gtk.Button(label="Apply…", css_classes=["pill", "suggested-action"])
        apply.connect("clicked", lambda *_: self._confirm())
        revert = Gtk.Button(label="Revert", css_classes=["pill"])
        revert.connect("clicked", lambda *_: self.revert())
        bar.pack_end(apply)
        bar.pack_end(revert)
        return bar

    def _setup_row(self, _factory, list_item: Gtk.ListItem) -> None:
        row = AchRow(self)
        self._rows.add(row)
        list_item.set_child(row)
        list_item.set_activatable(False)

    # data ---------------------------------------------------------------------------------
    def _ensure_worker(self) -> WorkerProxy:
        if self.worker is None or not self.worker.alive:
            if self.worker is not None:
                self.worker.close()
            self.worker = WorkerProxy(self.info.appid)
        return self.worker

    def load(self) -> None:
        self.stack.set_visible_child_name("loading")
        self._ensure_worker().call("load", {}, self._loaded)

    def _loaded(self, ok: bool, payload) -> None:
        if not ok:
            self.error.set_description(str(payload))
            self.stack.set_visible_child_name("error")
            return
        self.set_game(GameData.from_dict(payload))
        self.stack.set_visible_child_name("content")

    def set_game(self, game: GameData) -> None:
        self.game = game
        self.pending.clear()
        self.set_title(game.name)
        self.hero_title.set_label(game.name)
        self.store.splice(0, self.store.get_n_items(), [AchItem(a) for a in game.achievements])
        self._rebuild_stats()
        self._update_summary()
        self._pending_changed()
        if not game.achievements:
            self.no_match.set_title("This game has no achievements")
            self.no_match.set_description(
                None if game.has_schema else "Steam has no achievement data for it, or it never shipped any.")

    def _rebuild_stats(self) -> None:
        self.stats_page.remove(self.stats_group)
        self.stats_group = Adw.PreferencesGroup(
            title="Stats", description="Edit a value and press the check mark to stage it. Nothing is written until you apply.")
        self.stats_page.add(self.stats_group)
        self._stat_rows = {}
        for s in self.game.stats:
            bits = []
            if s.min is not None or s.max is not None:
                lo = fmt_value(s.min) if s.min is not None else "any"
                hi = fmt_value(s.max) if s.max is not None else "any"
                bits.append(f"{lo} to {hi}")
            if s.increment_only:
                bits.append("only increases")
            if s.protected:
                bits.append("protected")
            row = Adw.EntryRow(title=s.name + (f"  ·  {', '.join(bits)}" if bits else ""),
                               text=fmt_value(s.value), show_apply_button=True)
            row.set_sensitive(not s.protected)
            row.connect("apply", self._stat_apply, s)
            row.connect("changed", lambda r: r.remove_css_class("error"))
            self.stats_group.add(row)
            self._stat_rows[s.id] = row
        self.stats_view_page.set_visible(bool(self.game.stats))

    def _update_summary(self) -> None:
        g = self.game
        total = len(g.achievements)
        done = sum(a.achieved for a in g.achievements)
        pct = (100 * done // total) if total else 0
        self.hero_sub.set_label(f"{done} of {total} unlocked  ·  {pct}%" if total else "No achievements")
        self.hero_bar.set_fraction(done / total if total else 0)

    # filtering ----------------------------------------------------------------------------
    def _match(self, item: AchItem) -> bool:
        a = item.state
        if self._mode == "locked" and a.achieved or self._mode == "unlocked" and not a.achieved:
            return False
        q = self._query
        return not q or q in a.name.casefold() or q in a.description.casefold() or q in a.id.casefold()

    def _search_changed(self, entry) -> None:
        self._query = entry.get_text().strip().casefold()
        self.filter.changed(Gtk.FilterChange.DIFFERENT)

    def _mode_changed(self, group, _pspec) -> None:
        self._mode = group.get_active_name() or "all"
        self.filter.changed(Gtk.FilterChange.DIFFERENT)

    def _update_empty(self) -> None:
        self.ach_stack.set_visible_child_name("list" if self.filtered.get_n_items() else "empty")

    def _shown(self) -> list[AchievementState]:
        return [self.filtered.get_item(i).state for i in range(self.filtered.get_n_items())]

    # staging ------------------------------------------------------------------------------
    def stage(self, plan: dict[str, bool]) -> None:
        if self.game is None:
            return
        self.pending.update(plan, self.game)
        self._pending_changed()

    def _bulk(self, achieved: bool) -> None:
        self.stage({a.id: achieved for a in self._shown() if not a.protected})

    def _invert(self) -> None:
        self.stage({a.id: not self.pending.target_achieved(a) for a in self._shown() if not a.protected})

    def _stat_apply(self, row: Adw.EntryRow, s) -> None:
        try:
            value = validate_stat(s, row.get_text())
        except ValueError as e:
            row.add_css_class("error")
            self.window.toast(str(e))
            return
        self.pending.set_stat(s, value)
        self._pending_changed()

    def revert(self) -> None:
        self.pending.clear()
        if self.game:
            for s in self.game.stats:
                row = self._stat_rows.get(s.id)
                if row is not None:
                    row.set_text(fmt_value(s.value))
        self._pending_changed()

    def _pending_changed(self) -> None:
        for row in list(self._rows):
            row.refresh()
        n = self.pending.count
        self.pending_label.set_label(f"{n} pending change{'s' if n != 1 else ''}")
        self.toolbar.set_reveal_bottom_bars(n > 0)

    def _confirm(self) -> None:
        if self.game is None or not self.pending.count:
            return
        to_unlock, to_lock, stat_changes = self.pending.split(self.game)
        confirm_changes(self.window, to_unlock, to_lock, stat_changes, self._apply)

    def _apply(self) -> None:
        n = self.pending.count
        payload = {"achievements": dict(self.pending.achievements), "stats": dict(self.pending.stats),
                   "kinds": {s.id: s.kind for s in self.game.stats if s.id in self.pending.stats}}
        self.toolbar.set_sensitive(False)

        def done(ok, data):
            self.toolbar.set_sensitive(True)
            if ok:
                self.set_game(GameData.from_dict(data))
                self.window.toast(f"Stored {n} change{'s' if n != 1 else ''} on Steam")
            else:
                self.window.toast(f"Couldn't apply changes: {data}. Use Reload to see what Steam has.", timeout=8)

        self._ensure_worker().call("apply", payload, done)

    # actions ------------------------------------------------------------------------------
    def open_uncheat(self, anchor_id: str | None) -> None:
        if self.game is None:
            return
        RemoveCheatedDialog(self.game, anchor_id, self.stage).present(self.window)

    def _uncheat_action(self, _action, param) -> None:
        self.open_uncheat(param.get_string())

    def _copy_id(self, _action, param) -> None:
        self.get_clipboard().set(param.get_string())
        self.window.toast("API name copied")

    def shutdown(self) -> None:
        if self.worker is not None:
            self.worker.close()
            self.worker = None
