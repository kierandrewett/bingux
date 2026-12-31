"""A GTK 4 window with one text field, for the session tests of what is typed into a real application's field
(tests/desktop/session/test_emoji.py).

    gtk_entry.py FILE [TEXT [POSITION [LEFT TOP [popover]]]]

The field starts as `TEXT` with its caret at `POSITION` (the end by default), `LEFT` and `TOP` pixels from the window's corner
(60 and 120 by default). GTK enables its `zwp_text_input_v3` while the field has the keyboard, as any application's field does.
The file `FILE` holds `TEXT|POSITION` (the field's text, then the caret's place in characters) after every change, so a test reads
what the application ended up with, not what was sent to it. The application id is `bx.entry`.

With `popover` the window also has a button whose popover holds a second field, and the popover opens half a second after the
window is shown and takes the keyboard (GTK 4 shows it as an `xdg_popup` that grabs the keyboard). The popover's field starts empty
and writes `TEXT|POSITION` to `FILE.popover`.
"""

import sys

import gi

gi.require_version("Gtk", "4.0")
from gi.repository import GLib, Gtk  # noqa: E402

PATH = sys.argv[1]
TEXT = sys.argv[2] if len(sys.argv) > 2 else ""
POSITION = int(sys.argv[3]) if len(sys.argv) > 3 else -1
LEFT = int(sys.argv[4]) if len(sys.argv) > 4 else 60
TOP = int(sys.argv[5]) if len(sys.argv) > 5 else 120
POPOVER = len(sys.argv) > 6 and sys.argv[6] == "popover"


def follow(entry, path=None):
    """Writes `TEXT|POSITION` of `entry` to the file (`PATH` by default) after every change."""

    def write(*_):
        with open(path or PATH, "w") as out:
            out.write(f"{entry.get_text()}|{entry.get_position()}")

    entry.connect("changed", write)
    entry.connect("notify::cursor-position", write)
    return write


def activate(app):
    window = Gtk.ApplicationWindow(application=app, title="entry")
    window.set_default_size(520, 360)
    entry = Gtk.Entry(
        text=TEXT, hexpand=True, margin_start=LEFT, margin_end=LEFT, margin_top=TOP, valign=Gtk.Align.START
    )
    write = follow(entry)
    if POPOVER:
        box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
        box.append(entry)
        button = Gtk.MenuButton(label="more", halign=Gtk.Align.START, margin_start=LEFT, margin_top=20)
        popover = Gtk.Popover()
        inner = Gtk.Entry(width_chars=24)
        popover.set_child(inner)
        button.set_popover(popover)
        box.append(button)
        window.set_child(box)
    else:
        window.set_child(entry)
    window.present()
    entry.grab_focus()
    entry.set_position(POSITION)
    write()
    if POPOVER:

        def open_popover():
            button.popup()
            inner.grab_focus()
            follow(inner, PATH + ".popover")()
            return False

        GLib.timeout_add(500, open_popover)


app = Gtk.Application(application_id="bx.entry")
app.connect("activate", activate)
app.run(None)
