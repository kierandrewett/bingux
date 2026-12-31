# Bingux documentation

Design rationale and rules live in [`../design/`](../design/); the shell's move
to Gnoblin plugins is described in [shell.md](../design/shell.md). This
directory documents the product and how to build it.

## Applications

| Page                               | Topic                                                      |
| ---------------------------------- | ---------------------------------------------------------- |
| [settings.md](settings.md)         | The Settings application and its addresses                 |
| [files.md](files.md)               | The Files application and the file chooser                 |
| [files-errors.md](files-errors.md) | What Files tells you when an operation fails               |
| [calculator.md](calculator.md)     | The Calculator application                                 |
| [weather.md](weather.md)           | The Weather application and its data                       |
| [calendar-app.md](calendar-app.md) | The Calendar application                                   |
| [media.md](media.md)               | The Media application                                      |
| [preview-app.md](preview-app.md)   | The Preview application                                    |
| [text-editor.md](text-editor.md)   | The Text Editor application                                |
| [browser.md](browser.md)           | The web browser (not packaged); design notes in `browser/` |

## Using the desktop

| Page                                                 | Topic                               |
| ---------------------------------------------------- | ----------------------------------- |
| [calendar.md](calendar.md)                           | The calendar popout                 |
| [capture.md](capture.md)                             | Screenshots and screen recording    |
| [window-switcher.md](window-switcher.md)             | The window switcher                 |
| [notes-slash-commands.md](notes-slash-commands.md)   | Slash commands in the sidebar notes |
| [desktop-customisation.md](desktop-customisation.md) | Desktop layout and preferences      |
| [login-screen.md](login-screen.md)                   | The login screen                    |
| [locking.md](locking.md)                             | Session locking                     |
| [audio-effects.md](audio-effects.md)                 | Sound effects                       |
| [troubleshooting.md](troubleshooting.md)             | Common problems                     |

## How the shell works

| Page                                                                                                                         | Topic                                          |
| ---------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------- |
| [architecture.md](architecture.md)                                                                                           | Layers, processes and what owns what           |
| [desktop-shell.md](desktop-shell.md)                                                                                         | The shell contract                             |
| [configuration.md](configuration.md)                                                                                         | The configuration store                        |
| [binguxctl.md](binguxctl.md)                                                                                                 | The `binguxctl` command                        |
| [portals.md](portals.md)                                                                                                     | Portal backends and permissions                |
| [window-frames.md](window-frames.md)                                                                                         | Window frames                                  |
| [window-motion.md](window-motion.md)                                                                                         | How windows open, close, minimise and return   |
| [background-effects.md](background-effects.md)                                                                               | The background blur protocol                   |
| [panel-blur-fades.md](panel-blur-fades.md)                                                                                   | Panel blur during fades                        |
| [activity-indicators.md](activity-indicators.md)                                                                             | Recording and privacy indicators               |
| [control-centre-design.md](control-centre-design.md)                                                                         | The Control Centre                             |
| [dock-menus.md](dock-menus.md)                                                                                               | Dock application menus                         |
| [dock-folders.md](dock-folders.md)                                                                                           | Dock folders: make, use, keyboard, saved shape |
| [popup-consistency.md](popup-consistency.md), [popup-loading.md](popup-loading.md), [sidebar-loading.md](sidebar-loading.md) | Popup and panel behaviour                      |
| [search-presentation.md](search-presentation.md)                                                                             | How search results are presented               |
| [extensions.md](extensions.md), [extensions-plan.md](extensions-plan.md)                                                     | Writing extensions, and the plan behind them   |

## Design system

| Page                         | Topic                                           |
| ---------------------------- | ----------------------------------------------- |
| [bingux-ui.md](bingux-ui.md) | The design system: components, tokens and rules |

## Bingux Session Manager

| Page                                                 | Topic                                     |
| ---------------------------------------------------- | ----------------------------------------- |
| [bsm/architecture.md](bsm/architecture.md)           | Overview: one process, two roles          |
| [bsm/appearance.md](bsm/appearance.md)               | Accounts, published images, the converter |
| [bsm/boot.md](bsm/boot.md)                           | Boot and display handover                 |
| [bsm/bridge.md](bsm/bridge.md)                       | The hosted-session bridge, `bsm-host`     |
| [bsm/compositor.md](bsm/compositor.md)               | The compositor core                       |
| [bsm/gnoblin-hosted.md](bsm/gnoblin-hosted.md)       | Gnoblin hosted mode, bsm side             |
| [bsm/greeter.md](bsm/greeter.md)                     | The greeter                               |
| [bsm/helper.md](bsm/helper.md)                       | The privileged PAM and session helper     |
| [bsm/manager.md](bsm/manager.md)                     | The manager, `bsm` and `bsmctl`           |
| [bsm/packaging.md](bsm/packaging.md)                 | Install, switch on, VM tests and recovery |
| [bsm/shell-integration.md](bsm/shell-integration.md) | The shell inside a bsm session            |

## Building and releasing

| Page                                           | Topic                                                |
| ---------------------------------------------- | ---------------------------------------------------- |
| [standalone.md](standalone.md)                 | Installing the shell without a package               |
| [installer.md](installer.md)                   | Installing Bingux OS                                 |
| [package-management.md](package-management.md) | Package management                                   |
| [packaging.md](packaging.md)                   | Building packages for each distribution              |
| [release.md](release.md)                       | Cutting a release                                    |
| [desktop-testing.md](desktop-testing.md)       | The isolated desktop test framework, coverage and CI |
| [portable-testing.md](portable-testing.md)     | Testing outside Gnoblin                              |
| [code-quality.md](code-quality.md)             | Code quality checks                                  |

## Archive

Dated reports, kept for their findings and no longer maintained, are in
`archive/`:

| Page                                                                                                                                               | What it is                               |
| -------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------- |
| [performance-audit-2026-09-08.md](archive/performance-audit-2026-09-08.md)                                                                         | Performance measurements                 |
| [ssd-font-verification-2026-09-13.md](archive/ssd-font-verification-2026-09-13.md)                                                                 | Server-side decoration font check        |
| [dock-audit-2026-10-31.md](archive/dock-audit-2026-10-31.md)                                                                                       | Dock audit                               |
| [icon-review-2026-10-31.txt](archive/icon-review-2026-10-31.txt)                                                                                   | Icon review                              |
| [boundaries-audit.md](archive/boundaries-audit.md)                                                                                                 | Apps against the boundary guideline      |
| [hig-gap-analysis.md](archive/hig-gap-analysis.md)                                                                                                 | bingux-ui against mature design systems  |
| [review-helper.md](archive/review-helper.md), [review-manager.md](archive/review-manager.md), [review-compositor.md](archive/review-compositor.md) | bsm security reviews                     |
| [security-scenarios-results.md](archive/security-scenarios-results.md)                                                                             | bsm QEMU security scenario results       |
| [logind-findings.md](archive/logind-findings.md)                                                                                                   | What logind does with a seatless session |
