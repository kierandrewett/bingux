"""The `config.kdl` of a test session.

Gnoblin reads one KDL file (`gnoblin --config FILE`). A session test says what it wants running, and `render` writes the file:
bundled plugins are switched on or off by name, a plugin that is a library is pointed at its file with `path`,
and everything else a block holds is the plugin's own setting. Nothing is parsed back: the harness only ever writes.

A value is written the way KDL spells it: strings in double quotes with `\\` and `\"` escaped, numbers and booleans bare.

The bundled Gnoblin plugins the Bingux session switches off (`window-frames`, `overview`, ...) are read from `gnoblin/bingux.kdl`,
the file the installed session includes, by `shipped_switches`. A session of Bingux plugins starts with them off, as the installed
one does, so a test never runs a plugin the real session does not; a test that wants one on says so with a block of its own.
"""

from __future__ import annotations

import re
from dataclasses import dataclass, field, replace
from pathlib import Path

Value = str | int | float | bool | Path

# The file the installed session includes (`include "conf.d/*.kdl"`): the one source of what the Bingux session switches off.
SHIPPED = Path(__file__).resolve().parents[3] / "gnoblin" / "bingux.kdl"

# A top-level `name false` line, with the comment that may follow it. An indented line belongs to a block and is not one.
_SWITCH_OFF = re.compile(r"^([A-Za-z][A-Za-z0-9_-]*)[ \t]+false[ \t]*(?://.*)?$")


def literal(value: Value) -> str:
    """One KDL value. A `Path` or `str` is quoted; a bool is `true` or `false`; numbers are bare."""
    if isinstance(value, bool):
        return "true" if value else "false"
    if isinstance(value, int | float):
        return repr(value)
    text = str(value).replace("\\", "\\\\").replace('"', '\\"')
    return f'"{text}"'


@dataclass(frozen=True)
class Block:
    """One top-level node of the file: `name { key value ... }`, or `name true|false` for a bare switch.

    `settings` are written in order, one child node each; a value may be a list, written as several arguments
    (`command "foot" "-T" "x"`). `children` are nested blocks (`rule "bar" { ... }`).
    """

    name: str
    settings: tuple[tuple[str, Value | tuple[Value, ...]], ...] = ()
    children: tuple[Block, ...] = ()
    switch: bool | None = None

    def lines(self, indent: int = 0) -> list[str]:
        pad = "    " * indent
        if self.switch is not None:
            return [f"{pad}{self.name} {literal(self.switch)}"]
        if not self.settings and not self.children:
            return [f"{pad}{self.name} {{}}"]
        out = [f"{pad}{self.name} {{"]
        for key, value in self.settings:
            values = value if isinstance(value, tuple) else (value,)
            out.append(f"{pad}    {key} " + " ".join(literal(v) for v in values))
        for child in self.children:
            out += child.lines(indent + 1)
        out.append(f"{pad}}}")
        return out


def shipped_switches(path: Path = SHIPPED) -> tuple[Block, ...]:
    """The bundled Gnoblin plugins the Bingux session switches off: each top-level `name false` of `gnoblin/bingux.kdl`, in file order.

    Read from the file, so the installed session and the test sessions cannot disagree about which bundled plugin runs.
    """
    found = (_SWITCH_OFF.match(line) for line in path.read_text().splitlines())
    return tuple(Block(match.group(1), switch=False) for match in found if match)


_SETTING = re.compile(
    r'^[ \t]+([A-Za-z][A-Za-z0-9_-]*)[ \t]+(?:"([^"]*)"|(true|false)|(-?[0-9]+(?:\.[0-9]+)?))[ \t]*(?://.*)?$'
)


def shipped_block(name: str, path: Path = SHIPPED) -> Block:
    """The block `gnoblin/bingux.kdl` gives `name`, for a bundled plugin that has no library of ours (`window-state`): the settings the
    installed session runs it with.

    Raises `LookupError` when the file has no such block.
    """
    return shipped_plugin(name, None, path)


def shipped_plugin(name: str, library: Path | None, path: Path = SHIPPED) -> Block:
    """The block `gnoblin/bingux.kdl` gives the plugin `name`, with `library` as its `path`: the settings the installed session runs it
    with (a `key value` line of the block, a string, a number or a bool), so a test of that plugin starts it as the session does.

    Raises `LookupError` when the file has no such block.
    """
    lines = path.read_text().splitlines()
    try:
        start = lines.index(f"{name} {{")
    except ValueError:
        raise LookupError(f"{path} has no block for {name}") from None
    settings: list[tuple[str, Value]] = [] if library is None else [("path", library)]
    for line in lines[start + 1 :]:
        if line.startswith("}"):
            break
        match = _SETTING.match(line)
        if match is None or match.group(1) == "path":
            continue
        key, text, flag, number = match.groups()
        value: Value
        if text is not None:
            value = text
        elif flag is not None:
            value = flag == "true"
        else:
            value = float(number) if "." in number else int(number)
        settings.append((key, value))
    return Block(name, tuple(settings))


def native_plugin(name: str, path: Path, **settings: Value) -> Block:
    """A plugin that is a library at `path` (a `cdylib`, loaded into the compositor), with its own settings (`popup_width=400` is
    `popup-width 400`)."""
    pairs = (("path", path), *((key.replace("_", "-"), value) for key, value in settings.items()))
    return Block(name, tuple(pairs))


@dataclass(frozen=True)
class SessionConfig:
    """What a test session runs. `render()` is the file."""

    renderer: str = "software"  # compositor.renderer: software, gles or vulkan
    plugins: tuple[Block, ...] = ()
    blocks: tuple[Block, ...] = field(default=())
    # Files a package installs into `share/gnoblin/conf.d`: copied to the session's `conf.d` and read with an `include` first, as
    # a session's config.kdl reads them, so a line of the file's own after the include wins.
    drop_ins: tuple[Path, ...] = ()
    # The bundled plugins this session switches off (`shipped_switches()` for a session of Bingux plugins, which `Session` sets). A
    # block of the same name in `plugins` or `blocks` replaces its switch: that is how a test turns a bundled plugin on.
    switched_off: tuple[Block, ...] = ()
    # Whether the compositor tells clients to repeat a held key. A session test types with a virtual keyboard, and a client that sees
    # a key held for the repeat delay (200 ms) starts to repeat it. A key is held that long whenever the machine is too busy to
    # run the process that sends the release, so a test on a loaded machine would type text with letters repeated. A session
    # turns the repeat off (`input { keyboard { repeat false } }`) unless the test is about the repeat.
    key_repeat: bool = False

    def render(self) -> str:
        compositor = Block("compositor", (("renderer", self.renderer),))
        out = ["// Written by tests/desktop: what this test session runs, and nothing else."]
        if self.drop_ins:
            out.append('include "conf.d/*.kdl"')
        out += compositor.lines()
        blocks = (*self.plugins, *self.blocks)
        if not self.key_repeat:
            blocks = _without_key_repeat(blocks)
        named = {block.name for block in blocks}
        for block in self.switched_off:
            if block.name not in named:
                out += block.lines()
        for block in blocks:
            out += block.lines()
        return "\n".join(out) + "\n"


def _without_key_repeat(blocks: tuple[Block, ...]) -> tuple[Block, ...]:
    """`blocks` with `repeat false` in the `keyboard` block of `input`: in the test's own `input` block when it has one (a
    `repeat` of its own is left alone), else in a block of its own at the front."""
    off = Block("keyboard", (("repeat", False),))
    for index, block in enumerate(blocks):
        if block.name != "input":
            continue
        children = list(block.children)
        for position, child in enumerate(children):
            if child.name == "keyboard":
                if not any(key == "repeat" for key, _ in child.settings):
                    children[position] = replace(child, settings=(("repeat", False), *child.settings))
                break
        else:
            children.append(off)
        return (*blocks[:index], replace(block, children=tuple(children)), *blocks[index + 1 :])
    return (Block("input", children=(off,)), *blocks)
