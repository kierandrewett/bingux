#!/usr/bin/env python3
"""Captures the search plugin in the states the QML reference set shows, for a side-by-side look (design/shell.md, "Testing").

    BINGUX_SHELL_TARGET=... GNOBLIN_PREFIX=... python3 parity-search.py OUT_DIR [--renderer gles|software] [--wallpaper PICTURE] [--scheme dark]

It starts a session with the two halves of search and a stand-in for `bingux-searchd` that answers with the records the reference
session's daemon gave for the same words (`parity-search-replies.json`, written from a run against the daemon itself), then writes the states the
reference calls `10-search-empty`, `10-search-query`, `11-search-calc`, `12-search-file-row`, `13-search-file-preview`,
`14-search-markdown-preview`, `15-search-app-menu` and `16-search-offline`.

The reference ran inside the whole QML shell, so its shots also hold the bar and the dock; this session holds the plugin alone, with
the `wallpaper` plugin showing PICTURE when one is given: the card's backdrop blur needs a picture behind it to be seen (a bare
session has only black).
"""

from __future__ import annotations

import argparse
import json
import socket
import stat
import threading
import time
from pathlib import Path

from bxdesktop import Session, Stack
from bxdesktop.kdl import Block, SessionConfig, native_plugin
from PIL import Image

BAR = 32
DOCK = 104

FILES = ("notes.txt", "plan.md")
NOTES = "Shopping list\nMilk\nEggs\nBread\n\nRemember to call the plumber.\n"
PLAN = "# Project plan\n\nThe plan has **three** steps.\n\n- research\n- build\n- ship\n"


REPLIES = Path(__file__).with_name("parity-search-replies.json")


def replies(home: str) -> dict[str, list[dict]]:
    """What the reference session's own `bingux-searchd` answered for each query (`{home}` is where its documents were)."""
    return json.loads(REPLIES.read_text().replace("{home}", home))


PREVIEW_HELPER = r"""#!/usr/bin/env python3
import json, os, sys
print(json.dumps({"ready": True}), flush=True)
for line in sys.stdin:
    message = json.loads(line)
    if message.get("op") != "request":
        continue
    path = message["args"][1] if len(message["args"]) > 1 else ""
    name = os.path.basename(path)
    if message["args"][0] == "info" and name == "notes.txt":
        data = {"kind": "text", "file": {"type": "Plain text", "sizeBytes": 55, "modified": 1700000000},
                "text": open(path).read(), "format": "plain", "truncated": False}
    elif message["args"][0] == "info" and name == "plan.md":
        data = {"kind": "text", "file": {"type": "Markdown", "sizeBytes": 70, "modified": 1700000000},
                "text": open(path).read(), "format": "markdown", "truncated": False,
                "renderedText": "<h1>Project plan</h1><p>The plan has <b>three</b> steps.</p><ul><li>research</li><li>build</li><li>ship</li></ul>"}
    else:
        data = {"error": "no pages"}
    print(json.dumps({"id": message["id"], "data": data}), flush=True)
"""


class Daemon:
    def __init__(self, path: Path, home: str) -> None:
        path.parent.mkdir(parents=True, exist_ok=True)
        path.unlink(missing_ok=True)
        self.answers = replies(home)
        self.server = socket.socket(socket.AF_UNIX)
        self.server.bind(str(path))
        self.server.listen(4)
        threading.Thread(target=self._accept, daemon=True).start()

    def _accept(self) -> None:
        while True:
            try:
                connection, _ = self.server.accept()
            except OSError:
                return
            threading.Thread(target=self._serve, args=(connection,), daemon=True).start()

    def _serve(self, connection: socket.socket) -> None:
        for line in connection.makefile("r"):
            message = json.loads(line)
            identifier = message.get("requestId", "x")
            if message["type"] == "query":
                reply = {
                    "protocolVersion": 1,
                    "type": "results",
                    "requestId": identifier,
                    "complete": True,
                    "elapsedUsec": 800,
                    "results": self.answers.get(message["query"], []),
                }
            elif message["type"] == "activate":
                reply = {"protocolVersion": 1, "type": "activated", "requestId": identifier}
            else:
                continue
            connection.sendall((json.dumps(reply) + "\n").encode())

    def stop(self) -> None:
        self.server.close()


def start(
    stack: Stack,
    out: Path,
    renderer: str,
    daemon: bool = True,
    wallpaper: Path | None = None,
    scheme: str | None = None,
) -> tuple[Session, Daemon | None]:
    library = stack.shell_plugin("bingux-shell-search")
    config = SessionConfig(
        renderer=renderer,
        plugins=(
            *((native_plugin("wallpaper", stack.shell_plugin("bingux-shell-wallpaper")),) if wallpaper else ()),
            native_plugin("search", library, bar_height=BAR, dock_clearance=DOCK),
        ),
        blocks=(Block("overview", switch=False),),
    )
    session = Session(
        stack,
        out / "session",
        name="search",
        desktop="plugins",
        config=config,
        services=(),
        env={"BINGUX_PREVIEW_HELPER": "/tmp/bin/preview-helper", **({"BINGUX_COLOR_SCHEME": scheme} if scheme else {})},
        home_files={
            "Documents/notes.txt": NOTES,
            "Documents/plan.md": PLAN,
            **({"Pictures/wallpaper.png": wallpaper.read_bytes()} if wallpaper else {}),
        },
    )
    session.start()
    if wallpaper:
        target = session.root / "home" / ".config" / "bingux" / "bingux.toml"
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(f'[desktop]\nwallpaper = "{session.home}/Pictures/wallpaper.png"\n')
    script = session.root / "tmp" / "bin" / "preview-helper"
    script.parent.mkdir(parents=True, exist_ok=True)
    script.write_text(PREVIEW_HELPER)
    script.chmod(script.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
    stand_in = Daemon(session.root / "run" / "bingux" / "search-v1.sock", session.home) if daemon else None
    session.wait_until(
        lambda: all(
            row["state"] == "running"
            for row in session._gnoblin_json("plugin", "list")
            if row["name"].startswith(("search", "wallpaper"))
        ),
        30,
        "the plugins",
    )
    # The reference session's output is 1920x1080 at scale 1.
    output = session._objects("output")[0]["id"]
    session.gnoblinctl("output", "call", str(output), "apply", "mode=1920x1080@60.000", "scale=1")
    session.relayout()
    time.sleep(5.0 if wallpaper else 1.0)
    return session, stand_in


def save(session: Session, directory: Path, name: str) -> None:
    directory.mkdir(parents=True, exist_ok=True)
    Image.fromarray(session.settled().pixels).save(directory / f"{name}.png")


def open_with(session: Session, text: str) -> None:
    session.key("Super_L")
    time.sleep(1.0)
    if text:
        session.type(text)
    time.sleep(1.5)


def close(session: Session) -> None:
    for _ in range(2):
        session.key("Escape")
        time.sleep(0.8)


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("out", type=Path)
    parser.add_argument("--renderer", default="gles", choices=("gles", "software"))
    parser.add_argument("--wallpaper", type=Path, default=None)
    parser.add_argument(
        "--scheme", default=None, help="BINGUX_COLOR_SCHEME to pin (default: none, so the session's own settings)"
    )
    args = parser.parse_args()
    stack = Stack.discover(desktop="plugins")
    directory = args.out
    session, daemon = start(stack, directory, args.renderer, wallpaper=args.wallpaper, scheme=args.scheme)
    try:
        open_with(session, "")
        save(session, directory, "10-search-empty")
        session.type("fi")
        time.sleep(1.5)
        save(session, directory, "10-search-query")
        session.key("Menu")
        time.sleep(1.0)
        save(session, directory, "15-search-app-menu")
        session.key("Escape")
        time.sleep(0.6)
        close(session)
        open_with(session, "2+2")
        save(session, directory, "11-search-calc")
        close(session)
        open_with(session, "notes")
        save(session, directory, "12-search-file-row")
        # The selection starts on the first application: two rows down it is on the file.
        for _ in range(2):
            session.key("Down")
            time.sleep(0.3)
        session.key("Right")
        time.sleep(2.5)
        save(session, directory, "13-search-file-preview")
        session.key("Left")
        time.sleep(1.0)
        close(session)
        open_with(session, "plan")
        for _ in range(3):
            session.key("Down")
            time.sleep(0.3)
        session.key("Right")
        time.sleep(2.5)
        save(session, directory, "14-search-markdown-preview")
        close(session)
    finally:
        if daemon is not None:
            daemon.stop()
        session.stop()
    # The same card with no daemon behind it.
    session, _ = start(
        stack, directory / "offline", args.renderer, daemon=False, wallpaper=args.wallpaper, scheme=args.scheme
    )
    try:
        open_with(session, "notes")
        save(session, directory, "16-search-offline")
    finally:
        session.stop()


if __name__ == "__main__":
    main()
