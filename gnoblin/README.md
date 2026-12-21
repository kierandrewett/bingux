# Gnoblin integration

What Bingux installs into the Gnoblin compositor.

| Path          | Installed as                       | Purpose                                                                                                                                               |
| ------------- | ---------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------- |
| `bingux.lua`  | `share/gnoblin/conf.d/bingux.lua`  | The Gnoblin module for the desktop session: animations, window rules, autostart and shortcuts.                                                        |
| `bingux.kdl`  | `share/gnoblin/conf.d/bingux.kdl`  | The same for `config.kdl`: the session's file includes it. It turns Gnoblin's bundled `lock-screen` off, because `bingux-lock` draws the lock screen. |
| `greeter.lua` | `share/bingux/greeter/gnoblin.lua` | Bingux OS only (`make install OS_IMAGE=1`): the Gnoblin configuration for the login greeter session.                                                  |

`scripts/install-shell.py` rewrites command paths in the Lua files for the
chosen prefix.
