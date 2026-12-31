"""Where the time goes between a press and the first presented frame of a menu, read from the logs of a session.

The shell host logs, with `BINGUX_SHELL_TIMING=1` (on in every session), one line for each step a menu goes through, stamped with
`CLOCK_MONOTONIC` in microseconds (the clock `time.monotonic()` reads) and with the plugin thread's turn it ran in:

- `shell-input turn=N mono_us=T node=ID button=B pressed=P`: a pointer button the host delivered to a node's content.
- `dock-menu step=S mono_us=T`: a step of the dock's own part (the model asks for the menu, the dock gathers the rows, the root exists).
- `shell-popup-build turn=N id=I began_us=A ended_us=E made=M`: the opener's `build` of a popup's spec and content, which the host
  runs in its turn.
- `shell-popup node=ID name=NAME size=WxH id=I turn=N mono_us=T asked_us=Q`: the popup's node, made; `asked_us` is the time the opener
  queued the request.
- `shell-write turn=N mono_us=T node=ID picture=WxH ...`: a picture written to the node; the first one is the menu's first picture.
- `shell-popup-open turn=N mono_us=T node=ID`: the compositor was told to play the opening motion, with the first picture.

`opening` joins them for one menu: every step as milliseconds after the pointer event that made the host ask for the menu (the last
button event before the request), and the turn each step ran in. A step the menu does not have is absent.
"""

from __future__ import annotations

import re
from dataclasses import dataclass, field

INPUT = re.compile(r"shell-input turn=(\d+) mono_us=(\d+) node=(\d+) button=(\w+(?:\(\d+\))?) pressed=(true|false)")
DOCK = re.compile(r"dock-menu step=(\S+) mono_us=(\d+)")
BUILD = re.compile(r"shell-popup-build turn=(\d+) id=(\d+) began_us=(\d+) ended_us=(\d+) made=(true|false)")
POPUP = re.compile(
    r"shell-popup node=(\d+) name=(\S*) size=(\d+)x(\d+) id=(\d+) turn=(\d+) mono_us=(\d+) asked_us=(\d+)"
)
WRITE = re.compile(r"shell-write turn=(\d+) mono_us=(\d+) node=(\d+) picture=(\d+)x(\d+)")
OPEN = re.compile(r"shell-popup-open turn=(\d+) mono_us=(\d+) node=(\d+)")


@dataclass
class Opening:
    """One menu's way to the screen. `at` maps a step's name to its time in microseconds on the monotonic clock; `turns` maps the
    steps that ran in a plugin turn to its number."""

    name: str
    node: int
    popup: int
    trigger_us: int
    at: dict[str, int] = field(default_factory=dict)
    turns: dict[str, int] = field(default_factory=dict)

    def ms(self, step: str) -> float | None:
        """How long after the trigger `step` came, in milliseconds."""
        return None if step not in self.at else (self.at[step] - self.trigger_us) / 1000.0

    def table(self) -> dict[str, tuple[float, int | None]]:
        """Every step in the order it came: milliseconds after the trigger, and the turn it ran in."""
        ordered = sorted(self.at, key=lambda step: self.at[step])
        return {step: ((self.at[step] - self.trigger_us) / 1000.0, self.turns.get(step)) for step in ordered}


def openings(lines: list[str], since_us: int = 0) -> list[Opening]:
    """The menus (popups) the host opened after `since_us`, each with the steps the log has for it."""
    inputs: list[tuple[int, int, bool, int]] = []
    dock: list[tuple[int, str]] = []
    builds: dict[int, tuple[int, int, int]] = {}
    popups = []
    writes: dict[int, tuple[int, int]] = {}
    opened: dict[int, tuple[int, int]] = {}
    for line in lines:
        if match := INPUT.search(line):
            turn, at, _node, button, pressed = match.groups()
            inputs.append((int(at), int(turn), pressed == "true", 0 if button.startswith("Right") else 1))
        elif match := DOCK.search(line):
            dock.append((int(match.group(2)), match.group(1)))
        elif match := BUILD.search(line):
            turn, popup, began, ended, _made = match.groups()
            builds[int(popup)] = (int(turn), int(began), int(ended))
        elif match := POPUP.search(line):
            popups.append(match.groups())
        elif match := WRITE.search(line):
            turn, at, node = match.group(1), match.group(2), int(match.group(3))
            writes.setdefault(node, (int(at), int(turn)))
        elif match := OPEN.search(line):
            turn, at, node = match.groups()
            opened.setdefault(int(node), (int(at), int(turn)))
    found = []
    for node, name, _w, _h, popup, turn, at, asked in popups:
        node, popup, turn, at, asked = int(node), int(popup), int(turn), int(at), int(asked)
        if at < since_us:
            continue
        before = [event for event in inputs if event[0] <= asked]
        if not before:
            continue
        trigger = max(before, key=lambda event: event[0])
        opening = Opening(name, node, popup, trigger[0])
        opening.at["trigger"], opening.turns["trigger"] = trigger[0], trigger[1]
        for event in sorted(before):
            if event[2] and event[0] <= trigger[0] and trigger[0] - event[0] < 2_000_000:
                opening.at.setdefault("press", event[0])
                opening.turns.setdefault("press", event[1])
        for at_dock, step in dock:
            if trigger[0] <= at_dock <= at:
                opening.at[f"dock:{step}"] = at_dock
        opening.at["asked"] = asked
        if popup in builds:
            build_turn, began, ended = builds[popup]
            opening.at["build-began"], opening.at["build-ended"] = began, ended
            opening.turns["build-began"] = opening.turns["build-ended"] = build_turn
        opening.at["node-made"], opening.turns["node-made"] = at, turn
        if node in writes:
            opening.at["first-picture"], opening.turns["first-picture"] = writes[node]
        if node in opened:
            opening.at["motion-started"], opening.turns["motion-started"] = opened[node]
        found.append(opening)
    return found
