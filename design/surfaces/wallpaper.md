# Surface: wallpaper

The picture under the windows of every output, and the menu that opens on a right click on the bare desktop. It is the Gnoblin
plugin `shell/plugins/wallpaper`; it replaces `Wallpaper.qml`, `WallpaperShell.qml` and `DesktopMenu.qml` of the Quickshell
shell (file and line numbers below are from the last revision that had them, `b465a112`).

## Surfaces per output

| Surface                    | Band       | Anchors   | Takes input | Draws                                            |
| -------------------------- | ---------- | --------- | ----------- | ------------------------------------------------ |
| `bingux-wallpaper a`       | background | all edges | no          | the picture, as a cover surface (below)          |
| `bingux-wallpaper b`       | background | all edges | no          | the picture, as a cover surface                  |
| `bingux-wallpaper desktop` | background | all edges | yes         | nothing: one transparent pixel stretched over it |

No surface reserves room (`WlrLayershell` `ExclusionMode.Ignore`, `Wallpaper.qml:17`) or takes the keyboard (`:20`). Every
output has all three (`Variants { model: Quickshell.screens }`, `:6-12`); an output that appears gets them after Gnoblin's settle
wait, and one that goes loses them. The QML window was transparent (`:16`), so with no picture the compositor's own background
showed: the layers are clear then, and the plugin draws no picture.

A **cover surface** is what the host makes for a picture over a whole output: a _frame_ at the output's rectangle with `clip`
(so a zoom never spills onto the next output), a _layer_ inside it that the compositor plays opacity and scale on, and one
`buffer` node per _tile_ inside that. A picture inside Gnoblin's limits on a buffer (8192 pixels on a side, 32 MiB) is one tile.
A larger output is cut into tiles of at most 4000 by 2000 pixels, each at full resolution, with edges on multiples of 4
logical pixels. Nothing is made smaller (`design/shell.md`, "Decisions").

## Pictures

| Fact                      | QML                                                                                                                                                             | Plugin                                                                                     |
| ------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------ |
| Source                    | `BinguxPreferences.wallpaperUrl` (`:52`), from `desktop.wallpaper` (`BinguxPreferences.qml:63`)                                                                 | `desktop.wallpaper` of `bingux.toml`, read by `bingux-config` ([`source.rs`])              |
| Fast path                 | absolute path ending `.png`, `.jpg`, `.jpeg`, `.webp`, any case: shown without a check (`:85-91`)                                                               | the same test; a path that does not read leaves the picture on show                        |
| Other values              | `bingux-config wallpaper`: GNOME `picture-uri-dark`, then `picture-uri`; other formats converted by `magick` to a cached PNG (`crates/config/src/wallpaper.rs`) | the same function, `bingux_config::wallpaper_uri`, on the source thread                    |
| Watching                  | the TOML file is watched; a changed path reloads (`:259-266`)                                                                                                   | the source thread looks at the file's time and size twice a second; a changed path reloads |
| A file that does not read | the previous value stays                                                                                                                                        | the same, with a log line                                                                  |
| Decode size               | `ceil(logical * devicePixelRatio)` per side, fixed during an animation (`Wallpaper.qml:57`)                                                                     | the same, in pixels: `ceil(output width * scale)` by `ceil(output height * scale)`         |
| Fit                       | `PreserveAspectCrop`, centred (`:122-144`)                                                                                                                      | scaled by the larger ratio, centred, cropped; Catmull-Rom when it has to resample          |
| Where it runs             | `asynchronous: true`, `retainWhileLoading: true`                                                                                                                | a decode thread; the picture on show stays until the new size is ready                     |
| A change of size or scale | the image decodes again, no fade                                                                                                                                | the same: decoded again at the new size, no fade                                           |

## Motion

The motion that moves a whole layer is played by the compositor on the layer node: a timed write with the QML's curve sampled
(`design/shell.md`).

| What                        | Property | From | To  | Duration | Curve    | When                                 | QML                 |
| --------------------------- | -------- | ---- | --- | -------- | -------- | ------------------------------------ | ------------------- |
| Layer fades in, first show  | opacity  | 0    | 1   | 900 ms   | OutCubic | first picture of an output           | `Wallpaper.qml:166` |
| Layer fades in, a change    | opacity  | 0    | 1   | 600 ms   | OutCubic | any later picture                    | `:166`              |
| Layer zooms out, first show | scale    | 1.06 | 1   | 1100 ms  | OutCubic | first picture of an output           | `:81`, `:173`       |
| A change's scale            | scale    | 1    | 1   | 1100 ms  | OutCubic | not played: it only holds the reveal | `:81`, `:173`       |

- The new layer is raised over the old, which stays fully opaque until the reveal ends (1100 ms after it starts), so no frame
  shows the backdrop (`:78-79`). Then the old layer goes clear and is let go unless it holds what is wanted (`:176-182`).
- A change during a reveal waits for it; the last one wins. A reveal is never cut short (`:96-98`).
- No picture clears both layers at once: opacity 0, scale 1, no fade (`:94-103`).
- A continued session (`BINGUX_CONTINUING=1`) has no zoom on its first show; it fades in over 600 ms (`:76`).
- Reduced motion (`BINGUX_REDUCED_MOTION=1`, Gnoblin's `reduced-motion`, or a renderer with no `program` effects, which is what
  the QML calls software rendering, `Theme.qml:233`): every duration is 0.
- The pivot of a zoom is the node's middle, which is where Gnoblin pivots a node's scale and where `Image.scale` pivots by default.

## Desktop menu

A right press (not release, `Wallpaper.qml:149`) on the bare desktop opens a four-row menu with its top left corner at the
pointer. Left and middle presses do nothing. A press on a window, a bar or any popup never reaches the wallpaper.

| Row                | Program looked for   | Command run                  |
| ------------------ | -------------------- | ---------------------------- |
| Open Terminal      | `xdg-terminal-exec`  | `xdg-terminal-exec`          |
| Bingux Settings    | the Settings program | `bingux-settings`            |
| Display Settings   | the Settings program | `bingux-settings display`    |
| Change Background… | the Settings program | `bingux-settings background` |

The Settings program is `bingux-settings` or what `BINGUX_SETTINGS_BIN` names (`Python.qml`). The QML ran the Settings page
through `application_spawn.py`, which only resets an inherited negative nice; the plugin starts the program through
Gnoblin, which starts it detached.

Choosing a row closes the menu, then looks for the program (`DesktopMenu.qml:50-70`). A missing program is reported: a log
line `bingux-desktop-menu: <title>: <detail>` and a notification (app name Bingux, icon `dialog-error-symbolic`, category
`device.error`, default expiry):

| Row                | Title                            | Detail                                              |
| ------------------ | -------------------------------- | --------------------------------------------------- |
| Open Terminal      | Could not open Terminal          | Install a terminal that provides xdg-terminal-exec. |
| Bingux Settings    | Could not open Bingux Settings   | The Bingux Settings program is not installed.       |
| Display Settings   | Could not open Display Settings  | The Bingux Settings program is not installed.       |
| Change Background… | Could not open Change Background | The Bingux Settings program is not installed.       |

The menu is the shell's menu component (`bingux_ui::desktop::desk_menu`, list layout, compact rows: `design/surfaces/menu.md`),
opened with `show_desk_menu` at `DeskMenuAt::Desktop` through the host's popup backend: a card node over an outside-click catcher
at the overlay band, closed by Escape, an outside press or a row. The keyboard goes to the card while it is open and back after.

Each right click toggles the menu: a right click while the menu is up lands on the catcher and closes it on the release, and the
next one reaches the desktop while that card still fades out and opens the menu at the new place. The catcher takes no input from
the plugin turn that starts the fade (a fading card's catcher lets presses through). The catcher is a node of the plugin, so a
press that the compositor routes before the plugin has handled the release before it still lands on the catcher and opens
nothing; that is one plugin turn, far shorter than the time between two clicks of a person. A right press that reaches the
desktop while the menu is still being opened closes it. The card opens with its corner under the pointer, so a click at the same
place lands on the card's own rectangle, at the corner its rounding cuts away: the host takes a press or release there as an
outside click (`Shell::on_cut_corner`, for every menu card), so the second click at one place closes the menu and the third
opens it again. The small root that asks for the menu is made at the first right press and kept, so the card it drew is kept
between opens too.

The menu goes when another plugin's panel opens (`bingux.panel.opened`; `design/shell.md`, "Decisions"): each output's catcher
dismisses its menu on its next turn, as an outside press does. The desktop menu emits no panel event itself. The QML's
`DesktopMenu` did not close the other panels either, and a press on the bare desktop outside a plugin's card is already an
outside press for that card.

| Fact      | Value                                                                                                                                                                                                                                                          | QML                                                    |
| --------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------ |
| Card      | as wide as its widest label wants and at least 220 px (222 px with Adwaita Sans), 174 px high: four rows of 38 px, 2 px apart, inside 8 px of inset                                                                                                            | `TrayMenu.qml:24-37,221,292`                           |
| Fill      | rgb 48 at 0.8 over the blurred picture; opaque rgb 44 with no blur on a renderer without `program` effects                                                                                                                                                     | `ShellPopup.qml:93`, `Theme.qml:98,101`                |
| Edges     | 20 px corners, a 1 px outline inside the edge (rgb 80 at 0.75), a 1 px stroke outside it (black at 0.5), no shadow                                                                                                                                             | `ShellPopup.qml:94-95`, `PanelOutline.qml:8-27`        |
| Row fill  | the hover fill under the pointer, and on the row the keyboard is on: Down and Up walk the rows and wrap, Enter and Space start the row, Escape closes; nothing is lit on opening                                                                               | `TrayMenu.qml:233,309-328`, `MenuNavigator.qml:75-129` |
| Motion    | the card fades in over 160 ms and out over 120 ms, both out cubic, while it grows from 0.9 about the origin its menu names (its top left corner, as `DesktopMenu` does); none with reduced motion or on a renderer without `program` effects                   | `ShellPopup.qml:121-169`                               |
| Placement | the card's corner is at the pointer; it is kept inside the output with 8 px at the sides, 40 px at the top (the bar and its gap) and 112 px at the bottom (the dock's room and its gap), slides along an edge and never flips to the other side of the pointer | `ShellPopup.qml:243-246`, `DesktopMenu.qml:15-16`      |

The card grows from 0.9 to 1 while it fades in (`ShellPopup.qml:97-98,121-129`). A menu's own request names the origin and the time
and the host scales the card's node about that pivot (`design/motion.md`). A card whose request names none grows about the middle of
its top edge: `card_style` gives the backend `zoom_from`, the host sets the card's `pivot_x` 0.5 and `pivot_y` 0, and the compositor
plays one scale track beside the fade. Closing only fades. The opener's root takes
its transparency from the process's preferences, so a renderer without `program` effects asks bingux-ui for the flat palette once,
before the first menu opens.

## Configuration

`config.kdl` holds `wallpaper { path "..." }` and nothing else. The picture is a Bingux preference (`desktop.wallpaper`);
motion follows Gnoblin's `reduced-motion`. Environment: `BINGUX_REDUCED_MOTION`, `BINGUX_CONTINUING`, `BINGUX_SETTINGS_BIN`.

## Readiness (bsm)

When bsm hosts the session the plugin reports to the bridge as the `wallpaper` component (`docs/bsm/shell-integration.md`,
"Readiness"), through the host's `Ready`. It declares `wallpaper` on each output as soon as the output has a surface
(`mapped: false`) and maps it when the output has nothing left to show (`Stage::settled`): the preferences were read, the
size is known, no reveal runs, and the wanted picture is on a layer or could not be made. With no picture that is as soon as the
preferences are read; a picture that never loads cannot hold the reveal. A mapped output stays mapped through later
crossfades and is withdrawn only when the output goes. A standalone session reports nothing.

## Threads

The plugin's thread paints and answers the compositor. The source thread reads preferences and runs the resolver (which can wait
3 s on `gsettings` and 12 s on `magick`); the decode thread decodes one picture at a time, keeping only the newest request of a
burst. Each answer is posted back to the plugin's thread, which applies it and asks the shell for a turn.

## Differences from the QML that remain

See the list at the top of `tests/desktop/session/test_wallpaper.py`.
