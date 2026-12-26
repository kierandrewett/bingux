"""The window tools in a real Gnoblin session (design/surfaces/window-tools.md): the window menu, the not-responding dialog, the
display labels, the move and resize hint and the first-login card.

Each test starts its own headless Gnoblin with only the `window-tools` plugin of the Bingux shell (as in the installed session, Gnoblin's bundled
`window-menu` and `alerts` are switched off, from `gnoblin/bingux.kdl`: two of each would answer one request) and, unless it is about the introduction, a
`bingux.toml` in the home, which makes the person an existing user for whom the first-login card never shows.

What each test checks is read from screenshots and from the compositor. A card is found as what came up over a screenshot taken
before it (`appear`), and its words are read with Tesseract from a crop of that card alone: Tesseract reads nothing from a whole
screen that is mostly one flat colour, however large the words on it are. Where a card is placed or sized, or has gone, the pixels
say it; where a word is wanted, the crop of the card says it.

Differences from the QML shell that remain, each with its reason:

* The card of the window menu has the shell's menu card (the rows 38 px, the fill the popover colour), as the other menus of the
  shell port have; the QML's own `TrayMenu` is the reference for it and `design/surfaces/menu.md` lists what differs.
* "Always on Visible Workspace" is not a row: the compositor has no sticky windows to set. Snap assist and pad help are not
  ported either (design/surfaces/window-tools.md, "What the Gnoblin SDK cannot do yet").
* The dialogs have no 12 px transparent margin round the card, which the QML's panel window had: the card is the surface.
* A display label fades in and out only under `--renderer gles`: the software renderer has no program effects, which the plugin
  takes (as the QML takes software rendering) for reduced motion.
"""

from __future__ import annotations

import contextlib
import json
import time
from dataclasses import dataclass, field

import numpy as np
import pytest
from bxdesktop import Session
from bxdesktop.imaging import Box, Screenshot, Word, centre, ocr_available
from bxdesktop.kdl import Block, SessionConfig, native_plugin, shipped_plugin
from PIL import Image

pytestmark = [
    pytest.mark.needs_gnoblin,
    pytest.mark.skipif(
        not ocr_available(), reason="tesseract is not installed: the cards' words are read from the screen"
    ),
]

EXISTING_USER = {".config/bingux/bingux.toml": "[desktop]\n"}

# The menu's card is 6 rows of 38 px, 2 separators of 9 and the gaps and padding between them, 220 px wide, when no label is
# wider than 156 px (design/surfaces/menu.md, "Window menu").
MENU_SIZE = (220, 276)
# The room the bar keeps clear at the top of an output: a card never starts above it (`ShellPopup.qml`).
BAR = 40
# The room between the corner of an output and the move and resize hint (`HINT_AT` in the plugin).
HINT_AT = 20
# The dialog's card is 420 px wide (`NotRespondingDialog.qml`).
DIALOG_WIDTH = 420


@pytest.fixture
def binary(plugin_stack):
    program = plugin_stack.shell_plugin("bingux-shell-window-tools")
    if program is None:
        pytest.skip(
            "bingux-shell-window-tools is not built: `cargo build --manifest-path shell/Cargo.toml -p bingux-shell-window-tools`"
            " and set BINGUX_SHELL_TARGET"
        )
    return program


@pytest.fixture
def start(request, plugin_stack, artifact_root, binary):
    """A function that starts a session with the window tools; every session it made is stopped afterwards."""
    sessions: list[Session] = []

    def start(
        files: dict[str, bytes | str] | None = None, env: dict[str, str] | None = None, workspaces: bool = False
    ) -> Session:
        frames = plugin_stack.shell_plugin("bingux-shell-window-frames")
        if frames is None:
            pytest.skip(
                "bingux-shell-window-frames is not built: `cargo build --manifest-path shell/Cargo.toml -p bingux-shell-window-frames`"
            )
        config = SessionConfig(
            renderer=request.config.getoption("--renderer"),
            plugins=(
                # These tests right-click the title bar of a window and read the menu that comes up: the title bar the person gets is
                # the one `bingux-window-frames` draws, started with the block `gnoblin/bingux.kdl` gives it.
                shipped_plugin("bingux-window-frames", frames),
                Block("window-management", (("check-alive-timeout", 1500),)),
                *((workspace_block(),) if workspaces else ()),
                native_plugin("window-tools", binary),
            ),
        )
        label = f"window-tools-{request.node.name}"
        session = Session(
            plugin_stack,
            artifact_root / label,
            name=label,
            gpu=request.config.getoption("--gpu"),
            desktop="plugins",
            config=config,
            services=(),
            env=env or {},
            home_files=EXISTING_USER if files is None else files,
        )
        sessions.append(session)
        session.start()
        # The frames plugin frames the windows that map after it runs: a terminal opened before it is up has no title bar to click.
        for name in ("bingux-window-frames", "window-tools"):
            session.wait_until(
                lambda name=name: plugin_state(session, name) == "running", 30, f"the {name} plugin to run"
            )
        if workspaces:
            session.wait_until(
                lambda: len(session._gnoblin_json("workspace", "list").get("objects", [])) >= 3, 20, "three workspaces"
            )
        return session

    yield start
    for session in sessions:
        session.stop()
        assert not session.leftover, f"processes left in the session's PID namespace: {session.leftover}"


def workspace_block() -> Block:
    """Gnoblin's bundled workspace switcher with three workspaces: `Super+1` to `Super+3` show them."""
    return Block(
        "workspace-switcher",
        children=(
            Block('workspace "one"', (("name", "Main"),)),
            Block('workspace "two"', (("name", "Mail"),)),
            Block('workspace "three"', (("name", "Chat"),)),
        ),
    )


def plugin_state(session: Session, name: str = "window-tools") -> str | None:
    rows = session._gnoblin_json("plugin", "list")
    return next((row for row in rows if row["name"] == name), {}).get("state")


def call(session: Session, name: str, *args: str) -> str:
    """What the plugin's export answers (the JSON text it returns)."""
    answer = session.gnoblinctl("--json", "plugin", "call", name, *args).strip()
    try:
        value = json.loads(answer)
    except ValueError:
        return answer
    if isinstance(value, dict):
        for inner in value.values():
            if isinstance(inner, str):
                return inner
    return value if isinstance(value, str) else answer


def open_terminal(session: Session, name: str = "files"):
    client = session.launch(["foot", "-T", name, "-a", name, "-W", "50x14", "sleep", "600"], title=name)
    session.wait_until(
        lambda: next((w for w in session.windows() if w["id"] == client.window["id"] and w.get("focused")), None),
        10,
        f"{name} to take focus",
    )
    # The title bar is `bingux-window-frames`'s: the window has none until the plugin has made its frame and its bar's root has been
    # laid out, which waits for the plugin's fonts on a busy machine. Clicking where it will be would press on the terminal, or on
    # the desktop above it.
    session.wait_until(lambda: framed(session, client), 60, f"the frame of {name}")
    time.sleep(0.5)
    return client


def framed(session: Session, client) -> bool:
    """Whether `bingux-window-frames` holds a frame for the window and has put its bar above the window's content. Its
    `window-frames::status` lists a frame as soon as it is made, but the bar of a root that was made while the plugin's fonts were
    still loading has no height until the root has been laid out, and its node is placed when it has."""
    frames = json.loads(call(session, "window-frames::status")).get("frames", [])
    frame = next((frame for frame in frames if frame["app_id"] == client.window["app_id"]), None)
    if frame is None or not frame["bar"]:
        return False
    chrome, bar = frame["chrome"], frame["bar"]
    return chrome > 0 and bar["y"] == -chrome and bar["height"] == chrome


def window_now(session: Session, client) -> dict:
    return next(window for window in session.windows() if window["id"] == client.window["id"])


def titlebar(session: Session, client) -> tuple[int, int]:
    """A point on the window's title bar, away from its buttons."""
    window = window_now(session, client)
    top = int(window["y"])
    return int(window["x"] + window["width"] / 3), (top - 14 if top >= 28 else top + 14)


def screen(session: Session) -> Box:
    return 0, 0, session.size[2], session.size[3]


def below_titlebar(session: Session, client) -> Box:
    """The screen under the window's title bar. The title bar repaints by itself when the window loses the keyboard to a card, or
    stops answering, which is not the card."""
    window = window_now(session, client)
    width, height = session.size[2], session.size[3]
    return 0, int(window["y"]), width, height


def middle(session: Session, width: int = 560, height: int = 320) -> Box:
    """A box in the middle of the output, where the cards that are centred come up and nothing else changes."""
    out_width, out_height = session.size[2], session.size[3]
    return (out_width - width) // 2, (out_height - height) // 2, (out_width + width) // 2, (out_height + height) // 2


def blank(session: Session) -> Screenshot:
    """What an output with nothing on it shows: the desktop is flat black, so a card that comes up over it is all that differs."""
    width, height = session.size[2], session.size[3]
    return Screenshot(path=session.artefacts, pixels=np.zeros((height, width, 3), dtype=np.uint8))


def grown(box: Box, shot: Screenshot, by: int = 6) -> Box:
    width, height = shot.size
    left, top, right, bottom = box
    return max(left - by, 0), max(top - by, 0), min(right + by, width), min(bottom + by, height)


def squash(text: str) -> str:
    """The letters, digits and signs of `text`: spacing, quotes and full stops are what Tesseract reads least alike."""
    return "".join(ch for ch in text.lower() if ch.isalnum() or ch in "+-")


def read_label(shot: Screenshot, box: Box) -> str:
    """The words on a filled button: its inside is stretched to black text on white, which is how Tesseract reads dark text on an
    accent fill, and read as one line."""
    left, top, right, bottom = box
    grey = shot.pixels[top + 4 : bottom - 4, left + 6 : right - 6].astype(float) @ np.array([0.299, 0.587, 0.114])
    low, high = np.percentile(grey, 2), np.percentile(grey, 98)
    stretched = np.clip((grey - low) / max(high - low, 1.0) * 255, 0, 255)
    levels, counts = np.unique(stretched.astype(int), return_counts=True)
    if levels[counts.argmax()] < 128:
        stretched = 255 - stretched
    line = Screenshot(path=shot.path, pixels=np.stack([stretched] * 3, axis=2).astype(np.uint8))
    return " ".join(word.text for word in line.words(None, scale=3, psm=7))


@dataclass
class Card:
    """A card that came up over the screenshot `before`: where it is, and the words read from a crop of it alone."""

    shot: Screenshot
    box: Box
    before: Screenshot
    region: Box
    # Tesseract's page segmentation mode for the card's words: 11 finds scattered words, 6 reads a block of lines, which is how a
    # card of two short lines in light grey on dark grey reads best.
    psm: int = 11
    # How far round the card the crop that is read reaches: a margin of the flat screen round a mid-grey card hides its words from Tesseract.
    pad: int = 6
    _words: list[Word] | None = field(default=None, repr=False)

    @property
    def words(self) -> list[Word]:
        if self._words is None:
            self._words = self.shot.words(grown(self.box, self.shot, self.pad), scale=4, psm=self.psm)
        return self._words

    @property
    def size(self) -> tuple[int, int]:
        return self.box[2] - self.box[0], self.box[3] - self.box[1]

    def reads(self) -> str:
        return " ".join(word.text for word in self.words)

    def has(self, phrase: str) -> bool:
        return squash(phrase) in squash(self.reads())

    def find(self, phrase: str, last: bool = False) -> Box:
        """The box of the first (or last) run of words that spells `phrase`. The last one is a button whose name the text above
        it also uses."""
        wanted = [squash(part) for part in phrase.split()]
        runs = [
            self.words[start : start + len(wanted)]
            for start in range(len(self.words) - len(wanted) + 1)
            if [squash(word.text) for word in self.words[start : start + len(wanted)]] == wanted
        ]
        assert runs, f"{phrase!r} is not on the card: {self.reads()!r}"
        run = runs[-1] if last else runs[0]
        return (
            min(word.box[0] for word in run),
            min(word.box[1] for word in run),
            max(word.box[2] for word in run),
            max(word.box[3] for word in run),
        )

    def click(self, session: Session, phrase: str, last: bool = False, **kwargs) -> None:
        session.click(*centre(self.find(phrase, last)), **kwargs)

    def gone(self, session: Session, strict: bool = True) -> bool:
        """Whether the card is no longer drawn. Strict: the screen is as it was before the card, in the region it came up in.
        Not strict (the screen moved on under it): the light pixels of the card's words are no longer there. The card's edge cannot
        say it: a translucent card (the glass of a GPU renderer) is hardly different from the window it was over."""
        shot = session.capture()
        if strict:
            return shot.changed_box(self.before, self.region) is None
        return self.light(shot) < self.light(self.shot) / 4

    def light(self, shot: Screenshot) -> int:
        """How many pixels in the boxes of the card's words are light: the text's own, on a dark card and a dark screen."""
        total = 0
        for word in self.words:
            left, top, right, bottom = word.box
            total += int((shot.pixels[top:bottom, left:right, :3].max(axis=2) > 120).sum())
        return total

    def buttons(self) -> list[Box]:
        """The boxes of the buttons along the card's bottom edge, left to right: each a fill that differs from the card's own. The
        band ends 12 px over the card's edge, the padding under a button, so the rounded corners and the outline are not in it."""
        left, _, right, bottom = self.box
        band = self.shot.pixels[bottom - 50 : bottom - 12, left + 6 : right - 6].astype(int)
        fill = np.median(band.reshape(-1, 3), axis=0)
        marked = np.abs(band - fill).max(axis=2) > 10
        columns = np.nonzero(marked.any(axis=0))[0]
        if not len(columns):
            return []
        boxes = []
        for group in np.split(columns, np.nonzero(np.diff(columns) > 4)[0] + 1):
            rows = np.nonzero(marked[:, group[0] : group[-1] + 1].any(axis=1))[0]
            boxes.append(
                (
                    left + 6 + int(group[0]),
                    bottom - 50 + int(rows[0]),
                    left + 6 + int(group[-1]) + 1,
                    bottom - 50 + int(rows[-1]) + 1,
                )
            )
        return boxes

    def button_labels(self) -> list[str]:
        """What each button reads, left to right."""
        return [read_label(self.shot, box) for box in self.buttons()]

    def click_button(self, session: Session, label: str, **kwargs) -> None:
        boxes, labels = self.buttons(), [squash(text) for text in self.button_labels()]
        assert labels.count(squash(label)) == 1, f"one button reads {label!r}: {self.button_labels()}"
        session.click(*centre(boxes[labels.index(squash(label))]), **kwargs)


def appear(
    session: Session,
    before: Screenshot,
    wanted: list[str],
    region: Box | None = None,
    timeout: float = 20.0,
    psm: int = 11,
) -> Card:
    """The card that has come up over `before`, once it holds still and every phrase of `wanted` is read on it.

    It is what differs from `before` in `region` (the part of the screen where the card can be, when something else repaints by
    itself). A card that is still opening or fading in moves or changes between two looks, so it is read only on the second look
    at the same box. On a timeout the screen is kept, with what was read from the crop of the card."""
    region = region or screen(session)
    seen: list[Box | None] = [None]

    def ready() -> Card | None:
        shot = session.capture()
        box = shot.changed_box(before, region)
        previous, seen[0] = seen[0], box
        if box is None or box != previous:
            return None
        card = Card(shot, box, before, region, psm)
        return card if all(card.has(phrase) for phrase in wanted) else None

    try:
        return session.wait_until(ready, timeout, f"{wanted} to be on a card", interval=0.4)
    except TimeoutError as error:
        shot = session.screenshot("never-read")
        box = shot.changed_box(before, region)
        read = Card(shot, box, before, region, psm).reads() if box else "no card at all"
        raise AssertionError(f"{error}; the card at {box} read {read!r}") from error


def open_menu(session: Session, client, wanted: tuple[str, ...] = ("Maximize", "Close")) -> Card:
    """Right-click the title bar and read the menu that comes up."""
    before = session.settled()
    x, y = titlebar(session, client)
    session.click(x, y, button="right", settle=0.6)
    return appear(session, before, list(wanted), below_titlebar(session, client))


# ---- the window menu ------------------------------------------------------------------------------------------------------------


def test_a_right_click_on_the_title_bar_opens_the_window_menu_with_its_rows(start):
    session = start()
    client = open_terminal(session)
    x, y = titlebar(session, client)
    menu = open_menu(session, client)
    session.screenshot("window-menu")
    for row in ("Hide", "Maximize", "Move", "Resize", "Always on Top", "Close"):
        assert menu.has(row), f"the menu has a {row} row: {menu.reads()!r}"
    assert not menu.has("Restore"), "a window that is neither maximised nor hidden has no Restore row"
    assert not menu.has("Monitor"), "one output has no monitor rows"
    # The card is 1 px from the point of the request, and the title bar at the top of the output is under the bar's room, so the
    # card is slid down to it.
    left, top, _, _ = menu.box
    assert abs(left - (x + 1)) <= 2 and abs(top - BAR) <= 2, (
        f"the card is at the click ({x}, {y}), under the bar's room: {menu.box}"
    )
    width, height = menu.size
    assert abs(width - MENU_SIZE[0]) <= 3 and abs(height - MENU_SIZE[1]) <= 3, (
        f"a card of six rows and two rules: {menu.size}"
    )
    centres = [centre(menu.find(row))[1] for row in ("Hide", "Maximize", "Move", "Resize")]
    pitch = {b - a for a, b in zip(centres, centres[1:])}
    assert max(pitch) - min(pitch) <= 3 and abs(min(pitch) - 40) <= 3, f"rows 38 px high, 2 px apart: {centres}"


def test_escape_and_a_press_outside_close_the_menu(start):
    session = start()
    client = open_terminal(session)
    menu = open_menu(session, client)
    session.key_tap("Escape", settle=0.8)
    session.wait_until(lambda: menu.gone(session), 10, "Escape to close the menu")
    menu = open_menu(session, client)
    session.click(session.size[2] - 100, session.size[3] - 100, settle=0.8)
    session.wait_until(lambda: menu.gone(session), 10, "a press outside to close the menu")
    assert window_now(session, client), "the window is still there"


def test_maximize_makes_the_window_fill_the_output_and_the_menu_then_offers_restore(start):
    session = start()
    client = open_terminal(session)
    open_menu(session, client).click(session, "Maximize", settle=0.8)
    # The window list does not carry a maximised or minimised flag: a maximised window is as wide as the output.
    session.wait_until(
        lambda: window_now(session, client)["width"] >= session.size[2] - 4, 10, "the window to fill the output"
    )
    width = window_now(session, client)["width"]
    assert width >= session.size[2] - 4, f"the window is as wide as the output: {width}"
    menu = open_menu(session, client, ("Restore", "Close"))
    assert not menu.has("Resize") and not menu.has("Maximize"), "Restore replaces Maximize, and Resize goes"
    session.screenshot("window-menu-maximised")
    menu.click(session, "Restore", settle=0.8)
    session.wait_until(
        lambda: window_now(session, client)["width"] < session.size[2] - 4, 10, "the window to be restored"
    )


def test_hide_minimises_the_window(start):
    session = start()
    client = open_terminal(session)
    open_menu(session, client).click(session, "Hide", settle=0.8)
    # A hidden window is no longer drawn: the output, which holds nothing else, is flat black.
    session.wait_until(lambda: session.capture().is_blank(), 10, "the window to be hidden")


def test_close_closes_the_window(start):
    session = start()
    client = open_terminal(session)
    open_menu(session, client).click(session, "Close", settle=0.8)
    session.wait_until(lambda: not session.windows(), 15, "the window to close")


def test_always_on_top_is_ticked_once_chosen(start):
    session = start()
    client = open_terminal(session)
    first = open_menu(session, client)
    row = first.find("Always on Top")
    # The tick is a glyph after the label, on a row that is on: the room after the label is empty until the row is chosen.
    tick = (row[2] + 4, row[1] - 2, first.box[2] - 8, row[3] + 2)
    assert first.shot.is_blank(tick), "no tick on a row that is off"
    first.click(session, "Always on Top", settle=0.8)
    session.wait_until(lambda: first.gone(session), 10, "the menu to close")
    second = open_menu(session, client)
    session.screenshot("window-menu-above")
    assert second.find("Always on Top")[1] == row[1], "the row is where it was"
    assert not second.shot.is_blank(tick), "a tick follows the label of a row that is on"


def test_alt_space_opens_the_menu_of_the_focused_window(start):
    session = start()
    client = open_terminal(session)
    before = session.settled()
    session.key("Alt_L", "space")
    menu = appear(session, before, ["Maximize", "Close"], below_titlebar(session, client))
    session.screenshot("window-menu-keys")
    # The card is 1 px from the window's top left corner, kept inside the room the bar and the output's sides keep clear.
    window = window_now(session, client)
    left, top, _, _ = menu.box
    wanted = (max(window["x"] + 1, 8), max(window["y"] + 1, BAR))
    assert abs(left - wanted[0]) <= 2 and abs(top - wanted[1]) <= 2, f"the card is at {wanted}: {menu.box} for {window}"


def test_a_request_over_the_export_opens_the_menu_of_the_named_window_at_the_point(start):
    session = start()
    client = open_terminal(session)
    window = window_now(session, client)
    point = (window["x"] + 120, window["y"] + 90)
    before = session.settled()
    # The compositor's own id of the window (its node), which the frames plugin reports: not the id `gnoblinctl window list` prints.
    frames = json.loads(call(session, "window-frames::status"))["frames"]
    identifier = next(str(frame["window"]) for frame in frames if frame["app_id"] == "files")
    payload = json.dumps({"menu_type": "wm", "window_id": identifier, "x": point[0], "y": point[1]})
    answer = json.loads(call(session, "window-tools::menu", payload))
    assert answer == {"ok": True}, (answer, identifier, frames)
    menu = appear(session, before, ["Maximize", "Close"], below_titlebar(session, client))
    session.screenshot("window-menu-request")
    left, top, _, _ = menu.box
    assert abs(left - (point[0] + 1)) <= 2 and abs(top - (point[1] + 1)) <= 2, f"the card is at {point}: {menu.box}"
    session.key("Escape")
    refused = json.loads(
        call(session, "window-tools::menu", json.dumps({"menu_type": "wm", "window_id": "999999", "x": 5, "y": 5}))
    )
    assert refused == {"ok": False, "error": "The requested window no longer exists"}


# ---- the move and resize hint ----------------------------------------------------------------------------------------------------


def test_move_shows_a_hint_until_the_keys_end_it(start):
    session = start()
    client = open_terminal(session)
    before = window_now(session, client)
    menu = open_menu(session, client)
    menu.click(session, "Move", settle=1.0)
    hint = appear(session, menu.before, ["Move", "Return"], hint_region(session))
    session.screenshot("move-hint")
    assert abs(hint.box[0] - HINT_AT) <= 2, f"the hint is {HINT_AT} px from the output's left edge: {hint.box}"
    session.key("Right", settle=0.4)
    session.wait_until(lambda: window_now(session, client)["x"] > before["x"], 10, "an arrow key to move the window")
    session.key("Return", settle=0.8)
    session.screenshot("move-ended")
    session.wait_until(lambda: hint.gone(session, strict=False), 10, "the hint to go with the mode")
    assert window_now(session, client)["x"] > before["x"], "Return kept the window where the arrow key moved it"


def test_alt_f8_resizes_with_its_hint_and_escape_puts_the_window_back(start):
    session = start()
    client = open_terminal(session)
    before = window_now(session, client)
    baseline = session.settled()
    session.key("Alt_L", "F8")
    hint = appear(session, baseline, ["Resize", "Escape"], hint_region(session))
    session.screenshot("resize-hint")
    assert abs(hint.box[0] - HINT_AT) <= 2, f"the hint is {HINT_AT} px from the output's left edge: {hint.box}"
    session.key("Right", settle=0.4)
    session.wait_until(
        lambda: window_now(session, client)["width"] != before["width"], 10, "an arrow key to resize the window"
    )
    session.key("Escape", settle=0.8)
    session.screenshot("resize-ended")
    session.wait_until(lambda: hint.gone(session, strict=False), 10, "the hint to go")
    session.wait_until(
        lambda: window_now(session, client)["width"] == before["width"], 10, "Escape to put the size back"
    )


def hint_region(session: Session) -> Box:
    """Where the hint comes up: under the title bar's 28 px, left of the output's middle."""
    return 0, 28, session.size[2] // 2, session.size[3] // 2


# ---- not responding -------------------------------------------------------------------------------------------------------------


@contextlib.contextmanager
def stuck(session: Session, client):
    """The program of `client` stops answering for the length of the block, and is woken at its end whatever happens in it."""
    pid = window_now(session, client).get("pid")
    session.run(["kill", "-STOP", str(pid)])
    try:
        yield
    finally:
        session.run(["kill", "-CONT", str(pid)], check=False)


def ring_share(shot: Screenshot, box: Box) -> float:
    """The share of the accent blue along the straight parts of the outer 2 px of the button at `box`: a focus ring is that
    all the way round, and a button without one has none of it (the corners are round, so they are left out)."""
    left, top, right, bottom = box
    pixels = shot.pixels[top:bottom, left:right, :3].astype(int)
    height, width = pixels.shape[:2]
    blue = (pixels[..., 2] - pixels[..., 0] > 80) & (pixels[..., 2] > 150)
    parts = [
        blue[:2, width // 4 : width * 3 // 4],
        blue[-2:, width // 4 : width * 3 // 4],
        blue[height // 4 : height * 3 // 4, :2],
        blue[height // 4 : height * 3 // 4, -2:],
    ]
    return float(np.mean(np.concatenate([part.ravel() for part in parts])))


def dialog(session: Session, before: Screenshot, wanted: list[str]) -> Card:
    """The not-responding dialog: a card in the middle of the output, 420 px wide."""
    card = appear(session, before, wanted, middle(session), timeout=40)
    width = card.size[0]
    assert abs(width - DIALOG_WIDTH) <= 3, f"the dialog is {DIALOG_WIDTH} px wide: {card.box}"
    middle_x = (card.box[0] + card.box[2]) / 2
    assert abs(middle_x - session.size[2] / 2) <= 2, f"the dialog is in the middle of the output: {card.box}"
    return card


def test_a_window_that_stops_answering_gets_a_dialog_and_wait_keeps_it_away(start):
    session = start()
    client = open_terminal(session, "stuck")
    before = session.settled()
    with stuck(session, client):
        card = dialog(session, before, ["stuck", "not responding", "You can wait for it to respond"])
        session.screenshot("not-responding")
        assert card.button_labels() == ["Wait", "Force Quit"], "the dialog has the two buttons, the way out first"
        wait, force = card.buttons()
        assert ring_share(card.shot, wait) > 0.8, "Wait, the default button, has its accent ring on the first frame"
        assert ring_share(card.shot, force) < 0.1, "and Force Quit has none"
        time.sleep(0.7)  # a press on its way when the dialog opened must not take it
        card.click_button(session, "Wait", settle=1.0)
        session.wait_until(lambda: card.gone(session), 10, "Wait to close the dialog")
        time.sleep(3.0)
        assert session.capture().changed_box(before, card.region) is None, (
            "it does not come back while the window stays stuck"
        )


def test_force_quit_ends_the_program_and_the_dialog_goes(start):
    session = start()
    client = open_terminal(session, "stuck")
    before = session.settled()
    with stuck(session, client):
        card = dialog(session, before, ["not responding"])
        time.sleep(0.7)  # a press on its way when the dialog opened must not take it
        card.click_button(session, "Force Quit", settle=1.0)
        session.wait_until(lambda: not session.windows(), 15, "the window to go with its program")
        session.wait_until(lambda: card.gone(session), 10, "the dialog to go")


def test_escape_in_the_dialog_waits_and_a_window_that_answers_again_closes_it(start):
    session = start()
    client = open_terminal(session, "stuck")
    before = session.settled()
    with stuck(session, client):
        card = dialog(session, before, ["not responding"])
        session.key_tap("Escape", settle=1.0)
        session.wait_until(lambda: card.gone(session), 10, "Escape to wait")
    session.wait_until(lambda: not window_now(session, client).get("unresponsive"), 15, "the window to answer again")


# ---- the display labels --------------------------------------------------------------------------------------------------------


def connector(session: Session) -> str:
    return session._objects("output")[0].get("connector") or session._objects("output")[0].get("name")


def ink(card: Card) -> list[Box]:
    """The lines of light marks on the card (its words and the digit), as boxes from the top: rows of the card's inside that hold a
    pixel unlike the card's own colour, joined where less than 4 rows apart."""
    left, top, right, bottom = card.box
    inside = card.shot.pixels[top + 8 : bottom - 8, left + 8 : right - 8].astype(int)
    fill = np.median(inside.reshape(-1, 3), axis=0)
    marked = np.abs(inside - fill).max(axis=2) > 90
    lines: list[list[int]] = []
    for row in range(marked.shape[0]):
        if marked[row].any():
            if lines and row - lines[-1][1] <= 4:
                lines[-1][1] = row
            else:
                lines.append([row, row])
    boxes = []
    for first, last in lines:
        columns = marked[first : last + 1].any(axis=0).nonzero()[0]
        boxes.append((left + 8 + int(columns[0]), top + 8 + first, left + 8 + int(columns[-1]) + 1, top + 8 + last + 1))
    return boxes


def test_a_label_names_the_output_and_goes_when_hidden(start):
    session = start()
    name = connector(session)
    before = blank(session)
    answer = json.loads(call(session, "window-tools::identify", json.dumps([name])))
    assert answer == {"ok": True, "labelled": [name]}, answer
    card = appear(session, before, [name], middle(session, 400, 300), timeout=20)
    session.screenshot("identify")
    middle_x, middle_y = (card.box[0] + card.box[2]) / 2, (card.box[1] + card.box[3]) / 2
    assert abs(middle_x - session.size[2] / 2) <= 2 and abs(middle_y - session.size[3] / 2) <= 2, (
        f"the label is in the middle of the output: {card.box}"
    )
    # The number is the tall mark above the connector's name: read as a line of its own, from a crop of it alone.
    marks = ink(card)
    assert len(marks) == 2, f"a number over a name: {marks}"
    number = grown(marks[0], card.shot, 10)
    assert marks[0][3] - marks[0][1] >= 40, f"the number is large: {marks[0]}"
    assert [word.text for word in card.shot.words(number, scale=1, psm=7)] == ["1"], (
        "the number is the output's number, 1"
    )
    hidden = json.loads(call(session, "window-tools::identify-hide"))
    assert hidden.get("ok") is True, hidden
    session.wait_until(lambda: card.gone(session), 10, "the label to go")


def test_a_request_that_is_not_valid_is_refused_and_a_name_that_is_not_an_output_labels_nothing(start):
    session = start()
    refused = json.loads(call(session, "window-tools::identify", "[]"))
    assert refused["ok"] is False and "1 to 16" in refused["error"], refused
    absent = json.loads(call(session, "window-tools::identify", json.dumps(["Nowhere-9"])))
    assert absent == {"ok": True, "labelled": []}, absent
    time.sleep(1.0)
    assert session.capture().is_blank(), "no label for a connector that is not there"


def test_a_label_goes_by_itself_after_five_seconds(start):
    session = start()
    name = connector(session)
    before = blank(session)
    # The hold starts when the plugin handles the request, so it is measured from before the request: a busy machine only
    # delays when the test first sees the label, never when the label goes.
    asked = time.monotonic()
    call(session, "window-tools::identify", json.dumps([name]))
    card = appear(session, before, [name], middle(session, 400, 300), timeout=20)
    session.wait_until(lambda: card.gone(session), 15, "the label to go on its own")
    assert time.monotonic() - asked >= 5.0, "it stays the 5 s the QML holds it (IdentifyState.qml holdDuration)"


# ---- the workspace change label ------------------------------------------------------------------------------------------------

# The card is 360 px wide (`Theme.osdWidth`) and stands 16 px over the dock's top edge and its padding (96 + 8 with the default dock,
# and with no dock in these sessions): its bottom edge is 120 px up (`WorkspaceChangeSurface.qml`, `shell.qml:355`).
CHANGE_WIDTH = 360
CHANGE_BOTTOM = 120


def change_region(session: Session) -> Box:
    """Where the label can be: the bottom third of the output, clear of nothing else (no dock runs in these sessions)."""
    width, height = session.size[2], session.size[3]
    return 0, height * 2 // 3, width, height


def switch_to(session: Session, number: int) -> tuple[float, float]:
    """Shows workspace `number` as a person does, and says when the key was sent and when `session.key` came back with it
    delivered: a label cannot be up before the first, and the second says how long the harness itself took to send it."""
    sent = time.monotonic()
    session.key("Super_L", str(number), settle=0.0)
    return sent, time.monotonic()


@dataclass
class Frame:
    """One capture of the output while the label may be up: when it was started and when it came back (the screen is read at some
    moment between the two), and the box of what differs from the screen before."""

    started: float
    at: float
    shot: Screenshot
    box: Box | None


def watch(
    session: Session, before: Screenshot, until: float | None = None, timeout: float = 12.0, region: Box | None = None
) -> list[Frame]:
    """Captures the output back to back, with nothing else between the captures: the label is up for 1.2 s and a capture takes
    about 0.1 s, while reading a card's words takes longer than the label stays. Stops once a card has been seen and is gone, or at
    `until` (a `time.monotonic()` value), whichever is first.

    A capture takes longer on a busy machine, so the timing assertions below claim only what a frame proves. A frame without the
    label that was started `n` s after the key looked at the screen no sooner than `n` s after it: the label was not up by then.
    A frame that found the label gone and came back `n` s after the key looked at the screen no later than `n` s after it: the
    label was gone by then. A slow capture makes a test less sharp, never wrong."""
    region = region or change_region(session)
    frames: list[Frame] = []
    seen = False
    end = time.monotonic() + timeout
    while time.monotonic() < end and (until is None or time.monotonic() < until):
        started = time.monotonic()
        shot = session.capture()
        box = shot.changed_box(before, region)
        frames.append(Frame(started, time.monotonic(), shot, box))
        seen = seen or box is not None
        if seen and box is None and until is None:
            break
    return frames


def card_of(frames: list[Frame], before: Screenshot, region: Box, after: float = 0.0) -> Card:
    """The card from the frame (started at or after `after`) that differs from the screen before it in the most pixels: the one
    where it is fully faded in. Its words are read from that frame alone, whenever the label has gone."""
    seen = [f for f in frames if f.box is not None and f.started >= after]
    assert seen, "the label was never on the screen"
    best = max(
        seen, key=lambda f: int((np.abs(f.shot.pixels.astype(int) - before.pixels.astype(int)).max(axis=2) > 25).sum())
    )
    return Card(best.shot, best.box, before, region, psm=6, pad=0)


# How long after the label's first picture a picture must still show it for the label to count as held: its hold is 1200 ms (then
# a fade of 180 ms), and the label had drawn by the time its first picture came back.
HOLD_PROVEN = 1.1


def held_for(frames: list[Frame], seconds: float) -> bool:
    """Whether a picture that was started `seconds` after the first picture with the label came back has the label in it."""
    first = next((f for f in frames if f.box is not None), None)
    return first is not None and any(f.box is not None and f.started >= first.at + seconds for f in frames)


def label_up_after(frames: list[Frame], moment: float) -> bool:
    """Whether a picture that was started at or after `moment` (a `time.monotonic()` value) has the label in it."""
    return any(f.box is not None and f.started >= moment for f in frames)


def test_changing_workspace_shows_a_label_over_the_bottom_of_the_output(start):
    session = start(workspaces=True)
    time.sleep(2.0)
    assert session.capture().is_blank(), "no label comes up at the start, only when a person changes workspace"
    before = blank(session)
    delivered = 0.0
    frames: list[Frame] = []
    for attempt in range(1, CLICK_ATTEMPTS + 1):
        if attempt > 1:
            # A change the plugin was not yet listening for brings no label: back to the first workspace, and once its label
            # (if it had one) has gone, the change is made again.
            switch_to(session, 1)
            session.wait_until(
                lambda: session.capture().changed_box(before, change_region(session)) is None,
                15,
                "the label of the way back to go",
            )
        _, delivered = switch_to(session, 2)
        frames = watch(session, before)
        if any(frame.box is not None for frame in frames):
            break
    card = card_of(frames, before, change_region(session))
    Image.fromarray(card.shot.pixels).save(session.artefacts / "workspace-change.png")
    assert card.has("Workspace 2") and card.has("Mail"), f"the label names the workspace: {card.reads()!r}"
    width, height = session.size[2], session.size[3]
    # A frame that was started a second after the key and still had no label means the label came up late: the frames before
    # the first with a label say nothing else about it.
    first = next(index for index, frame in enumerate(frames) if frame.box is not None)
    late = frames[first - 1].started - delivered if first else 0.0
    assert late < 1.0, (
        f"the label comes up as soon as the workspace is shown: a frame {late:.2f} s after the key had none"
    )
    assert abs((card.box[0] + card.box[2]) / 2 - width / 2) <= 2, f"the label is centred along the bottom: {card.box}"
    assert abs((card.box[2] - card.box[0]) - CHANGE_WIDTH) <= 4, f"the label is 360 px wide: {card.box}"
    assert abs(card.box[3] - (height - CHANGE_BOTTOM)) <= 2, (
        f"its bottom edge is the dock's top (104) and 16 px up: {card.box} on {height}"
    )
    assert 60 <= card.box[3] - card.box[1] <= 90, f"two lines and 16 px of padding: {card.box}"


def test_the_label_goes_by_itself_after_the_hold(start):
    session = start(workspaces=True)
    before = blank(session)
    sent = delivered = 0.0
    frames: list[Frame] = []
    for attempt in range(1, CLICK_ATTEMPTS + 1):
        # The label of the last attempt has gone (the watch ends when it has); the next change is the other way.
        sent, delivered = switch_to(session, 2 if attempt % 2 else 1)
        frames = watch(session, before)
        if held_for(frames, HOLD_PROVEN):
            break
    shown = [f for f in frames if f.box is not None]
    assert shown, "the label never came up"
    # The label had drawn by the time its first picture came back (`at`), so a picture started HOLD_PROVEN s after that that has
    # it shows it held that long, whatever a busy machine delayed; one attempt can miss that on a slow machine and says nothing
    # then, so it is made again. The hold is 1200 ms (`WorkspaceChangeState.qml` holdDuration), then a fade of 180 ms.
    assert held_for(frames, HOLD_PROVEN), (
        f"it stays 1200 ms: no picture started {HOLD_PROVEN} s after its first picture had it, in {CLICK_ATTEMPTS} attempts"
    )
    gone = frames[-1]
    assert gone.box is None, "the label went by itself"
    last = shown[-1].started - delivered
    assert last <= 3.0, (
        f"and goes soon after, with its 180 ms fade: still up in a frame started {last:.2f} s after the key"
    )


def test_a_change_while_the_label_is_up_replaces_it_and_restarts_the_hold(start):
    session = start(workspaces=True)
    before = blank(session)
    region = change_region(session)
    frames: list[Frame] = []
    after = proof = 0.0
    first_sent = 0.0
    replaced = False
    for attempt in range(1, CLICK_ATTEMPTS + 1):
        if attempt > 1:
            # The pictures of the last attempt did not show what the test needs: back to the first workspace, and wait for the
            # label of that change to go too.
            switch_to(session, 1)
            session.wait_until(
                lambda: session.capture().changed_box(before, region) is None, 15, "the label of the way back to go"
            )
        first_sent, _ = switch_to(session, 2)
        # The second change comes while the first label is up (it holds 1200 ms): pictures are taken for 0.6 s, which show when
        # the first label drew.
        early = watch(session, before, until=time.monotonic() + 0.6)
        _, second_delivered = switch_to(session, 3)
        frames = early + watch(session, before)
        after = second_delivered + 0.15
        first_up = next((f for f in early if f.box is not None), None)
        # The first label had drawn by the time its first picture came back (`at`), so a hold that was not restarted has ended,
        # fade included (1200 + 180 ms), 1.4 s after that, whatever the latency of the drawing or the pictures was. Surely up
        # when the second key came: a first label that had gone by then is not replaced.
        replaced = first_up is not None and second_delivered - first_sent <= 1.0
        proof = first_up.at + 1.4 if first_up is not None else 0.0
        if replaced and label_up_after(frames, after) and label_up_after(frames, proof):
            break
    assert replaced, f"the second key never came while the first label was up, in {CLICK_ATTEMPTS} attempts"
    # A slow machine can take the label's whole second hold between two pictures; an attempt without those pictures says
    # nothing about the label, so it is made again.
    seen = [f for f in frames if f.box is not None and f.started >= after]
    assert seen, f"no picture of the second label was started after the second change, in {CLICK_ATTEMPTS} attempts"
    assert label_up_after(frames, proof), (
        f"the second change restarted the hold: no picture started more than 1.4 s after the first label's first picture "
        f"had the label, in {CLICK_ATTEMPTS} attempts"
    )

    def differing(frame: Frame) -> int:
        return int((np.abs(frame.shot.pixels.astype(int) - before.pixels.astype(int)).max(axis=2) > 25).sum())

    # A card the compositor has drawn before its words are laid out is an outline without words: the pictures are read, the ones
    # with the most pixels first, until one has the words of the second change.
    reads: list[str] = []
    said = False
    for frame in sorted(seen, key=differing, reverse=True):
        card = Card(frame.shot, frame.box, before, region, psm=6, pad=0)
        reads.append(card.reads())
        assert not card.has("Mail"), f"nothing of the first change is left beside it: {reads!r}"
        if card.has("Workspace 3") and card.has("Chat"):
            Image.fromarray(frame.shot.pixels).save(session.artefacts / "workspace-replaced.png")
            said = True
            break
    assert said, f"the new change replaced the words: {reads!r}"
    gone = frames[-1]
    assert gone.box is None, "the label went by itself"


def focused(session: Session, client) -> bool:
    return bool(window_now(session, client).get("focused"))


# How many times the label is tried for a click that comes while it is up: the 1200 ms the label holds is shorter than a click
# and the two looks at the screen around it take on a busy machine, and an attempt that was too slow to say the label was up
# when the click came says nothing about the label.
CLICK_ATTEMPTS = 12


def test_the_label_takes_no_click_and_not_the_keyboard(start):
    session = start(workspaces=True)
    width, height = session.size[2], session.size[3]
    # One window sits where the label comes up, another elsewhere and last, so that one has the keyboard.
    session.place("under", width // 2 - 200, height - 300, 400, 260)
    session.place("other", 20, 60, 400, 300)
    under = open_terminal(session, "under")
    other = open_terminal(session, "other")
    session.wait_until(lambda: focused(session, other), 10, "the second window to hold the keyboard")
    # The label's middle: it is centred along the bottom, 120 px up, 72 px tall; the first window lies under it.
    point = (width // 2, height - CHANGE_BOTTOM - 36)
    window = window_now(session, under)
    assert (
        window["x"] < point[0] < window["x"] + window["width"]
        and window["y"] < point[1] < window["y"] + window["height"]
    ), f"the first window is under the label: {window} {point}"
    rest = session.settled()
    # The label's own area: the windows' frames, which change with the keyboard, lie outside it.
    label = (width // 2 - 190, height - CHANGE_BOTTOM - 90, width // 2 + 190, height - CHANGE_BOTTOM + 6)
    taken = False
    saw_label = False
    for attempt in range(1, CLICK_ATTEMPTS + 1):
        if attempt > 1:
            # The click of the last attempt came late, or while the windows were still sliding in: back to how the test begins.
            there = window_now(session, other)
            session.click(there["x"] + there["width"] // 2, there["y"] + there["height"] // 2)
            session.wait_until(lambda: focused(session, other), 10, "the second window to take the keyboard back")
        # The pointer is away from the label's place, so that the click's own move is what puts it over the first window.
        session.move(width - 10, height - 10)
        # Away and back: the label of the way back is over the first window.
        switch_to(session, 2)
        time.sleep(3.0)
        switch_to(session, 1)
        # The keyboard is read until it is back on the second window, with nothing between the key and the click: a window
        # that is slow to take it back says nothing about the label, and one that never does fails after 10 s.
        session.wait_until(
            lambda: focused(session, other), 10, "the label to leave the keyboard with the window that had it"
        )
        # The first window is where it was placed: a click while the workspace still slides in meets nothing of it.
        session.wait_until(
            lambda: all(window_now(session, under)[key] == window[key] for key in ("x", "y", "width", "height")),
            10,
            "the first window to be back where it was placed",
        )
        session.click(*point, settle=0.0)
        # The label is up in the first picture taken after the click, so it was up when the click came.
        if session.capture().changed_box(rest, label) is None:
            continue
        saw_label = True
        # A window that takes the click shows the label did not: one that does not in this attempt may have come late or
        # been under a slide, so the click is made again; a label that took the click would fail every attempt.
        try:
            session.wait_until(lambda: focused(session, under), 3, "the window under the label to take the click")
        except TimeoutError:
            continue
        taken = True
        break
    assert saw_label, f"the label was gone before a picture could say the click met it, in {CLICK_ATTEMPTS} attempts"
    assert taken, (
        f"the window under the label never took a click that came while the label was up, in {CLICK_ATTEMPTS} attempts"
    )


# ---- the first-login card ------------------------------------------------------------------------------------------------------


def test_a_new_person_sees_the_introduction_once(start):
    session = start(files={})
    before = blank(session)
    card = appear(session, before, ["Welcome to Bingux", "Indicators"], middle(session, 560, 560), timeout=30)
    session.screenshot("introduction")
    assert abs(card.size[0] - 480) <= 3, f"the card is 480 px wide: {card.box}"
    for keys in ("Super", "Alt + Tab", "Super + Space", "Super + Z", "Right-click wallpaper", "Clock", "Indicators"):
        assert card.has(keys), f"a shortcut row for {keys}: {card.reads()!r}"
    for what in (
        "Tap on its own to open search",
        "Pick an emoji for the focused text field",
        "Capture a screenshot or screen",
        "Switch windows",
        "Switch keyboard input source",
        "Snap the focused window into a layout",
        "Change the background or display",
        "Open the calendar and upcoming",
        "Open Control Centre from the top bar",
    ):
        assert card.has(what), f"what a shortcut does, {what!r}: {card.reads()!r}"
    assert card.button_labels() == ["Open Settings", "Got it"], "the way to Settings, then the primary button"
    state = session.root / "home" / ".local" / "state" / "bingux" / "first-login" / "intro.json"
    session.key_tap("Return", settle=1.0)  # "Got it" has the keyboard
    session.wait_until(lambda: card.gone(session), 10, "the card to go")
    assert json.loads(state.read_text())["completed"] is True
    assert json.loads(call(session, "window-tools::intro", "status")) == {"open": False}
    # Asked for again, it shows although it has been seen.
    call(session, "window-tools::intro", "show")
    again = appear(session, before, ["Welcome to Bingux"], middle(session, 560, 560), timeout=15)
    session.key_tap("Escape", settle=1.0)
    session.wait_until(lambda: again.gone(session), 10, "Escape to dismiss it")


def test_a_person_with_files_of_their_own_never_sees_it(start):
    session = start()
    time.sleep(4.0)
    assert session.capture().is_blank(), "an existing user is not welcomed: the screen holds nothing"
    state = session.root / "home" / ".local" / "state" / "bingux" / "first-login" / "intro.json"
    assert json.loads(state.read_text())["completed"] is True


@pytest.mark.parametrize("files", [None, {}], ids=["existing-person", "new-person"])
def test_twenty_seconds_after_the_start_the_shell_has_logged_no_warning(start, files):
    """The host warns once for a thing it cannot do, never once per frame: a start, with the first-login card up for a new person,
    leaves no `shell:` line in the compositor's log after twenty seconds."""
    session = start(files=files)
    time.sleep(20.0)
    lines = [line for line in session.tail("gnoblin.log", 1_000_000).splitlines() if "shell:" in line]
    assert not lines, f"{len(lines)} line(s) from the shell host in twenty seconds, such as {lines[:2]}"
