# Component: the shell menu

Every menu of the Bingux shell is one component, `bingux_ui::desktop::desk_menu`: the desktop's right-click menu, the dock's
app, folder, point and window-action menus, the tray menus and the window menu. This page is what the QML does, with file and
line numbers of the revision in `shell/bingux` (`ShellPopup.qml`, `TrayMenu.qml`, `DockAppMenu.qml` and what they use). The
component's own numbers are cited back to these lines in its doc comments and read back from rendered frames in
`crates/ui/src/desktop/tests.rs`. Surfaces adopt the component; this page and the component do not port any surface's rows.

## What the menus are made of

| Menu                    | File                       | Built on     | Rows                                                                                 |
| ----------------------- | -------------------------- | ------------ | ------------------------------------------------------------------------------------ |
| Tray menu (dbusmenu)    | `TrayMenu.qml`             | `ShellPopup` | the item's `QsMenu` entries: text, enabled, separator, check state, children         |
| Desktop menu            | `DesktopMenu.qml:8-23`     | `TrayMenu`   | `actions`: four plain rows, `compactRows: true`                                      |
| Window menu             | `WindowMenu.qml:1-227`     | `TrayMenu`   | `actions`: plain, disabled, checked rows and separators, `compactRows: true`         |
| Dock point menus (base) | `DockPointMenu.qml:1-43`   | `TrayMenu`   | `actions`, `row()` and `separator()` helpers, 80 ms open, origin top left            |
| Dock window-action menu | `DockWindowMenu.qml:1-127` | point menu   | disabled notice rows, plain rows, separators                                         |
| Dock folder menu        | `DockFolderMenu.qml:1-20`  | point menu   | Open, Rename, Change colour, separator, Ungroup                                      |
| Dock app menu           | `DockAppMenu.qml:1-481`    | `ShellPopup` | its own column: media, notifications, plain rows, sections, window rows with buttons |

Tailscale's node menu (`TailscalePage.qml:90-107`) is a `TrayMenu` with `actions` and a `hostItem`; it is the same component.

## The card (`ShellPopup.qml`)

| Fact                 | Value                                                                                                                                                                                                     | Source                                                 |
| -------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------ |
| Fill                 | `Theme.popupSurface`: rgb 48 at 0.8 (`#303030` at 80 %) in the GPU look                                                                                                                                   | `ShellPopup.qml:93`, `Theme.qml:98,101`                |
| Fill, flat look      | the same colour composed over rgb 27: opaque (`flatSurfaces`, software rendering)                                                                                                                         | `Theme.qml:82,101`                                     |
| Inner edge           | 1 px `Theme.outline` (rgb 80 at 0.75; flat: composed over the popup surface), inside the card                                                                                                             | `ShellPopup.qml:94,266-267`, `Theme.qml:124`           |
| Outer edge           | 1 px `Theme.panelOuterOutline` (black at 0.5; flat `#0b0b0b`), outside, radius + 1                                                                                                                        | `PanelOutline.qml:8-27`, `Theme.qml:121`               |
| Corner radius        | `Theme.cardRadius` 20                                                                                                                                                                                     | `ShellPopup.qml:95`, `Theme.qml:158`                   |
| Inset of the content | `Theme.gap` 8 on every side (a menu overrides the card's 16)                                                                                                                                              | `TrayMenu.qml:36`, `DockAppMenu.qml:36`                |
| Radius of a row      | `Theme.insetRadius(20, 8)` = 12 (`contentRadius`)                                                                                                                                                         | `ShellPopup.qml:106`, `Theme.qml:89`                   |
| Shadow               | none in the QML: `windowShadow` is false and no menu sets it. The compositor's popup policy draws any shadow (`PopupShadow.qml:10-34` is the policy's default list, used only when `windowShadow` is set) | `ShellPopup.qml:11,272`                                |
| Backdrop             | the compositor blurs behind the card, masked by `cornerRadius`; off in software rendering                                                                                                                 | `ShellPopup.qml:222-226`, `BackgroundEffect.qml:12-16` |
| Content is clipped   | `body` clips to the card minus its inset                                                                                                                                                                  | `ShellPopup.qml:278-287`                               |
| Pointer              | the card takes every press (an empty `MouseArea`) so none reaches the dismiss catcher                                                                                                                     | `ShellPopup.qml:248-250`                               |

The popup is a layer surface in the overlay layer, namespace `gnoblin-shell-popup`, anchored to all four edges, with keyboard
focus `Exclusive` while a menu is visible (`:184-192`). Its input region is the whole output while the menu is interactive: a
full-screen `MouseArea` takes a press of any button outside the card and closes the menu (`:173-181`, `:199-217`); `dismissOnOutsideClick` turns that off for a moment after a window row's close button (`DockAppMenu.qml:73-78,243-245`,
350 ms). Escape closes the menu from the window's content item (`:219`).

## Rows of a tray-style menu (`TrayMenu.qml`)

| Fact               | Value                                                                                                                                               | Source                                |
| ------------------ | --------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------- |
| Row height         | 38; a separator row is 9                                                                                                                            | `TrayMenu.qml:221`                    |
| Space between rows | 2 (`ListView.spacing`)                                                                                                                              | `:292,302`                            |
| Row padding        | 12 left and right; 10 when `compactRows`                                                                                                            | `:224-225`                            |
| Row layout         | a row of items 8 apart (`Theme.gap`): check column, label, compact tick, arrow                                                                      | `:242-269`                            |
| Check column       | not compact: an 18 px wide `Text` "✓" in the accent colour when checked, an empty 18 px when not (every row keeps the column)                       | `:245-250`                            |
| Check, compact     | no column; a 14 px `object-select-symbolic` icon in the accent colour after the label, only on a checked row                                        | `:260-265`                            |
| Label              | `Theme.fontSize` 14, `Theme.fontFamily`, `Theme.text`; `Theme.muted` when the row is disabled; plain text, `&x` mnemonics read as `x`; elided right | `:223,251-259,99`                     |
| Submenu arrow      | a `Text` "›" in `Theme.muted` at the row's end, default font; empty on a row with no children                                                       | `:266-269`                            |
| Separator          | a 9 px row; a 1 px line centred, 12 px shorter than the row (6 px each side), `Theme.outline`                                                       | `:235-240`                            |
| Hover fill         | `Theme.hover` (rgb 107, 107, 112 at 0.34) on an enabled row under the pointer; radius `contentRadius`                                               | `:233`, `Theme.qml:109`               |
| Pressed fill       | `Theme.pressed` (rgb 133, 133, 138 at 0.46) while the button is down                                                                                | `:233`, `Theme.qml:110`               |
| Keyboard highlight | the hover fill, on the `ListView`'s current row, only while `keyboardNavigation` is on and the list has focus                                       | `:233`                                |
| Focus ring         | none: the row's background draws no border, only a fill                                                                                             | `:231-233`                            |
| Disabled row       | muted label, no hover or press fill, not reachable by the arrows; separators are never reachable                                                    | `:222,256`, `MenuNavigator.qml:46-53` |
| Rows while paging  | every row is disabled for the 160 ms of a page change                                                                                               | `:222`                                |
| Scroll bar         | the default `ScrollBar.vertical` of the list                                                                                                        | `:308`                                |
| Accessible name    | the row's text with mnemonics removed                                                                                                               | `:226`                                |

### Width and height

- Width: the widest label measured at 14 px, plus 18 + 8 + 14 + 16 (the card's inset twice) + 8, rounded up, at least 220 and
  at most 30 % of the screen width (576 when there is no screen) (`TrayMenu.qml:24-35`). The text metrics read every row's
  text, a separator's included, so an empty text is 0 wide.
- Height: the taller of the incoming and outgoing lists' `contentHeight` (rows plus 2 between them) + 16, plus 40 while a
  submenu page shows the Back button (36 + the column's 4), capped at 620 (`:37,276-282`). A list taller than that scrolls.
- Checked against a screenshot of the Quickshell session (GPU look): its tray menu has six rows and two separators:
  6 x 38 + 2 x 9 + 7 x 2 + 16 = 276 px high, and its widest label is narrower than 156 px, so it is 220 px wide.

### Submenus: pages, not cascades

A submenu does not open a second card. The card keeps its place and its width, shows a **Back** button above the list (an
`ActionButton`, 36 px high, full width, radius `contentRadius`, 4 px above the list) and slides the new page in
(`TrayMenu.qml:273-282`, `:162-175`).

| What                            | Value                                                                                                                                                    | Source                            |
| ------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------- |
| Trigger                         | pressing or tapping a row with children, or Right, Enter or Space on it; there is no hover-open                                                          | `:149-154,326-327`                |
| Entering                        | the outgoing page slides to `-direction * progress * width` and fades from 1 to 0; the incoming page starts at `direction * width` and fades from 0 to 1 | `:294-305`                        |
| Direction                       | 1 into a submenu, -1 coming back                                                                                                                         | `:154,111`                        |
| Duration, curve                 | 160 ms `OutCubic`, 0 under reduced motion                                                                                                                | `:193-200`                        |
| Delay before the new rows exist | 24 ms timer, restarted while a native menu has no children yet (up to 40 tries)                                                                          | `:177-191`                        |
| Back                            | the Back button, Left, or the parent's page again; Left on the first page closes the menu                                                                | `:104-112,325`                    |
| After the page lands            | the keyboard highlight is cleared (`focusMenu`)                                                                                                          | `:207`, `MenuNavigator.qml:55-66` |
| The card's height during a page | follows the taller page; no animation of its own                                                                                                         | `:37`                             |

### Keys (`MenuNavigator.qml`, `TrayMenu.qml:309-328`)

| Key                | Does                                                                                                                                     | Source                                            |
| ------------------ | ---------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------- |
| Down               | the next enabled row below the current one, wrapping from the last to the first; from no row, the first; turns the keyboard highlight on | `MenuNavigator.qml:75-101,110-113`                |
| Up                 | the previous enabled row, wrapping; from no row, the last                                                                                | `MenuNavigator.qml:114-117`                       |
| Enter, Space       | activates the current row (a row with children opens its page); nothing when there is none                                               | `MenuNavigator.qml:103-107,118-125`               |
| Escape             | closes the whole menu, even from a submenu page                                                                                          | `MenuNavigator.qml:126-129`, `TrayMenu.qml:91`    |
| Left               | Back: one page, or closes the menu from the first page                                                                                   | `TrayMenu.qml:325`                                |
| Right              | opens the page of the current row when it has children                                                                                   | `:326-327`                                        |
| Home, End, letters | not handled: the QML has no Home, End or type-ahead                                                                                      |                                                   |
| On opening         | the list takes the keyboard with nothing highlighted; the first Up or Down starts the highlight                                          | `TrayMenu.qml:48-52`, `MenuNavigator.qml:55-66`   |
| A click            | clears the keyboard highlight, then activates                                                                                            | `TrayMenu.qml:227-230`, `MenuNavigator.qml:68-73` |

A row that runs an action runs it, then the menu closes (`TrayMenu.qml:155-159`). The pointer's hover and the keyboard's
highlight are separate: both can show at once on two rows.

## How each menu shows the keyboard

Every menu keeps two things apart: where the keyboard is (`MenuNavigator.keyboardNavigation`, set by the first Up or Down
and cleared by `focusMenu()` and `pointerActivate()`, `MenuNavigator.qml:55-73,80`) and how a row draws it. The menus draw it
in two ways, and no menu draws both.

| Menu                                                                                                                                                                                                                                          | Keyboard treatment                                                                                                                                                                                                                    | Source                                          |
| --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------- |
| Tray menu, and every menu built on `TrayMenu` (desktop `DesktopMenu.qml:8`, window `WindowMenu.qml:3`, dock point `DockPointMenu.qml:5`, dock folder `DockFolderMenu.qml:4`, dock window actions `DockWindowMenu.qml:4`, Tailscale node menu) | the `ListView`'s current row takes the hover fill (`Theme.hover`), only while `keyboardNavigation` is on, the list has focus and the row is enabled; no border, no ring. The pointer's own fill shows on another row at the same time | `TrayMenu.qml:233`                              |
| Dock app menu, action row                                                                                                                                                                                                                     | a 2 px `Theme.accent` border inside the row, radius `contentRadius`, when `keyboardNavigation` is on and the row has active focus; the fill stays transparent unless the pointer is over it                                           | `DockAppMenu.qml:292`, `ActionButton.qml:34-38` |
| Dock app menu, "⋯" button                                                                                                                                                                                                                     | the same 2 px `Theme.accent` border on the button's own background (radius `ActionButton.cornerRadius`), when `keyboardNavigation` is on and the button has active focus; the row is not ringed while its button is                   | `DockAppMenu.qml:337-342`                       |
| Dock app menu, "×" button                                                                                                                                                                                                                     | the same                                                                                                                                                                                                                              | `DockAppMenu.qml:372-377`                       |

`DesktopMenu.qml`, `DockFolderMenu.qml`, `DockPointMenu.qml`, `DockWindowMenu.qml` and `WindowMenu.qml` contain no focus code of
their own: they are `TrayMenu` rows (`actions` arrays), so they take the list treatment. `MenuNavigator.qml` draws nothing; it
only sets `keyboardNavigation`, the current index and the active focus the two treatments read (`:55-101`).

The component takes the treatment from its layout: `MenuLayout::List` (the default) lights the row with the hover fill,
`MenuLayout::Stack` (`.stack()`) draws the accent border on the row or button, as above. Because a lit row has no ring node,
`focus-ring-check` cannot find it by class: a lit row or button carries the `focus::ring_check::marker` child that names its
treatment (`Drawn::Fill` or `Drawn::Border`), and the check then measures the node and fails when it does not paint it.
The pixel tests in `crates/ui/src/desktop/tests.rs` read a lit and an unlit row at 1x and 2x.

## Rows of the dock app menu (`DockAppMenu.qml`)

The app menu is a `ShellPopup` with its own column (`:98-267`), not a list. Its width is 320 when the app has a media player
or notifications and 280 otherwise (`:39`); the card's inset is 8 (`:36`); the column's rows are 2 apart (`:105`) and it
scrolls inside `PopupScroll` when the card is capped (`:89-97`, `PopupScroll.qml:1-23`: no sideways room, an 8 px indicator 2 px
from the edge, only when the content is taller than the card).

| Row                  | Look                                                                                                                                                                                 | Source                           |
| -------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | -------------------------------- |
| Action row           | an `ActionButton`, flat, 38 px high, 12 px padding left, 12 right (4 when it has buttons), radius `contentRadius`, content in a row 8 apart                                          | `:270-293,295-299`               |
| Icon                 | the app's icon at `Theme.iconSize` 16, before the label, when the row has one                                                                                                        | `:300-305`                       |
| Loading              | a 16 px accent spinner in place of the icon; the label is muted                                                                                                                      | `:306-313,316`                   |
| Selected window      | accent ink and `Font.Medium` on the window that is active (or the last active while no window is)                                                                                    | `:233,316,320`                   |
| Label                | 14 px, `Theme.text`, elided right                                                                                                                                                    | `:314-324`                       |
| Fill                 | transparent; `Theme.hover` under the pointer; `Theme.pressed` while down (the `ActionButton`'s)                                                                                      | `ActionButton.qml:36`            |
| Keyboard focus       | a 2 px accent line inside the row (`showFocusRing`), only while the keyboard has been used and the row has focus; the arrows move focus row to row                                   | `:292`, `ActionButton.qml:37-38` |
| Disabled             | the `ActionButton` ignores the pointer; the label keeps its colour; not reachable by the arrows                                                                                      | `:166,222`                       |
| "⋯" button           | 28 x 28, radius `ActionButton.cornerRadius` (8), a 16 px "⋯" in `Theme.text`; hover `Theme.pressed`, down `lighter(Theme.pressed, 1.2)`; 2 px accent line when it has keyboard focus | `:325-359`                       |
| "×" button           | the same box with a 22 px "×"; while closing, a 22 px spinner in place of the glyph; the row keeps it for 10 s at most                                                               | `:360-408,436-442`               |
| Section header       | a muted 12 px `DemiBold` label, 12 px in from each side, bottom aligned; the row is the text's height + 4                                                                            | `:444-465`                       |
| Separator            | an 8 px row with a 1 px `Theme.outline` line at 0.8 opacity, 12 px in from each side                                                                                                 | `:466-480`                       |
| Media, notifications | whole-width custom content (`MediaControls`, `DockNotifications`), not rows: the app menu holds them above the rows                                                                  | `:132-163`                       |

Order of the app menu: media, separator, notifications, separator (8 x presence), Pin or Unpin, Launch new, separator and the
app's name as a section, the app's desktop actions, separator, the "Open windows" section, one row per window and a Loading row
(`:132-266`). The component draws any such list; which rows exist is the surface's.

Keys of the app menu: the `MenuNavigator` handles Down, Up, Enter, Space and Escape (`:80-88,107-127`); Left and Right do
nothing; Tab moves focus along the rows and their buttons (`activeFocusOnTab`, `ActionButton.qml:31`). Opening focuses the
column with no row lit (`:68-70`). Height changes animate: the card's height and width ease 240 ms `OutCubic` while the menu
is visible (`:48-63`).

## Open and close motion

| What                | Property          | From         | To      | Duration | Curve    | When                                                                                  | Source                                                |
| ------------------- | ----------------- | ------------ | ------- | -------- | -------- | ------------------------------------------------------------------------------------- | ----------------------------------------------------- |
| Card opens          | scale of the card | 0.9          | 1       | 160 ms   | OutCubic | the menu becomes visible and was not shown                                            | `ShellPopup.qml:121-129,141-157`, `Theme.qml:239,241` |
| Card opens          | card opacity      | 0            | 1       | 160 ms   | OutCubic | the same                                                                              | `:150-156`                                            |
| Card closes         | card opacity      | where it is  | 0       | 120 ms   | OutCubic | the menu is hidden                                                                    | `:158-169`, `Theme.qml:240`                           |
| Point menu opens    | the same two      | 0.9, 0       | 1, 1    | 80 ms    | OutCubic | `openMotion: 80` of `DockPointMenu`, `WindowMenu`; every open resets the scale to 0.9 | `DockPointMenu.qml:18-21`, `WindowMenu.qml:14-20`     |
| A page of a submenu | x and opacity     | see above    |         | 160 ms   | OutCubic | a row with children is activated, or Back                                             | `TrayMenu.qml:193-200`                                |
| The app menu's size | height, width     | the old size | the new | 240 ms   | OutCubic | rows appear or go while the menu shows                                                | `DockAppMenu.qml:48-63`                               |

- The scale is about `(revealOriginX, revealOriginY)` in the card's own coordinates: the top middle (`card.width / 2, 0`) by
  default (`ShellPopup.qml:97-98`), the top left for the point menus and the window menu (`DockPointMenu.qml:19-20`,
  `WindowMenu.qml:14-15`), the bottom middle for the app menu (`revealOriginY: popupHeight`, `DockAppMenu.qml:45`).
- Closing does not scale: only the opacity falls, and the card keeps whatever scale it had.
- A menu reopened while its card is still retained keeps the scale and opacity it has and runs to 1 from there (`:121-129`).
- Reduced motion (`BINGUX_REDUCED_MOTION=1` or software rendering, `Theme.qml:233`): every duration is 0 and the card is whole at
  once.
- The compositor may own the fade: `PopupTransitions` reads Gnoblin's `layer-animation-policy` for the namespace, and only the
  shadow list is taken from it in the QML (`PopupShadow.qml:10`). The 120 ms exit matches the policy's fade
  (`PopupTransitions.qml:15-17`).

## Placement and clamps

`ShellPopup` places the card from its anchor and clamps it (`ShellPopup.qml:48-91,243-246`):

| Fact                      | Value                                                                                                                                                                                               |
| ------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Left and right            | at least `Theme.gap` 8 from each side of the output (from the bar window's margins when the popup is in a layer surface)                                                                            |
| Top                       | no higher than `popupSafeTop` = bar height 32 + 8 = 40                                                                                                                                              |
| Bottom                    | no lower than `popupDockSafeBottom` = height - `dockExclusiveHeight` (88 + 2 x 8 = 104) - 8 = `height - 112`; the app menu sets it to the real dock top                                             |
| Tallest card              | the smaller of 80 % of the output and the room on its side of the anchor; `TrayMenu` also caps at 620                                                                                               |
| Widest card               | the output's width minus 16                                                                                                                                                                         |
| Pixel grid                | `x` and `y` are rounded                                                                                                                                                                             |
| Anchored (tray)           | the card's right edge on the anchor's right edge (`AlignRight`), 8 px below the anchor's bottom; above it when the bar is at the bottom                                                             |
| At a point (desktop menu) | `preferredX/Y` = the pointer, then the clamps: a menu near the edge slides, it does not flip (`DesktopMenu.qml:15-16`)                                                                              |
| At a point (dock, window) | one pixel right of and below the pointer; when the card would pass `width - 1` or `height - 1`, one pixel left of and above it (`DockPointMenu.qml:12-16`, `WindowMenu.qml:22-31`); then the clamps |
| The app menu              | centred on its tile (`dock.margins.left + dockCentreX - width / 2`), 8 px above the dock's top (`DockAppMenu.qml:40-44`)                                                                            |

The 1 px gap keeps the pointer outside the card, so a click at the same spot after the menu opens cannot land on a row.

## Tokens the menus read

`Theme.popupSurface`, `outline`, `panelOuterOutline`, `hover`, `pressed`, `text`, `muted`, `accent`, `elevated` (the back
button's resting fill), `cardRadius` 20, `gap` 8, `padding` 12, `spaceSmall` 4, `iconSize` 16, `fontSize` 14, `fontSmall` 12,
`fontFamily`, `popupOpenMotion` 160, `popupCloseMotion` 120, `popupInitialScale` 0.9, `reducedMotion`, `flatSurfaces`
(`Theme.qml:82-241`). The QML has no light scheme; the component's light colours are the derived ones of `DeskPaint`.

## Not in the QML, not added

Home and End, type-ahead, a hover-opened cascade and a shadow drawn by the QML's own tree. The dock's window-action menu leaves
out Move and Resize (`DockWindowMenu.qml:35-37`); the compositor's window menu has them (`WindowMenu.qml:83-91`). Which rows exist
is each surface's; the Gnoblin calls behind them (`window.begin_move`, `begin_resize`, sticky, the monitor list) are the
surfaces' to wire.
