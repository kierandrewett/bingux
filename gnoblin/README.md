# Gnoblin integration

What Bingux installs into the Gnoblin compositor.

| Path          | Installed as                       | Purpose                                                                                                                                                                      |
| ------------- | ---------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `bingux.kdl`  | `share/gnoblin/conf.d/bingux.kdl`  | The session's part of Gnoblin's `config.kdl`: the shell's plugins, the bundled plugins they replace switched off, the helper programs Gnoblin starts, and the lock shortcut. |
| `greeter.kdl` | `share/bingux/greeter/gnoblin.kdl` | Bingux OS only (`make install OS_IMAGE=1`): the Gnoblin configuration for the login greeter session.                                                                         |

Gnoblin reads one file, `~/.config/gnoblin/config.kdl`, and what it includes. `make install-user` links `bingux.kdl` into
`~/.config/gnoblin/conf.d/` and puts `include "conf.d/*.kdl"` at the top of `config.kdl`; a package install leaves the line
`include "/usr/share/gnoblin/conf.d/*.kdl"` to the user. `docs/desktop-shell.md` ("The session configuration") says what the file
holds.

`scripts/install-shell.py` writes the paths of the chosen prefix into the installed copy: the plugin libraries
(`/usr/lib/bingux/plugins`) and the programs Gnoblin starts (`/usr/bin`, `/usr/libexec/bingux`). A plugin that merges gets its
block in this file in the same change, with the settings it reads written with their defaults.
