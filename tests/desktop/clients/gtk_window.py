"""A small GTK 4 client for the session tests of how windows are framed and attached (tests/desktop/session/test_app_windows.py).

    gtk_window.py csd         a libadwaita window with its own header bar: it draws its own frame
    gtk_window.py plain       a GtkWindow with no titlebar widget: GTK asks the compositor for a frame
    gtk_window.py parent      a libadwaita window that opens a modal dialog (GtkWindow, transient for it) when the file
                              `$BX_CLIENT_CONTROL/open` appears and closes it when `$BX_CLIENT_CONTROL/close` does; with
                              `modeless` in `BX_CLIENT_DIALOG` the dialog is transient but not modal, and with `BX_CLIENT_DIALOG_DARK` set
                              it is dark
    gtk_window.py windows     a small window that stays, and ordinary windows that open when the file
                              `$BX_CLIENT_CONTROL/open-window` appears and close on a close request, the program staying up
                              (each ordinary window is titled `extra`)

Every mode also keeps `$BX_CLIENT_CONTROL/cursor-size` at the pointer size GTK reads from the desktop's settings.

The application id is `bx.<mode>`, so a test finds the window by it. GDK_BACKEND=x11 runs the same client as an X11 one.
"""

import os
import sys

import gi

gi.require_version("Gtk", "4.0")
gi.require_version("Adw", "1")
from gi.repository import Adw, GLib, Gtk  # noqa: E402

MODE = sys.argv[1] if len(sys.argv) > 1 else "csd"
CONTROL = os.environ.get("BX_CLIENT_CONTROL", "/tmp")


def csd_window(app, title):
    window = Adw.ApplicationWindow(application=app, title=title)
    window.set_default_size(520, 360)
    view = Adw.ToolbarView()
    view.add_top_bar(Adw.HeaderBar())
    view.set_content(Gtk.Label(label=title))
    window.set_content(view)
    return window


def publish_cursor_size():
    """Writes the pointer size GTK has from the desktop's settings to `$BX_CLIENT_CONTROL/cursor-size`, now and when it changes."""
    settings = Gtk.Settings.get_default()

    def write(*_):
        try:
            with open(os.path.join(CONTROL, "cursor-size"), "w") as out:
                out.write(str(settings.props.gtk_cursor_theme_size))
        except OSError:
            pass  # a session that has no control directory does not read it

    settings.connect("notify::gtk-cursor-theme-size", write)
    write()


def activate(app):
    publish_cursor_size()
    if MODE == "plain":
        window = Gtk.ApplicationWindow(application=app, title="plain")
        window.set_default_size(520, 360)
        window.set_child(Gtk.Label(label="a window with no titlebar of its own"))
        window.present()
        return

    if MODE == "windows":
        # A small blue window that stays, and ordinary windows (the compositor frames them) that come and go with the files
        # `$BX_CLIENT_CONTROL/open-window` and `close-window`. The program keeps running when one closes, so its connection is there
        # while the window goes: that is a window destroyed by its client, which the compositor can play a close motion on.
        main = Gtk.ApplicationWindow(application=app, title="windows")
        main.set_default_size(160, 90)
        main.set_child(Gtk.Label(label="stays"))
        provider = Gtk.CssProvider()
        provider.load_from_string("window.stays { background: #204a87; }")
        Gtk.StyleContext.add_provider_for_display(main.get_display(), provider, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION)
        main.add_css_class("stays")
        main.present()
        extra: list[Gtk.ApplicationWindow] = []

        def poll_windows():
            opened = os.path.join(CONTROL, "open-window")
            if os.path.exists(opened):
                os.remove(opened)
                window = Gtk.ApplicationWindow(application=app, title="extra")
                window.set_default_size(500, 320)
                window.set_child(Gtk.Label(label="an ordinary window"))
                window.connect("close-request", lambda *_: extra.remove(window) or False)
                extra.append(window)
                window.present()
            return True

        GLib.timeout_add(50, poll_windows)
        return
    window = csd_window(app, MODE)
    window.present()
    if MODE != "parent":
        return
    state = {"dialog": None}

    def poll():
        opened = os.path.exists(os.path.join(CONTROL, "open"))
        closed = os.path.exists(os.path.join(CONTROL, "close"))
        if opened and state["dialog"] is None:
            os.remove(os.path.join(CONTROL, "open"))
            dialog = Gtk.Window(
                title="dialog", transient_for=window, modal=os.environ.get("BX_CLIENT_DIALOG") != "modeless"
            )
            dialog.set_default_size(300, 160)
            dialog.set_child(Gtk.Label(label="a dialog"))
            if os.environ.get("BX_CLIENT_DIALOG_DARK"):
                provider = Gtk.CssProvider()
                provider.load_from_string("window.dark { background: #202020; color: #f0f0f0; }")
                Gtk.StyleContext.add_provider_for_display(
                    dialog.get_display(), provider, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION
                )
                dialog.add_css_class("dark")
            dialog.present()
            state["dialog"] = dialog
        if closed and state["dialog"] is not None:
            os.remove(os.path.join(CONTROL, "close"))
            state["dialog"].destroy()
            state["dialog"] = None
        return True

    GLib.timeout_add(100, poll)


app = Adw.Application(application_id=f"bx.{MODE}")
app.connect("activate", activate)
app.run([sys.argv[0]])
