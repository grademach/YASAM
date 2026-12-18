"""Application and main window."""
from __future__ import annotations

import sys
from pathlib import Path

import gi

gi.require_version("Gtk", "4.0")
gi.require_version("Adw", "1")
from gi.repository import Adw, Gdk, Gio, Gtk  # noqa: E402

from yasam.games import GameInfo, list_owned_games, local_art, store_art_url  # noqa: E402

APP_ID = "io.github.yasam.Yasam"


def load_games() -> list[GameInfo]:
    from yasam.steam import SteamClient, steam_root

    with SteamClient(0) as client:
        return list_owned_games(client, steam_root())


class MainWindow(Adw.ApplicationWindow):
    def __init__(self, app: Adw.Application):
        super().__init__(application=app, title="YASAM", default_width=1180, default_height=800)
        self.set_size_request(420, 480)
        self.toasts = Adw.ToastOverlay()
        self.nav = Adw.NavigationView()
        self.nav.connect("popped", lambda _nav, page: getattr(page, "shutdown", lambda: None)())
        self.toasts.set_child(self.nav)
        self.set_content(self.toasts)

        from yasam.ui.picker import PickerPage

        self.picker = PickerPage(self.open_game, load_games)
        self.nav.add(self.picker)

        for name, cb in (("open-appid", self._open_appid), ("reload", lambda *_: self.picker.reload()),
                         ("about", self._about)):
            action = Gio.SimpleAction(name=name)
            action.connect("activate", cb)
            self.add_action(action)
        self.connect("close-request", self._on_close)

    def toast(self, text: str, timeout: int = 3) -> None:
        self.toasts.add_toast(Adw.Toast(title=text, timeout=timeout))

    def open_game(self, info: GameInfo) -> None:
        from yasam.ui.game_page import GamePage

        self.nav.push(GamePage(self, info))

    def open_appid(self, appid: int) -> None:
        from yasam.steam import steam_root

        try:
            root = steam_root()
        except Exception:
            root = Path("/nonexistent")
        self.open_game(GameInfo(appid, f"App {appid}", "game", True, local_art(root, appid), store_art_url(appid)))

    def _open_appid(self, *_):
        entry = Gtk.Entry(placeholder_text="e.g. 620", input_purpose=Gtk.InputPurpose.DIGITS, activates_default=True)
        dialog = Adw.AlertDialog(heading="Open AppID", body="Open any game by its Steam AppID.", extra_child=entry)
        dialog.add_response("cancel", "Cancel")
        dialog.add_response("open", "Open")
        dialog.set_response_appearance("open", Adw.ResponseAppearance.SUGGESTED)
        dialog.set_default_response("open")

        def response(_d, rid):
            text = entry.get_text().strip()
            if rid == "open" and text.isdigit() and int(text) > 0:
                self.open_appid(int(text))
            elif rid == "open":
                self.toast("Enter a numeric AppID")

        dialog.connect("response", response)
        dialog.present(self)

    def _about(self, *_):
        about = Adw.AboutDialog(
            application_name="YASAM", application_icon="applications-games", version="0.1.0",
            developer_name="YASAM contributors", license_type=Gtk.License.ZLIB,
            comments="Yet Another Steam Achievement Manager, for Linux.\n"
                     "Inspired by gibbed's Steam Achievement Manager.",
            website="https://github.com/gibbed/SteamAchievementManager")
        about.present(self)

    def _on_close(self, *_):
        for page in list(self.nav.get_navigation_stack()):
            getattr(page, "shutdown", lambda: None)()
        return False


class YasamApp(Adw.Application):
    def __init__(self):
        super().__init__(application_id=APP_ID, flags=Gio.ApplicationFlags.DEFAULT_FLAGS)

    def do_startup(self):
        Adw.Application.do_startup(self)
        css = Gtk.CssProvider()
        css.load_from_path(str(Path(__file__).with_name("style.css")))
        Gtk.StyleContext.add_provider_for_display(Gdk.Display.get_default(), css,
                                                  Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION)
        self.set_accels_for_action("win.open-appid", ["<Control>o"])
        self.set_accels_for_action("win.reload", ["<Control>r"])

    def do_activate(self):
        win = self.get_active_window() or MainWindow(self)
        win.present()


def run() -> int:
    return YasamApp().run([sys.argv[0]])
