"""The search plugin in a real Gnoblin session (design/surfaces/search.md).

Each test starts its own headless Gnoblin with the two halves of search (the native Super-tap plugin and the program plugin) and
a stand-in for `bingux-searchd` that speaks the real protocol on the socket the plugin looks for. Input is real: a virtual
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
from bxdesktop import Session
from bxdesktop.kdl import SessionConfig, program_plugin

pytestmark = pytest.mark.needs_gnoblin

CARD_WIDTH = 660
BAR = 32
DOCK = 104

PREVIEW_HELPER = r"""#!/usr/bin/env python3
import json, sys
print(json.dumps({"ready": True}), flush=True)
for line in sys.stdin:
    message = json.loads(line)
    if message.get("op") != "request":
        continue
    args = message["args"]
    if args[0] == "info":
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
    """A stand-in for `bingux-searchd`: `fi` finds three applications and a text file, `calc` an answer, anything else nothing."""

    def __init__(self, path: Path) -> None:
        path.parent.mkdir(parents=True, exist_ok=True)
        path.unlink(missing_ok=True)
        self.server = socket.socket(socket.AF_UNIX)
        self.server.bind(str(path))
        self.server.listen(4)
        self.heard: list[dict] = []
        self.stopping = False
        threading.Thread(target=self._accept, daemon=True).start()

    def _accept(self) -> None:
        while not self.stopping:
            try:
                connection, _ = self.server.accept()
            except OSError:
                return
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
def binaries(plugin_stack):
    program = plugin_stack.shell_binary("bingux-shell-search")
    keys = plugin_stack.shell_library("bingux_search_keys")
    if program is None or keys is None:
        pytest.skip(
            "search is not built: `cargo build --manifest-path shell/Cargo.toml -p bingux-shell-search` and"
            " `cargo build --manifest-path shell/native/search-keys/Cargo.toml` with one CARGO_TARGET_DIR, then BINGUX_SHELL_TARGET"
        )
    return program, keys


@pytest.fixture
def start(request, plugin_stack, artifact_root, binaries):
    sessions: list[tuple[Session, Daemon]] = []
    program, keys = binaries

    def start(env: dict[str, str] | None = None, name: str = "", daemon: bool = True) -> tuple[Session, Daemon | None]:
        config = SessionConfig(
            renderer=request.config.getoption("--renderer"),
            plugins=(
                program_plugin("search-keys", keys),
                program_plugin("search", program, bar_height=BAR, dock_clearance=DOCK),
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
        )
        stand_in = None
        session.start()
        script = session.root / "tmp" / "bin" / "preview-helper"
        script.parent.mkdir(parents=True, exist_ok=True)
        script.write_text(PREVIEW_HELPER)
        script.chmod(script.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
        if daemon:
            stand_in = Daemon(Path(session.runtime) / "bingux" / "search-v1.sock")
        sessions.append((session, stand_in))
        session.wait_until(lambda: plugin_state(session, "search") == "running", 30, "the search plugin to run")
        session.wait_until(lambda: plugin_state(session, "search-keys") == "running", 30, "the key plugin to run")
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


def wait_for_card(session: Session, blank: np.ndarray, present: bool = True, timeout: float = 10.0):
    """The card's box once it is on screen (or gone)."""
    box = None

    def seen() -> bool:
        nonlocal box
        box = card_box(session, blank)
        return (box is not None) == present

    session.wait_until(seen, timeout, "the card to appear" if present else "the card to go", interval=0.2)
    return box


def test_a_tap_of_super_opens_the_card_above_the_middle_and_a_second_closes_it(start):
    session, _ = start()
    blank = session.settled().pixels.copy()
    _, _, width, height = session.size
    session.key("Super_L")
    box = wait_for_card(session, blank)
    session.screenshot("empty")
    x0, y0, x1, y1 = box
    # The card is 660 wide and 64 tall with its 1 px strokes; the layer starts under the bar.
    assert abs((x1 - x0) - (CARD_WIDTH + 2)) <= 3, box
    assert abs((x0 + x1) / 2 - width / 2) <= 2, "centred"
    layer = height - BAR - DOCK
    top = BAR + max(16, min(layer * 0.38 - 34, layer - DOCK - 16 - 64))
    assert abs(y0 - top) <= 3, f"the card's top {y0} against {top}"
    assert abs((y1 - y0) - 66) <= 3, box
    session.key("Super_L")
    wait_for_card(session, blank, present=False)
    session.log_report().assert_clean()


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
