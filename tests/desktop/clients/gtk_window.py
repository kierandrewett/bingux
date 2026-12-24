"""A small GTK 4 client for the session tests of how windows are framed and attached (tests/desktop/session/test_app_windows.py).

    gtk_window.py csd         a libadwaita window with its own header bar: it draws its own frame
    gtk_window.py plain       a GtkWindow with no titlebar widget: GTK asks the compositor for a frame
    gtk_window.py parent      a libadwaita window that opens a modal dialog (GtkWindow, transient for it) when the file
                              `$BX_CLIENT_CONTROL/open` appears and closes it when `$BX_CLIENT_CONTROL/close` does; with
                              `modeless` in `BX_CLIENT_DIALOG` the dialog is transient but not modal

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


def activate(app):
    if MODE == "plain":
        window = Gtk.ApplicationWindow(application=app, title="plain")
        window.set_default_size(520, 360)
        window.set_child(Gtk.Label(label="a window with no titlebar of its own"))
        window.present()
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
