"""Confirmation and "remove cheated achievements" dialogs."""
from __future__ import annotations

from collections.abc import Callable
from datetime import datetime

from gi.repository import Adw, Gtk, Pango

from yasam.changes import CHEAT_DISCLAIMER, same_time
from yasam.model import AchievementState, GameData, StatState


def fmt_time(ts: int) -> str:
    return datetime.fromtimestamp(ts).strftime("%b %-d, %Y · %H:%M:%S") if ts else ""


def fmt_value(v) -> str:
    return f"{v:g}" if isinstance(v, float) else str(v)


def _section(box: Gtk.Box, title: str, lines: list[str]) -> None:
    if not lines:
        return
    box.append(Gtk.Label(label=title, xalign=0, css_classes=["section-title"]))
    for line in lines:
        box.append(Gtk.Label(label=line, xalign=0, wrap=True, css_classes=["change-list"]))


def confirm_changes(parent: Gtk.Widget, to_unlock: list[AchievementState], to_lock: list[AchievementState],
                    stat_changes: list[tuple[StatState, object, object]], on_confirm: Callable[[], None]) -> None:
    total = len(to_unlock) + len(to_lock) + len(stat_changes)
    body = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=4)
    _section(body, f"Unlock ({len(to_unlock)})", [a.name for a in to_unlock])
    _section(body, f"Lock ({len(to_lock)})", [a.name for a in to_lock])
    _section(body, f"Stats ({len(stat_changes)})",
             [f"{s.name}: {fmt_value(old)} → {fmt_value(new)}" for s, old, new in stat_changes])
    scroller = Gtk.ScrolledWindow(child=body, propagate_natural_height=True, max_content_height=320,
                                  hscrollbar_policy=Gtk.PolicyType.NEVER)
    dialog = Adw.AlertDialog(
        heading=f"Apply {total} change{'s' if total != 1 else ''}?",
        body="These changes are written to your Steam account and show up on your profile.",
        extra_child=scroller)
    dialog.add_response("cancel", "Cancel")
    dialog.add_response("apply", "Apply")
    dialog.set_response_appearance("apply", Adw.ResponseAppearance.DESTRUCTIVE)
    dialog.set_default_response("cancel")
    dialog.set_close_response("cancel")
    dialog.connect("response", lambda _d, rid: on_confirm() if rid == "apply" else None)
    dialog.present(parent)


class RemoveCheatedDialog(Adw.Dialog):
    """Pick an achievement; every unlocked one with the same unlock time gets staged for locking."""

    def __init__(self, game: GameData, anchor_id: str | None, on_stage: Callable[[dict[str, bool]], None]):
        super().__init__(title="Remove cheated achievements", content_width=560, content_height=680)
        self._game = game
        self._on_stage = on_stage
        self._unlocked = sorted((a for a in game.achievements if a.achieved and a.unlock_time > 0),
                                key=lambda a: (-a.unlock_time, a.name.casefold()))
        self._matches: list[AchievementState] = []

        header = Adw.HeaderBar()
        view = Adw.ToolbarView(top_bar_style=Adw.ToolbarStyle.FLAT)
        view.add_top_bar(header)

        box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=18, margin_top=6, margin_bottom=18,
                      margin_start=18, margin_end=18)
        warn = Gtk.Box(spacing=12, css_classes=["disclaimer"])
        warn.append(Gtk.Image(icon_name="dialog-warning-symbolic", valign=Gtk.Align.START, pixel_size=20))
        warn.append(Gtk.Label(label=CHEAT_DISCLAIMER, wrap=True, xalign=0, hexpand=True,
                              wrap_mode=Pango.WrapMode.WORD_CHAR))
        box.append(warn)

        if not self._unlocked:
            box.append(Adw.StatusPage(icon_name="emblem-ok-symbolic", title="Nothing to remove",
                                      description="No achievement in this game is unlocked with a known unlock time."))
            view.set_content(box)
            self.set_child(view)
            return

        group = Adw.PreferencesGroup()
        labels = Gtk.StringList.new([f"{a.name}  ·  {fmt_time(a.unlock_time)}" for a in self._unlocked])
        self.combo = Adw.ComboRow(title="Cheated achievement", model=labels, enable_search=True,
                                  subtitle="One you know was unlocked by a cheat or a tool")
        self.combo.set_expression(Gtk.PropertyExpression.new(Gtk.StringObject, None, "string"))
        index = next((i for i, a in enumerate(self._unlocked) if a.id == anchor_id), 0)
        self.combo.set_selected(index)
        self.combo.connect("notify::selected", lambda *_: self._recompute())
        self.spin = Adw.SpinRow.new_with_range(0, 3600, 1)
        self.spin.set_title("Time window")
        self.spin.set_subtitle("Seconds before or after its unlock time")
        self.spin.connect("notify::value", lambda *_: self._recompute())
        group.add(self.combo)
        group.add(self.spin)
        box.append(group)

        self.result_group = Adw.PreferencesGroup()
        self.result_list = Gtk.ListBox(css_classes=["boxed-list"], selection_mode=Gtk.SelectionMode.NONE)
        self.result_group.add(self.result_list)
        box.append(self.result_group)

        scroller = Gtk.ScrolledWindow(child=box, hscrollbar_policy=Gtk.PolicyType.NEVER, vexpand=True)
        view.set_content(scroller)

        bar = Gtk.Box(spacing=12, margin_top=12, margin_bottom=12, margin_start=18, margin_end=18,
                      halign=Gtk.Align.END)
        cancel = Gtk.Button(label="Cancel", css_classes=["pill"])
        cancel.connect("clicked", lambda *_: self.close())
        self.stage_btn = Gtk.Button(css_classes=["pill", "destructive-action"])
        self.stage_btn.connect("clicked", self._stage)
        bar.append(cancel)
        bar.append(self.stage_btn)
        view.add_bottom_bar(bar)
        self.set_child(view)
        self._recompute()

    def _recompute(self) -> None:
        anchor = self._unlocked[self.combo.get_selected()]
        self._matches = same_time(self._game.achievements, anchor.id, int(self.spin.get_value()))
        self.result_list.remove_all()
        for a in self._matches:
            row = Adw.ActionRow(title=a.name, subtitle=fmt_time(a.unlock_time), title_lines=1)
            if a.id == anchor.id:
                row.add_suffix(Gtk.Label(label="picked", css_classes=["tag", "accent"], valign=Gtk.Align.CENTER))
            self.result_list.append(row)
        n = len(self._matches)
        self.result_group.set_title(f"Will be locked ({n})")
        self.result_group.set_description(
            "Unlocked at the same second" if int(self.spin.get_value()) == 0
            else f"Unlocked within {int(self.spin.get_value())} s")
        self.stage_btn.set_label(f"Stage {n} lock{'s' if n != 1 else ''}")
        self.stage_btn.set_sensitive(n > 0)

    def _stage(self, *_):
        self._on_stage({a.id: False for a in self._matches})
        self.close()
