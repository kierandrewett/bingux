"""Keyboard and pointer input for a session, through the Wayland protocols Gnoblin serves.

* **Keyboard**: `wtype`, which speaks `zwp_virtual_keyboard_v1`. Each call is one short process in the session, so it cannot hold
  a modifier across a screenshot, and it waits for the compositor between a key's press and its release. `virtual-keyboard`
  (`tests/lib/virtual-keyboard.c`), one process kept running, can hold a modifier: `down KEYSYM`, `up KEYSYM` and `tap KEYSYM` (the
  press and the release written together), each answered with `ok`. Text is typed with the taps (`strokes`).
* **Pointer**: `virtual-pointer`, a small client of `zwlr_virtual_pointer_v1` (`tests/lib/virtual-pointer.c`). A headless
  session has no pointer device, so a client sees no `wl_pointer` until a virtual one exists. One process is kept running,
  and told what to do on its standard input: `move X Y`, `press [BUTTON]`, `release [BUTTON]` (`left`, `right` or `middle`), `scroll N`, `hscroll N`, each answered with `ok`.

Both reach the compositor through its Wayland socket only; no host input device is involved.
"""

from __future__ import annotations

import importlib.util
import subprocess
from pathlib import Path

REPO = Path(__file__).resolve().parents[3]

# The modifier keysyms a chord may hold, as `wtype -M` names them.
MODIFIERS = {
    "Shift_L": "shift",
    "Shift_R": "shift",
    "Control_L": "ctrl",
    "Control_R": "ctrl",
    "Alt_L": "alt",
    "Alt_R": "alt",
    "Super_L": "logo",
    "Super_R": "logo",
}


def wtype_argv(chord: tuple[str, ...]) -> list[str]:
    """The `wtype` command line for a chord: `("Control_L", "a")` is `wtype -M ctrl -k a -m ctrl`.

    Every key but the last that is a modifier is held while the last is pressed; a chord of one key is that key.
    """
    *held, last = chord
    argv = ["wtype"]
    names = [MODIFIERS[key] for key in held if key in MODIFIERS]
    for name in names:
        argv += ["-M", name]
    for key in held:
        if key not in MODIFIERS:
            argv += ["-k", key]
    argv += ["-k", last]
    for name in reversed(names):
        argv += ["-m", name]
    return argv


# The keys of a US layout that type a punctuation mark with no modifier, by the character, as the keysym names `virtual-keyboard` takes.
_PLAIN = {
    " ": "space", "\n": "Return", "\t": "Tab", "-": "minus", "=": "equal", "[": "bracketleft", "]": "bracketright",
    "\\": "backslash", ";": "semicolon", "'": "apostrophe", ",": "comma", ".": "period", "/": "slash", "`": "grave",
}  # fmt: skip
# What Shift turns each of those keys, and the digits, into: the character, then the key it is on.
_SHIFTED = {
    "!": "1", "@": "2", "#": "3", "$": "4", "%": "5", "^": "6", "&": "7", "*": "8", "(": "9", ")": "0", "_": "minus",
    "+": "equal", "{": "bracketleft", "}": "bracketright", "|": "backslash", ":": "semicolon", '"': "apostrophe",
    "<": "comma", ">": "period", "?": "slash", "~": "grave",
}  # fmt: skip


def strokes(text: str) -> list[tuple[str, bool]] | None:
    """The keys that type `text` on a US layout, each as its keysym name and whether Shift is held, or None when a character has no key
    there (the text is then typed another way)."""
    keys: list[tuple[str, bool]] = []
    for char in text:
        if char.isascii() and char.isalpha():
            keys.append((char.lower(), char.isupper()))
        elif char.isascii() and char.isdigit():
            keys.append((char, False))
        elif char in _PLAIN:
            keys.append((_PLAIN[char], False))
        elif char in _SHIFTED:
            keys.append((_SHIFTED[char], True))
        else:
            return None
    return keys


def build_virtual_pointer(directory: Path) -> Path:
    """Compile `tests/lib/virtual-pointer.c` into `directory` and return the program.

    The compile step is the one `tests/lib/headless_sway.py` has, loaded from its file rather than copied.
    """
    path = REPO / "tests" / "lib" / "headless_sway.py"
    spec = importlib.util.spec_from_file_location("bingux_headless_sway", path)
    if spec is None or spec.loader is None:
        raise RuntimeError(f"cannot load {path}")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module.build_virtual_pointer(directory)


def build_virtual_keyboard(directory: Path) -> Path:
    """Compile `tests/lib/virtual-keyboard.c` into `directory` and return the program."""
    protocol = REPO / "tests" / "protocols" / "virtual-keyboard-unstable-v1.xml"
    header = directory / "virtual-keyboard-unstable-v1-client-protocol.h"
    code = directory / "virtual-keyboard-unstable-v1-protocol.c"
    subprocess.run(["wayland-scanner", "client-header", str(protocol), str(header)], check=True)
    subprocess.run(["wayland-scanner", "private-code", str(protocol), str(code)], check=True)
    program = directory / "virtual-keyboard"
    flags = subprocess.run(
        ["pkg-config", "--cflags", "--libs", "wayland-client", "xkbcommon"], check=True, capture_output=True, text=True
    ).stdout.split()
    subprocess.run(
        [
            "cc", "-std=gnu11", "-O1", "-Wall", "-Wextra", "-Werror", "-I", str(directory),
            str(REPO / "tests" / "lib" / "virtual-keyboard.c"), str(code), "-o", str(program), *flags,
        ],
        check=True,
    )  # fmt: skip
    return program


def build_stall_canary(directory: Path) -> Path:
    """Compile `tests/lib/stall-canary.c` (the program that measures the machine's stalls beside a session: `bxdesktop.logs.Canary`)
    into `directory` and return the program."""
    program = directory / "stall-canary"
    subprocess.run(
        [
            "cc", "-std=gnu11", "-O1", "-Wall", "-Wextra", "-Werror", "-pthread",
            str(REPO / "tests" / "lib" / "stall-canary.c"), "-o", str(program),
        ],
        check=True,
    )  # fmt: skip
    return program


def build_image_clipboard(directory: Path) -> Path:
    """Compile `helpers/image-clipboard` (the program that owns the clipboard for a capture's picture) into `directory`, as the
    Makefile's `native` target does, and return the program."""
    source = REPO / "helpers" / "image-clipboard"
    protocol = source / "ext-data-control-v1.xml"
    directory.mkdir(parents=True, exist_ok=True)
    header = directory / "ext-data-control-v1-client-protocol.h"
    code = directory / "ext-data-control-v1-protocol.c"
    subprocess.run(["wayland-scanner", "client-header", str(protocol), str(header)], check=True)
    subprocess.run(["wayland-scanner", "private-code", str(protocol), str(code)], check=True)
    program = directory / "bingux-image-clipboard"
    flags = subprocess.run(
        ["pkg-config", "--cflags", "--libs", "wayland-client"], check=True, capture_output=True, text=True
    ).stdout.split()
    subprocess.run(
        [
            "cc", "-std=c11", "-D_POSIX_C_SOURCE=200809L", "-O2", "-Wall", "-Wextra", "-Werror", "-I", str(directory),
            str(source / "main.c"), str(code), "-o", str(program), *flags,
        ],
        check=True,
    )  # fmt: skip
    return program


class VirtualPointer:
    """The pointer process, started in the session on first use. The keyboard process speaks the same one-line protocol."""

    def __init__(self, start) -> None:
        self._start = start  # () -> subprocess.Popen, text mode, stdin and stdout pipes
        self._process: subprocess.Popen | None = None

    def send(self, command: str) -> None:
        if self._process is None or self._process.poll() is not None:
            self._process = self._start()
        assert self._process.stdin and self._process.stdout
        self._process.stdin.write(command + "\n")
        self._process.stdin.flush()
        answer = self._process.stdout.readline().strip()
        if answer != "ok":
            raise RuntimeError(f"the virtual device answered {answer!r} to {command!r}")

    def close(self) -> None:
        process, self._process = self._process, None
        if process is None:
            return
        try:
            assert process.stdin
            process.stdin.close()
            process.wait(3)
        except (OSError, subprocess.TimeoutExpired):
            process.kill()
