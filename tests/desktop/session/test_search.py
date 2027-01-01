"""The search plugin in a real Gnoblin session (design/surfaces/search.md).

Each test starts its own headless Gnoblin with the search plugin (a native plugin: it reads the Super tap in the compositor's
input path itself) and a stand-in for `bingux-searchd` that speaks the real protocol on the socket the plugin looks for. Input is real: a virtual
keyboard (`wtype`) and the virtual pointer. What is checked is read from screenshots and from what the stand-in heard.

The preview worker is a stand-in too (`BINGUX_PREVIEW_HELPER`): it answers `info` for a text file with the lines of the
worker's own answer, so the pane is drawn from data of the real shape without Poppler, LibreOffice or Pillow in the sandbox.

Differences from the QML shell that remain are listed in `design/surfaces/search.md`.
"""

from __future__ import annotations

import json
import socket
import stat
import threading
import time
from pathlib import Path

import numpy as np
import pytest
from bxdesktop import Session, backdrop
from bxdesktop.kdl import SessionConfig, native_plugin
from bxdesktop.session import processes_in_namespace
from PIL import Image

pytestmark = pytest.mark.needs_gnoblin

CARD_WIDTH = 660
BAR = 32
# No dock plugin runs in these sessions: the QML with `desktop.dock` off keeps nothing under the card (`shell.qml:209`, `dockSafeInset`).
DOCK = 0

PREVIEW_HELPER = r"""#!/usr/bin/env python3
import json, sys
TABLES = {
    "users": {"columns": ["id", "name"], "rows": [["1", "Ada"], ["2", "Grace"]]},
    "orders": {"columns": ["sku", "item"], "rows": [["10", "pencil"], ["11", "ruler"], ["12", "eraser"]]},
}
def table(name, offset=0):
    return {"tables": list(TABLES), "table": name, "offset": offset, "hasMore": False, **TABLES[name]}
print(json.dumps({"ready": True}), flush=True)
for line in sys.stdin:
    message = json.loads(line)
    if message.get("op") != "request":
        continue
    args = message["args"]
    with open("/tmp/helper.log", "a") as log:
        log.write(json.dumps(args) + "\n")
    if args[0] == "table":
        data = table(args[2], int(args[3]))
    elif args[0] == "info" and args[1].endswith("wide.sqlite"):
        wide = {"columns": ["column%d" % n for n in range(12)], "rows": [["a value that is long enough to need room %d" % n for n in range(12)]], "tables": ["wide"], "table": "wide", "offset": 0, "hasMore": False}
        data = {"kind": "database", "file": {"type": "SQLite database", "sizeBytes": 20480, "modified": 1700000000}, **wide}
    elif args[0] == "info" and args[1].endswith(".sqlite"):
        data = {"kind": "database", "file": {"type": "SQLite database", "sizeBytes": 20480, "modified": 1700000000}, **table("users")}
    elif args[0] == "info":
        data = {
            "kind": "text",
            "file": {"type": "Plain text", "sizeBytes": 812, "modified": 1700000000},
            "text": "A line of the file.\nAnother line.\n",
            "format": "plain",
            "truncated": False,
        }
    else:
        data = {"error": "no pages"}
    print(json.dumps({"id": message["id"], "data": data}), flush=True)
"""


# The desktop's thumbnailer for PNG files, as a package would install it: it writes a 64 px square of one colour to the file it
# is given (`%o`).
THUMBNAILER_ENTRY = """[Thumbnailer Entry]
TryExec=/tmp/bin/fake-thumbnailer
Exec=/tmp/bin/fake-thumbnailer %i %o %s
MimeType=image/png;
"""
THUMBNAILER = r"""#!/usr/bin/env python3
import struct, sys, zlib
def chunk(kind, data):
    body = kind + data
    return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body))
row = b"\x00" + bytes([255, 0, 255]) * 64
png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", 64, 64, 8, 2, 0, 0, 0))
png += chunk(b"IDAT", zlib.compress(row * 64)) + chunk(b"IEND", b"")
open(sys.argv[2], "wb").write(png)
"""
HOME_FILES = {
    ".local/share/thumbnailers/fake.thumbnailer": THUMBNAILER_ENTRY,
    "Pictures/photo.png": b"not a picture, the thumbnailer does not read it",
    "Documents/data.sqlite": b"SQLite format 3",
    "Documents/wide.sqlite": b"SQLite format 3",
}


def application(identifier: str, title: str, score: float) -> dict:
    return {
        "resultId": identifier,
        "desktopId": f"{identifier}.desktop",
        "providerId": "applications",
        "kind": "application",
        "title": title,
        "subtitle": "An application",
        "icon": "application-x-executable",
        "score": score,
    }


def a_file(identifier: str, path: str, score: float) -> dict:
    return {
        "resultId": identifier,
        "providerId": "files",
        "kind": "file",
        "title": path.rsplit("/", 1)[-1],
        "subtitle": path,
        "icon": "text-x-generic",
        "score": score,
    }


class Daemon:
    """A stand-in for `bingux-searchd`: `fi` finds three applications and a text file, `ph` a picture and `da` a database in the
    session's home, anything else nothing."""

    def __init__(self, path: Path, home: str = "/home/user") -> None:
        self.home = home
        path.parent.mkdir(parents=True, exist_ok=True)
        path.unlink(missing_ok=True)
        self.server = socket.socket(socket.AF_UNIX)
        self.server.bind(str(path))
        self.server.listen(4)
        self.heard: list[dict] = []
        self.connections = 0
        self.stopping = False
        threading.Thread(target=self._accept, daemon=True).start()

    def _accept(self) -> None:
        while not self.stopping:
            try:
                connection, _ = self.server.accept()
            except OSError:
                return
            self.connections += 1
            threading.Thread(target=self._serve, args=(connection,), daemon=True).start()

    def _serve(self, connection: socket.socket) -> None:
        reader = connection.makefile("r")
        for line in reader:
            message = json.loads(line)
            self.heard.append(message)
            identifier = message.get("requestId", "x")
            if message["type"] == "query":
                text = message["query"]
                results = {
                    "fi": [
                        application("files", "Files", 0.95),
                        application("firefox", "Firefox", 0.9),
                        application("fonts", "Fonts", 0.8),
                        a_file("notes", "/home/user/notes.txt", 0.5),
                    ],
                    "ph": [a_file("photo", f"{self.home}/Pictures/photo.png", 0.9)],
                    "da": [a_file("data", f"{self.home}/Documents/data.sqlite", 0.9)],
                    "wi": [a_file("wide", f"{self.home}/Documents/wide.sqlite", 0.9)],
                }.get(text, [])
                reply = {
                    "protocolVersion": 1,
                    "type": "results",
                    "requestId": identifier,
                    "complete": True,
                    "elapsedUsec": 5,
                    "results": results,
                }
            elif message["type"] == "activate":
                reply = {"protocolVersion": 1, "type": "activated", "requestId": identifier}
            else:
                continue
            connection.sendall((json.dumps(reply) + "\n").encode())

    def of(self, kind: str) -> list[dict]:
        return [message for message in self.heard if message["type"] == kind]

    def stop(self) -> None:
        self.stopping = True
        self.server.close()


@pytest.fixture
def library(plugin_stack):
    found = plugin_stack.shell_plugin("bingux-shell-search")
    if found is None:
        pytest.skip(
            "search is not built: `cargo build --manifest-path shell/Cargo.toml -p bingux-shell-search`, then BINGUX_SHELL_TARGET"
        )
    return found


@pytest.fixture
def start(request, plugin_stack, artifact_root, library):
    sessions: list[tuple[Session, Daemon]] = []

    def start(
        env: dict[str, str] | None = None, name: str = "", daemon: bool = True, wallpaper: bool = False
    ) -> tuple[Session, Daemon | None]:
        """With `wallpaper`, the desktop behind the card is a bright solid picture, so a surface that draws black around
        itself shows (the compositor's own background is black)."""
        config = SessionConfig(
            renderer=request.config.getoption("--renderer"),
            plugins=(
                *((backdrop.plugin(plugin_stack),) if wallpaper else ()),
                native_plugin("search", library, bar_height=BAR),
            ),
        )
        label = f"search-{request.node.name}{name}"
        helper = {"BINGUX_PREVIEW_HELPER": "/tmp/bin/preview-helper"}
        session = Session(
            plugin_stack,
            artifact_root / label,
            name=label,
            gpu=request.config.getoption("--gpu"),
            desktop="plugins",
            config=config,
            services=(),
            env={**helper, **(env or {})},
            home_files={**HOME_FILES, **(backdrop.HOME_FILES if wallpaper else {})},
        )
        stand_in = None
        session.start()
        script = session.root / "tmp" / "bin" / "preview-helper"
        script.parent.mkdir(parents=True, exist_ok=True)
        script.write_text(PREVIEW_HELPER)
        script.chmod(script.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
        thumbnailer = script.with_name("fake-thumbnailer")
        thumbnailer.write_text(THUMBNAILER)
        thumbnailer.chmod(script.stat().st_mode)
        if daemon:
            stand_in = Daemon(session.root / "run" / "bingux" / "search-v1.sock", session.home)
        sessions.append((session, stand_in))
        session.wait_until(lambda: plugin_state(session, "search") == "running", 30, "the search plugin to run")
        # A desktop's size: the card and the preview beside it (500 px, 12 px off the card) need more than the harness's 1024 px.
        output = session._objects("output")[0]["id"]
        session.gnoblinctl("output", "call", str(output), "apply", "mode=1920x1080@60.000", "scale=1")
        session.relayout()
        if wallpaper:
            backdrop.show(session)
        if stand_in is not None:
            # The plugin connects with a backoff while there is no socket: a query typed before it has connected is held back
            # until the connection is made, so the tests start once it has.
            session.wait_until(lambda: stand_in.connections > 0, 30, "the plugin to connect to the daemon")
        return session, stand_in

    yield start
    for session, stand_in in sessions:
        if stand_in is not None:
            stand_in.stop()
        session.stop()
        assert not session.leftover, f"processes left in the session's PID namespace: {session.leftover}"


def plugin_state(session: Session, name: str) -> str | None:
    rows = session._gnoblin_json("plugin", "list")
    return next((row for row in rows if row["name"] == name), {}).get("state")


def changed_box(before: np.ndarray, after: np.ndarray, tolerance: int = 6):
    """The bounding box (x0, y0, x1, y1) of what differs between two screenshots, or None."""
    difference = np.abs(before[..., :3].astype(np.int16) - after[..., :3].astype(np.int16)).max(axis=-1) > tolerance
    rows, columns = np.where(difference)
    if rows.size == 0:
        return None
    return int(columns.min()), int(rows.min()), int(columns.max()) + 1, int(rows.max()) + 1


def card_box(session: Session, blank: np.ndarray):
    return changed_box(blank, session.capture().pixels)


# What a menu is at least, against what else changes between two captures: the field's caret blinks (a few px wide and about 20 tall)
# and a row lit or pressed by the pointer is 50 px tall. A menu has two rows or more of its own.
MENU_MIN_WIDTH = 40
MENU_MIN_HEIGHT = 60


def menu_box(session: Session, plain: np.ndarray):
    """The box (x0, y0, x1, y1) of what the application menu adds to `plain`, a capture taken without it, or None while there is
    none: the caret in another phase than in `plain`, or a row lit by the pointer, does not make a menu."""
    box = changed_box(plain, session.capture().pixels)
    if box is None or box[2] - box[0] <= MENU_MIN_WIDTH or box[3] - box[1] <= MENU_MIN_HEIGHT:
        return None
    return box


def wait_for_card(session: Session, blank: np.ndarray, present: bool = True, timeout: float = 10.0):
    """The card's box once it is on screen (or gone)."""
    box = None

    def seen() -> bool:
        nonlocal box
        box = card_box(session, blank)
        return (box is not None) == present

    session.wait_until(seen, timeout, "the card to appear" if present else "the card to go", interval=0.2)
    return box


def steady_card_box(session: Session, blank: np.ndarray, timeout: float = 20.0):
    """The card's box once it has stayed the same over three looks half a second apart: rows that come late make it taller."""
    seen: list = []

    def steady() -> bool:
        seen.append(card_box(session, blank))
        del seen[:-3]
        time.sleep(0.5)
        return len(seen) == 3 and seen[0] is not None and seen[0] == seen[1] == seen[2]

    session.wait_until(steady, timeout, "the card to have its rows", interval=0.0)
    return seen[-1]


def test_a_tap_of_super_opens_the_card_above_the_middle_and_a_second_closes_it(start):
    session, _ = start()
    blank = session.settled().pixels.copy()
    _, _, width, height = session.size
    session.key("Super_L")
    box = wait_for_card(session, blank)
    session.screenshot("empty")
    x0, y0, x1, y1 = box
    # The card is 660 wide and 64 tall; the 1 px stroke the compositor draws outside it is not quite black, so what differs from the
    # blank screen is the card and that stroke: up to 1 px out from each edge.
    assert CARD_WIDTH <= x1 - x0 <= CARD_WIDTH + 2, box
    assert abs((x0 + x1) / 2 - width / 2) <= 1, "centred"
    layer = height - BAR - DOCK
    top = BAR + max(16, min(layer * 0.38 - 34, layer - DOCK - 16 - 64))
    # The plugin puts the card on a whole pixel, up to half a pixel under the formula, and the stroke the compositor draws is 1 px out.
    assert top - 1.5 <= y0 <= top + 2, f"the card's top {y0} against {top}"
    assert 64 <= y1 - y0 <= 66, box
    session.key("Super_L")
    wait_for_card(session, blank, present=False)
    session.log_report().assert_clean()


def search_status(session: Session) -> dict:
    """What `search::status` says: `{"open": BOOL, "query": TEXT}`."""
    text = session.gnoblinctl("plugin", "call", "search::status")
    start = text.index("{")
    return json.loads(text[start : text.rindex("}") + 1])


def test_keys_typed_at_once_after_the_tap_are_the_cards_and_never_the_windows(start):
    """A person taps Super and types ("fir" for Firefox) with no pause. Taking the keyboard is a write the compositor answers some
    frames later, so the keys of that gap would go to the window that had it (`design/surfaces/search.md`, "Keys typed before the
    card has the keyboard"): the plugin's input filter holds them and the card types them when it has the keyboard. The focused
    client, a terminal that writes every byte it is sent, hears none of them; the card's field holds all three, in order."""
    session, daemon = start()
    client = session.launch(["foot", "sh", "-c", "stty raw -echo; cat > /tmp/typed.txt"], title="foot")
    session.wait_focused(client)
    blank = session.settled().pixels.copy()
    # The harness's virtual keyboard answers each key when the compositor has taken it: the keys follow one another as fast as a
    # person's fingers can make them.
    session.key_tap("Super_L", settle=0)
    for letter in "fir":
        session.key_tap(letter, settle=0)
    wait_for_card(session, blank)
    time.sleep(1.5)
    session.screenshot("early-keys")
    heard = session.run(["cat", "/tmp/typed.txt"], check=False).stdout
    assert (search_status(session)["query"], heard) == ("fir", ""), (
        f"the field holds {search_status(session)['query']!r} and the focused client was sent {heard!r}"
    )
    session.wait_until(
        lambda: any(m["query"] == "fir" for m in daemon.of("query")), 10, "the query to reach the daemon"
    )
    session.log_report().assert_clean()


def test_a_capital_typed_at_once_after_the_tap_reaches_the_field_as_a_capital(start):
    """Shift is a modifier: it goes on to the window as always, and the filter reads it, so a letter typed with it down is held as
    the capital the keymap makes of it."""
    session, _ = start()
    client = session.launch(["foot", "sh", "-c", "stty raw -echo; cat > /tmp/typed.txt"], title="foot")
    session.wait_focused(client)
    blank = session.settled().pixels.copy()
    session.key_tap("Super_L", settle=0)
    session.key_down("Shift_L", settle=0)
    session.key_tap("f", settle=0)
    session.key_up("Shift_L", settle=0)
    for letter in "ir":
        session.key_tap(letter, settle=0)
    wait_for_card(session, blank)
    time.sleep(1.5)
    heard = session.run(["cat", "/tmp/typed.txt"], check=False).stdout
    assert (search_status(session)["query"], heard) == ("Fir", ""), (
        f"the field holds {search_status(session)['query']!r} and the focused client was sent {heard!r}"
    )


def test_typing_lists_what_the_daemon_found_and_the_card_grows(start):
    session, daemon = start()
    blank = session.settled().pixels.copy()
    session.key("Super_L")
    wait_for_card(session, blank)
    session.type("fi")
    session.wait_until(lambda: any(m["query"] == "fi" for m in daemon.of("query")), 10, "the query to reach the daemon")
    session.wait_until(
        lambda: (card_box(session, blank) or (0, 0, 0, 0))[3] - (card_box(session, blank) or (0, 0, 0, 0))[1] > 200,
        10,
        "the card to grow to its rows",
    )
    session.screenshot("query")
    x0, y0, x1, y1 = card_box(session, blank)
    assert y1 - y0 >= 300, "four rows, two headers and the field"


def test_arrows_move_the_selection_and_return_activates_it(start):
    session, daemon = start()
    blank = session.settled().pixels.copy()
    session.key("Super_L")
    wait_for_card(session, blank)
    session.type("fi")
    session.wait_until(lambda: daemon.of("query"), 10, "the query to reach the daemon")
    time.sleep(0.8)
    before = session.capture().pixels.copy()
    session.key("Down")
    time.sleep(0.4)
    after = session.capture().pixels.copy()
    assert changed_box(before, after) is not None, "the selection moved"
    session.key("Return")
    session.wait_until(lambda: daemon.of("activate"), 10, "the activation to reach the daemon")
    assert daemon.of("activate")[0]["resultId"] == "firefox", "the second row"
    wait_for_card(session, blank, present=False)


# How many times the effect is played, at most, to have a frame of it: the frames come from threads that each spend 100 ms or more
# over a capture, so one playing of 260 ms is seen by some of them or, on a busy machine, by none.
LAUNCH_ATTEMPTS = 12
# What differs from the desktop counts as the icon when it is at least this many px across, as a single stray pixel is not.
ICON_MIN = 20


def queries_for(daemon: Daemon, text: str) -> list[dict]:
    return [message for message in daemon.of("query") if message["query"] == text]


def launch_change(shot, blank: np.ndarray):
    """The box of what differs from `blank` below the bar in `shot`, or None when the desktop is as it was."""
    return changed_box(blank[BAR + 2 :], shot.pixels[BAR + 2 :])


def test_the_launch_effect_leaves_the_desktop_showing_around_its_icon(start, request):
    """`SearchLaunchEffect.qml` is the activated row's icon growing away over the desktop: a card as big as the icon's burst,
    with nothing behind the icon. Over a bright wallpaper no pixel of any frame of it is black.

    The icon lives 260 ms and a capture takes about as long, so the frames are taken by several threads from before the key to a
    second after the daemon heard the activation, and on the glass look an activation is repeated until a frame shows the icon: how
    many frames fall inside the effect depends on how busy the machine is, so the test asks for a frame of it, not for a number of
    frames. The card (65 ms of fade) is not what this checks. The flat look (the software renderer) is reduced motion, which draws
    the icon nowhere: there the burst's surface only has to leave the screen as black-free as it was."""
    session, daemon = start(wallpaper=True)
    glass = request.config.getoption("--renderer") != "software"
    blank = session.settled().pixels.copy()
    width, height = session.size[2], session.size[3]
    caught = looked = 0
    for attempt in range(1, LAUNCH_ATTEMPTS + 1):
        session.key("Super_L")
        wait_for_card(session, blank)
        asked = len(queries_for(daemon, "fi"))
        session.type("fi")
        session.wait_until(lambda: len(queries_for(daemon, "fi")) > asked, 10, "the query to reach the daemon")
        time.sleep(0.8)
        heard = len(daemon.of("activate"))

        def activate() -> None:
            session.key("Return")
            session.wait_until(lambda: len(daemon.of("activate")) > heard, 10, "the activation to reach the daemon")

        for shot in session.frames_around(activate, 1.0):
            box = launch_change(shot, blank)
            if box is not None and box[2] - box[0] >= CARD_WIDTH // 2:
                continue  # the card, before it closed
            looked += 1
            caught += box is not None and min(box[2] - box[0], box[3] - box[1]) >= ICON_MIN
            black = backdrop.black_pixels(shot, (0, BAR + 2, width, height))
            if black:
                Image.fromarray(shot.pixels).save(session.artefacts / "launch-effect-black.png")
            assert not black, (
                f"{len(black)} black pixels in a frame of the activation (attempt {attempt}): {black[:6]}, "
                f"what differs from the desktop: {box}"
            )
        wait_for_card(session, blank, present=False)
        if attempt >= 2 and (caught or (not glass and looked)):
            break
    if glass:
        assert caught, f"none of {looked} frames over {LAUNCH_ATTEMPTS} activations showed the icon growing away"
    assert looked, "frames were looked at while the effect plays"


def test_right_at_the_end_of_a_file_opens_its_preview_and_left_closes_it(start):
    session, daemon = start()
    blank = session.settled().pixels.copy()
    session.key("Super_L")
    wait_for_card(session, blank)
    session.type("fi")
    session.wait_until(lambda: daemon.of("query"), 10, "the query to reach the daemon")
    time.sleep(0.6)
    for _ in range(3):
        session.key("Down")
    time.sleep(0.4)
    narrow = card_box(session, blank)
    session.key("Right")
    session.wait_until(
        lambda: (card_box(session, blank) or narrow)[2] > narrow[2] + 100, 10, "the preview to appear beside the card"
    )
    session.screenshot("preview")
    session.key("Left")
    session.wait_until(lambda: (card_box(session, blank) or narrow)[2] <= narrow[2] + 4, 10, "the preview to go")


def test_escape_and_a_press_outside_close_the_card(start):
    session, _ = start()
    blank = session.settled().pixels.copy()
    session.key("Super_L")
    wait_for_card(session, blank)
    session.key("Escape")
    wait_for_card(session, blank, present=False)
    session.key("Super_L")
    wait_for_card(session, blank)
    session.click(100, 600)
    wait_for_card(session, blank, present=False)
    session.log_report().assert_clean()


def test_without_a_daemon_the_card_says_search_is_not_available(start):
    session, _ = start(daemon=False)
    blank = session.settled().pixels.copy()
    session.key("Super_L")
    wait_for_card(session, blank)
    session.type("fi")
    time.sleep(1.0)
    session.screenshot("offline")
    box = card_box(session, blank)
    assert box is not None and box[3] - box[1] > 100, "the message made room under the field"


def magenta(pixels: np.ndarray, box) -> int:
    """How many pixels of `box` are the thumbnailer's colour (255, 0, 255), nearly."""
    x0, y0, x1, y1 = box
    area = pixels[y0:y1, x0:x1, :3].astype(np.int16)
    return int(((area[..., 0] > 220) & (area[..., 1] < 40) & (area[..., 2] > 220)).sum())


def test_a_file_row_shows_the_picture_the_desktops_thumbnailer_makes(start):
    session, daemon = start()
    blank = session.settled().pixels.copy()
    session.key("Super_L")
    wait_for_card(session, blank)
    session.type("ph")
    session.wait_until(lambda: any(m["query"] == "ph" for m in daemon.of("query")), 10, "the query to reach the daemon")
    session.wait_until(lambda: (card_box(session, blank) or (0, 0, 0, 0))[3] > 0, 10, "the row")
    box = card_box(session, blank)
    # The thumbnailer made the picture and the card repainted with it in the row's 34 px icon slot.
    session.wait_until(lambda: magenta(session.capture().pixels, box) > 200, 15, "the thumbnail to be drawn in the row")
    session.screenshot("thumbnail")
    cache = session.root / "home" / ".cache" / "thumbnails" / "large"
    assert list(cache.glob("*.png")), "the picture went into the desktop's thumbnail cache for the next time"


def test_the_application_menu_opens_on_the_menu_key_and_escape_closes_it_alone(start):
    session, daemon = start()
    blank = session.settled().pixels.copy()
    session.key("Super_L")
    wait_for_card(session, blank)
    session.type("fi")
    session.wait_until(lambda: daemon.of("query"), 10, "the query to reach the daemon")
    time.sleep(0.8)
    card = steady_card_box(session, blank)
    plain = session.capture().pixels.copy()
    session.key("Menu")
    session.wait_until(lambda: menu_box(session, plain) is not None, 10, "the menu to be drawn")
    time.sleep(0.4)
    session.screenshot("application-menu")
    session.key("Escape")
    session.wait_until(lambda: menu_box(session, plain) is None, 10, "the menu to close")
    # The card is still there, as it was, a moment after the menu has gone: one that Escape closed too would never be again.
    session.wait_until(lambda: card_box(session, blank) == card, 10, "the card to be there as it was")
    # A right click on the second row opens the menu where the pointer is; "Open" starts the application.
    x0, y0, x1, y1 = card
    row = (x0 + 200, y0 + 6 + 52 + 4 + 24 + 50 + 2 + 25)
    session.move(row[0] + 4, row[1])
    session.move(row[0], row[1])
    # The pointer lights the row, so the menu is told from the screen as it is with the pointer there.
    lit = session.settled().pixels.copy()
    session.click(button="right")
    session.wait_until(lambda: menu_box(session, lit) is not None, 10, "the menu at the pointer")
    session.screenshot("application-menu-click")
    session.key("Down")
    session.key("Return")
    session.wait_until(lambda: daemon.of("activate"), 10, "the activation to reach the daemon")
    assert daemon.of("activate")[0]["resultId"] == "firefox", "Open starts the row the menu was opened on"


def test_a_menu_that_was_closed_is_not_there_when_the_card_opens_again(start):
    session, daemon = start()
    blank = session.settled().pixels.copy()
    session.key("Super_L")
    wait_for_card(session, blank)
    session.type("fi")
    session.wait_until(lambda: daemon.of("query"), 10, "the query to reach the daemon")
    steady_card_box(session, blank)
    plain = session.capture().pixels.copy()

    def menu_is_up() -> bool:
        return menu_box(session, plain) is not None

    session.key("Menu")
    session.wait_until(menu_is_up, 10, "the menu to be drawn")
    time.sleep(0.4)
    session.key("Escape")
    session.wait_until(lambda: not menu_is_up(), 10, "the menu to close")
    session.key("Escape")
    wait_for_card(session, blank, present=False)
    session.key("Super_L")
    wait_for_card(session, blank)
    session.type("fi")
    time.sleep(1.5)
    # A menu left up from before takes the first Escape and leaves the card; a card that opened with no menu closes with it. The
    # rows that arrive late make the card taller than it was, so the screen cannot tell a menu from them.
    session.key("Escape")
    wait_for_card(session, blank, present=False)
    session.log_report().assert_clean()


def test_a_database_previews_its_table_and_the_chooser_picks_another(start):
    session, daemon = start()
    blank = session.settled().pixels.copy()
    session.key("Super_L")
    wait_for_card(session, blank)
    session.type("da")
    session.wait_until(lambda: any(m["query"] == "da" for m in daemon.of("query")), 10, "the query to reach the daemon")
    time.sleep(0.6)
    narrow = card_box(session, blank)
    session.key("Right")
    session.wait_until(
        lambda: (card_box(session, blank) or narrow)[2] > narrow[2] + 100, 10, "the preview to appear beside the card"
    )
    time.sleep(0.8)
    session.screenshot("database")
    box = card_box(session, blank)
    pane_left = narrow[2] + 12
    chooser = (pane_left + 200, box[1] + 1 + 52 + 1 + 8 + 15)
    session.click(*chooser)
    time.sleep(0.8)
    session.screenshot("database-chooser")
    session.key("Down")
    session.key("Down")
    session.key("Return")
    log = session.root / "tmp" / "helper.log"
    session.wait_until(
        lambda: log.exists() and any(json.loads(line)[:1] == ["table"] for line in log.read_text().splitlines()),
        10,
        "the worker to be asked for the other table",
    )
    asked = [json.loads(line) for line in log.read_text().splitlines()]
    assert ["table", f"{session.home}/Documents/data.sqlite", "orders", "0"] in asked, asked
    time.sleep(0.8)
    session.screenshot("database-orders")


def test_a_mouses_horizontal_wheel_moves_a_wide_preview_table_sideways(start):
    session, daemon = start()
    blank = session.settled().pixels.copy()
    session.key("Super_L")
    wait_for_card(session, blank)
    session.type("wi")
    session.wait_until(lambda: any(m["query"] == "wi" for m in daemon.of("query")), 10, "the query to reach the daemon")
    time.sleep(0.6)
    narrow = card_box(session, blank)
    session.key("Right")
    session.wait_until(
        lambda: (card_box(session, blank) or narrow)[2] > narrow[2] + 100, 10, "the preview to appear beside the card"
    )
    time.sleep(0.8)
    box = card_box(session, blank)
    pane = (narrow[2] + 12, box[1], box[2], box[3])
    # The pointer is over the table: its 12 columns do not fit the pane, so the right ones are out of sight.
    session.move((pane[0] + pane[2]) // 2, pane[1] + 110)
    before = session.capture().pixels[pane[1] : pane[3], pane[0] : pane[2]].copy()
    session.hscroll(3)
    time.sleep(0.8)
    after = session.capture().pixels[pane[1] : pane[3], pane[0] : pane[2]].copy()
    session.screenshot("database-wide-scrolled")
    changed = (np.abs(before[..., :3].astype(np.int16) - after[..., :3].astype(np.int16)).max(axis=-1) > 6).mean()
    assert changed > 0.01, f"the table moved sideways under a horizontal wheel: {changed:.4f} of the pane changed"
    session.hscroll(-6)
    time.sleep(0.8)
    back = session.capture().pixels[pane[1] : pane[3], pane[0] : pane[2]].copy()
    assert (
        np.abs(before[..., :3].astype(np.int16) - back[..., :3].astype(np.int16)).max(axis=-1) > 6
    ).mean() < 0.005, "the wheel turned back puts the table at its origin"


def helpers(session: Session) -> list[int]:
    """The preview worker processes of the session (the stand-in script of `PREVIEW_HELPER`)."""
    found = []
    for pid in processes_in_namespace(session.namespaces["pid"]):
        try:
            arguments = Path(f"/proc/{pid}/cmdline").read_bytes().decode(errors="replace").split("\0")
        except OSError:
            continue
        # The script runs as `python3 /tmp/bin/preview-helper serve`; the sandbox's own command line names the script too.
        if arguments[-3:-1] == ["/tmp/bin/preview-helper", "serve"]:
            found.append(pid)
    return found


def test_a_reload_of_the_plugin_ends_its_preview_worker_and_the_new_generation_opens_the_card(start):
    """The plugin's threads and the process one of them owns end with its generation (design/shell.md, "Native plugins"): after a
    reload exactly one preview worker runs, and it is not the old one."""
    session, _ = start()
    blank = session.settled().pixels.copy()
    session.wait_until(lambda: len(helpers(session)) == 1, 30, "the preview worker to start")
    before = helpers(session)
    config = session.root / "home" / ".config" / "gnoblin" / "config.kdl"
    config.write_text(config.read_text().replace("search {", "search {\n    generation-marker 2", 1))
    session.gnoblinctl("config", "reload")
    session.wait_until(
        lambda: len(helpers(session)) == 1 and not set(helpers(session)) & set(before),
        60,
        "the old preview worker to end and a new one to start",
        interval=0.5,
    )
    session.wait_until(lambda: plugin_state(session, "search") == "running", 60, "the search plugin to run again")
    session.key("Super_L")
    wait_for_card(session, blank)
    assert "panicked" not in session.tail("gnoblin.log", 100000)
    session.log_report().assert_clean()
