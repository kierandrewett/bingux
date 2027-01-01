# Surface: switcher

The Alt+Tab window chooser: a strip of one card for each window, centred on the output of the focused window, with a live picture
of each window. Letting go of the held modifier focuses the chosen window. It replaces `WindowSwitcher.qml`, `SwitcherHost.qml` and
`SwitcherShell.qml` of the Quickshell shell (file and line numbers below are from `shell/bingux`).

It is one native Gnoblin plugin, `shell/plugins/switcher`: a held-modifier session needs a hook on the compositor's thread (an input
filter), which a native plugin has, so the plugin that draws the strip also owns the chords. The input filter runs on the
compositor's thread for every key and only reads a few atomics and a mutex (`src/keys.rs`); what it decides it posts to the plugin
thread (`src/chords.rs`), where the session, the strip, the pictures and the focus live.

Turn Gnoblin's bundled `window-switcher` (and `window-menu`, `alerts`) off in `config.kdl`, or two of each run.

## Opening and closing

| What                       | Value                                                                                                                                                   | QML                          |
| -------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------- |
| Chords                     | `Alt+Tab`, `Alt+Shift+Tab`, `Super+Tab`, `Super+Shift+Tab`; the session holds Alt or Super                                                              | `WindowSwitcher.qml:380-405` |
| First step                 | the window used before the current one: the second of the history, or the first when no window has the keyboard; the last going backwards; the only one | `:164-187`                   |
| Later steps                | Tab again, Right or Left; wrap                                                                                                                          | `:200-214`                   |
| Use the choice             | the held modifier let go, Return or Enter, a left press on a card                                                                                       | `:413,207,433`               |
| Change nothing             | Escape, a press anywhere else (the host's outside-click catcher; it acts on the press, `dismiss_on_press`)                                              | `:204,437`                   |
| A window closes while open | it leaves the strip; the choice stays on its window; an empty list ends the session                                                                     | `:157-162`                   |
| `showDelay`                | 0 to 500 ms in `bingux/switcher.json`; a tap shorter than it switches with no strip                                                                     | `:301-306,450-467`           |
| `enabled`                  | false leaves the chords unbound                                                                                                                         | `:379`                       |
| History                    | Gnoblin's focus history (the only list: most recently focused first, windows that never had the keyboard after them)                                    | `:118-163`                   |

## Geometry

One popup of the host at the overlay band, centred on the focused window's output, no reserved room, no keyboard. Numbers are
`switcher_layout` in `crates/ui/src/desktop/switcher.rs`:

- Wrap width `max(240, round(0.4 x output width) - 16)`, 496 with no output (`:45`).
- Picture frame: 120 px tall at the window's aspect, at most 320 wide and at most the wrap width less 16; 16:9 for a window with no size (`:241-252`).
- Card: `max(124, picture width + 16)` by `picture height + 44`; 8 px padding, a 24 px header, 4 px between header and picture (`:253-258,593-600`).
- Cards go in order into rows that wrap at the wrap width; rows are centred on each other, 4 px apart; the strip is the widest row and the rows plus 8 px on every side (`:259-300,531-532`).
- So the strip's width is what the windows' shapes make it: three 16:9 windows (or windows that report no size) are three 213 px pictures,
  229 px cards and a 711 px strip at 1920 px; three windows of 1000 x 640 are 188 px pictures and a 636 px strip.

## Look

- Strip: `DeskPaint::Overlay` fill, radius 20, a 1 px inner outline, a 1 px black stroke outside it, three shadow layers and a backdrop blur on a GPU renderer; flat, opaque and without shadow or blur on the software one (`:523-542`). The host draws these as node effects (`PopupChrome::overlay`, `bingux_shell_host::embed::chrome_look`).
- The strip's shadow is the popup shadow, the same `PopupShadow.qml` layers as every card with the same node conversion
  (`token_shadow`); the QML gives the strip no shadow of its own, so none is set per surface.
- Selection plate: `DeskPaint::Hover`, radius 12, opacity 0 to 1 over 80 ms out cubic, only while the strip is shown and motion is on (`:570-592`). The QML passes a `selectedColor` that never draws; the port does not either.
- Header: the application's 24 px icon, 8 px gap, the window's title (or the application's name) in 14 px text, cut with an ellipsis (`:597-627`).
- Picture frame: radius 5 on `DeskPaint::Background`, with a `view` node of the window over it, cropped to the window's size and clipped to the frame's corners (`:629-654`). The application's icon at 36 px and 30 % opacity stands in only when the window reports no size.
- Fade: the strip is whole at once and fades out over 100 ms out cubic; instant under reduced motion (`BINGUX_REDUCED_MOTION=1`, the compositor's `reduced-motion`, or a renderer with no program effects) (`:102-117`).
- What a card says is known before the strip shows: the plugin looks a window's application up (its entry's name and its icon's file) when the window comes or changes its application, on the lookup thread, so the first strip finds each card's title and the file of its icon. The icon's image still loads asynchronously (`ImageViewer`, `icons::off_thread`), so the very first picture of an application's first strip may show an empty icon tile for a few frames; titles are in the first picture. A card whose application is not known yet (a window a moment old) shows the generic icon and the window's title and takes the application's when the answer arrives.
- One root draws every strip, so a second Alt+Tab finds its tree laid out and its text shaped. The newest strip owns the root: a strip that is still fading out keeps the picture it had, and the new strip's buffer is drawn whole in its first frame (`EmbedContent::resize`), so a strip shown again for the same windows is not drawn without its headers.

## Panels

When the strip is shown the plugin emits `bingux.panel.opened` with `switcher`, and `bingux.panel.closed` when the session ends
(`shell.qml:256-257` closed every other panel and the dock's menus when the strip showed). It closes the strip, as Escape does,
when another plugin's panel opens (`bingux_shell_host::panels::listen`; `design/shell.md`, "Decisions").

## Differences from the QML that remain

- The pictures are live `view` nodes of the windows, not PNG captures requested one at a time: they are current, sharp at the output's scale, and need no cache, so `previewPump`, `warmPreview` and the 30 s cache have no counterpart.
- The window order is Gnoblin's focus history, not `order.json`: the compositor keeps it for the whole session, so the plugin has nothing to persist.
- Every key but Tab and the modifiers is taken while the strip is open, as a modal session did; a key whose press was taken has its release taken too.
- The icon pixels under a badge are cut out when the renderer has effects (`SwitcherCard::effects`, `AppIcon.qml:67-100`); the flat palette has no effects, as the QML's software rendering has none. The cut under the count is as wide as the count's drawn text (measured with the label's own style, at least the 12 px circle), and the dock's tiles cut their icons with the same `badge_cut` (`desktop/badge.rs`).
- The application's name and icon come from a lookup by id, then by case and by the last part of the id, then by an entry whose `StartupWMClass` is the id apart from its case (`heuristicLookup`), then by an entry whose id or name matches.
- A window that reports no size (its first buffer is not there yet) has the application's icon on its card and no `view` node; the plugin lays the strip out again when a window's width or height changes, so the picture comes as soon as the window has a size. The QML's PNG captures had no such wait.

## Badges

The sound badge and the notification count on a card's icon are the QML's (`AppIcon.qml:29-34`, `MediaMatch.js`), from
`shell/plugins/switcher/src/badges.rs`:

The sound badge is in the colour of the application's icon with the ink that reads on it (`AppIcon.qml:124-125`: `accentColor` and
`accentForeground` of `IconAccent`), as the dock's is (`bingux_ui::desktop::icon_accent`); the desktop's accent shows until the icon has
been read. A press outside the strip closes it on the press, as `ShellPopup.qml:177-181` does (`PopupSpec::dismiss_on_press`).

- Sound: the lists of `bingux-audio-meter` (`BINGUX_AUDIO_METER` names another program), which prints one JSON array of the
  playing streams per line. One meter serves the session: the dock reads the same lists, and whichever of the two plugins starts
  first runs the meter and tells the other (`design/shell.md`, "The audio meter"; `bingux_shell_host::sound`). With the dock
  turned off the switcher runs it. A stream belongs to the application it names by `application.id`, else by the program that
  plays it, else by its name.
- Notifications: the sum of `unread` of every sender in the notifications plugin's answer (`bingux.notifications.apps`, asked for
  when the switcher starts and again on each `bingux.notifications.changed`; `design/shell.md`, "Notifications") that names the
  application by desktop entry, or, with none, by exactly its name. The plugin owns the history: this one never reads
  `history.json`, and with no notifications plugin the cards show no count.
- An application is known by its window's application id, its entry's id and its entry's `StartupWMClass`.

The dock shows the same two answers on its tiles, from the same two sources: the shared meter for the sound and the notifications
plugin's export for the counts (`bingux_shell_host::notifications::follow` is the reader's half of that exchange).

## Chords

A chord is matched by the keysym the keymap gives the key with the modifiers down. On a US layout Shift+Tab is `ISO_Left_Tab`,
and `Alt+Shift+Tab` never fires there (found with a real virtual keyboard in the session test; Gnoblin's bundled switcher binds
the same spelling), so the plugin binds `Alt+Shift+ISO_Left_Tab` as well as `Alt+Shift+Tab`, and the same with Super.

## Tests

`tests/desktop/session/test_switcher.py` runs the plugin in a headless Gnoblin with the bundled `window-switcher`,
`window-menu` and `alerts` off, and three terminals that fill their windows with one colour each. Input is a virtual keyboard that
holds Alt between commands (`tests/lib/virtual-keyboard.c`) and the virtual pointer. It covers: Alt+Tab through the input filter opening a
session; live `view` nodes of the windows in the strip, following a window that changes colour; the first step, Tab, Shift+Tab
and the wrap; the plate; release focusing the chosen window; Return; Escape; a press outside; a press on a card; one window and none;
keys taken while open; `showDelay` and `enabled`; the strip appearing whole; the fade ending in nothing; every card's icon and title in the
first picture of the strip (titles; icons once settled), the first time, again for the same windows and while the last strip fades (desktop entries with icon files
of one flat colour); the order of the cards after real clicks, after Alt+Tab itself, quick taps, a window that closed and a window that opened.

Remaining differences (besides the list above):

- With no window holding the keyboard (a shell popup has it), the first forward step chooses the first window of the history, not the second as `WindowSwitcher.qml:174` does: the owner asked for the previous window first, and with nothing focused the most recently used window is the previous one, which index 1 would skip. Deliberate, decided with the owner's E3 report.

- Under the software renderer a `view` of a window is drawn about gamma 2.2 darker than the window (a 38, 69, 235 window is 5, 15,
  212 in its card). The gles renderer draws it exactly. `test_the_pictures_are_the_windows_own_colours` is a strict `xfail` there.
- A 100 ms fade is shorter than a screen capture, so the test reads that the strip ends in nothing and never comes back lighter, not
  its duration.

## Status

Written and run in sessions: everything above. Not done: pixel parity shots against the reference, removing the QML, snap assist
(needs window-drag events), pad help, the sticky row.
