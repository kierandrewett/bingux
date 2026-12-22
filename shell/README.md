# Shell

The desktop shell is moving from the QML reference (`bingux/`, with `runtime/`, `quickshell-patches/` and
`qmltermwidget/`, which only it uses) to native Gnoblin plugins (`plugins/`, on `host/`). Each plugin replaces one surface
and the surface's QML is removed once the plugin matches it. See [design/shell.md](../design/shell.md).

| Directory             | What it is                                                                                        |
| --------------------- | ------------------------------------------------------------------------------------------------- |
| `bingux/`             | The shell itself: QML, its Python helpers and its icons.                                          |
| `runtime/`            | `bingux-shell`: Quickshell with the Bingux patches built into one binary. See its README.         |
| `quickshell-patches/` | The patches applied to Quickshell.                                                                |
| `qmltermwidget/`      | Patches and the Bingux colour scheme for the QMLTermWidget plugin that the shell's terminal uses. |
