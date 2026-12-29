# Control Centre

The plugin `shell/plugins/control-centre` is the quick-settings card of the desktop and the pages behind it. It ports
`ControlCentre*.qml`, `SystemIndicators`, `AudioLevel`, `ControlRow`, `ControlSwitch`, `SessionPower` and the helpers
of `shell/bingux`. The first half of this page records the facts of the QML with their lines; "Plugin" at the end
records how the port is wired, what is done and what is blocked.

Source: `shell/bingux`. `ControlCentre.qml` is abbreviated CC, `ControlCentreOverview.qml` Ov, `ControlCentreExtras.qml` Ex,
`ControlCentreDetails.qml` Det, `ControlCentreServices.qml` Svc.

Measurements come from the reference captures at 1920 by 1080 and scale 1 (`gpu` is the translucent look, `flat` the opaque
software look); values read off a capture are within 2 px of the number given.

## 0. Findings that affect the port

1. **There is no layout editor.** `DesktopEditing.editor` is never assigned anywhere in the repo. `DesktopEditing.active` is therefore always false. `docs/desktop-customisation.md:10` says "There is currently no desktop layout editor." The editing code paths are dead today: `BarSpace.editing`, `NativeGroup.Layout.minimumWidth/Height`, `Battery.visible … || DesktopEditing.active` (Ov:87-88, 264) and `WidgetPreview`/`ControlGroupPreview`. "Customise controls…" is only the page of five visibility switches (Ex:274-288). The saved `controlLayout`/`layout` placement system is still read and honoured (§5.8, §7).
2. **Two reference shots are mislabelled.**
    - `gpu/07-control-centre-sound-click.png` actually shows the Bluetooth page, and it is identical to `07-control-centre-page-bluetooth.png`.
    - `ctl controls page sound` fails because the page name is `audio` (`ShellCommands.qml:152`).
    - There is no reference image of the Sound page, the VPN page, the Power mode page or the Customise page.
3. **No reference motion exists.** `anim-popup-controls-open/` and `-close/` show no popup, per INDEX.md.
4. **Scheme handling.** `Theme` has no light palette. The only scheme-dependent token is the accent (`Theme.qml:288-293`). Every surface colour is the dark palette in both schemes. "Both schemes" therefore means two accents, plus the flat palette for software rendering (§3.1).

## 1. Purpose, open and close, process

**Purpose.** Quick settings and session controls, opened from the top-bar cluster pill. It has six areas:

- a header (account, battery, settings, power, lock);
- output and microphone volume;
- network, Bluetooth, VPN, Do Not Disturb, Night Light, power-mode and Keep Awake tiles;
- the media card;
- "Customise controls…";
- detail pages: network, bluetooth, audio, display, vpn, power, customise, session (power options).

A related popup, the system monitors, is anchored to the bar's CPU/RAM pill (§5.9). `design/shell.md:39` assigns both to the control-centre plugin.

**Open and close**

| Trigger                                                                                                 | Effect                                                                                           | Source                                               |
| ------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------ | ---------------------------------------------------- |
| Click the cluster pill (`systemPill`, tooltip "Control centre" / "Quick settings and session controls") | Toggles `visible`                                                                                | `shell.qml:1318-1324`, `1310-1317`                   |
| Return or Space on the pill                                                                             | Toggles                                                                                          | `shell.qml:1304-1305`                                |
| Accessible press action                                                                                 | Toggles                                                                                          | `shell.qml:1300`                                     |
| IPC `shell controls`                                                                                    | Toggles                                                                                          | `shell.qml:571-574`                                  |
| IPC `shell panel controls open\|close\|toggle\|status`                                                  | Open, close, toggle, or report state                                                             | `shell.qml:463-509`                                  |
| IPC `shell status`                                                                                      | Reports `controls` open state and `loadedPanels.controls`                                        | `shell.qml:440, 449`                                 |
| `controls page <network\|bluetooth\|audio\|display\|vpn\|power\|customise> [--input]`                   | Opens `openDetail(page, null, input ? "input" : "output")`. `session` is not reachable this way. | `ShellCommands.qml:151-160`, `docs/binguxctl.md:181` |
| Escape                                                                                                  | Closes the popup                                                                                 | `ShellPopup.qml:219`                                 |
| Press outside the card                                                                                  | Closes the popup                                                                                 | `ShellPopup.qml:173-181`                             |
| Opening another panel                                                                                   | Closes this one (`closePanelsExcept`)                                                            | `shell.qml:133-134`                                  |
| Opening this one                                                                                        | Closes the others                                                                                | `shell.qml:592-593`                                  |
| Visible becomes false                                                                                   | `detailOpen=false`, `movedAnchor=null`                                                           | CC:124-132                                           |
| Settings button or "… settings…" rows                                                                   | Spawn Settings, then `visible=false`                                                             | CC:156-161                                           |
| Lock                                                                                                    | Starts the lock, then closes                                                                     | CC:214-225                                           |

**Lazy load.** The popup is built by a `LazyLoader` (`shell.qml:581-595`). It is active when `controlCentreRequested` is set, or when a saved bar layout contains an id matching `/^controls?-/` (`shell.qml:85-90`). The detail pages are built on first use (CC:45-56, 231-268; `active: pagesRequested || detailOpen`).

**Process today.** Quickshell process `desktop`, one QML instance on `topBar.screen` (`shell.qml:588-591`). The metrics popup is a `RetainedPopup` loaded on first use (`shell.qml:597-614`). Backends:

- a Python worker, `control-centre-services.py` (§6);
- `nmcli` processes (Det);
- `systemctl` (ServicesPanel);
- the metrics Unix socket `$XDG_RUNTIME_DIR/bingux/metrics-v1.sock` (`Metrics.qml:20-23`);
- Quickshell PipeWire, Bluetooth, MPRIS and UPower modules.

**Context gating.** In lock, greeter and kiosk contexts only controls with these grants appear: `volume`, `power`, `network`, `doNotDisturb` (`SessionServices.qml:28-48`, Ov:157-167). The capability map is:

| Control      | Capability     |
| ------------ | -------------- |
| `microphone` | `volume`       |
| `volume`     | `volume`       |
| `dnd`        | `doNotDisturb` |
| `battery`    | `power`        |
| `power`      | `power`        |
| `session`    | `power`        |

Everything else uses its own name as the capability. Media is gated by `permitted("media")` (Ov:486).

## 2. Geometry

### 2.1 Window

`ShellPopup` creates a full-output `PanelWindow` (ShellPopup:184-217):

- anchors top, bottom, left and right;
- layer Overlay, namespace `gnoblin-shell-popup`, `exclusionMode: Ignore` (no exclusive zone);
- `keyboardFocus: Exclusive` while visible (`keyboardInteractive: true`, CC:154);
- the window is unmapped 30 s after hiding (`:16-20`; the CC sets `keepWindowAlive: false`, CC:12).

The input mask is the card rectangle plus the rest of the window (the outside-click catcher, `dismissOnOutsideClick: true`, CC:153). It is empty when hidden.

### 2.2 Card

| Item                        | Value                                                                                                                 | Source                        |
| --------------------------- | --------------------------------------------------------------------------------------------------------------------- | ----------------------------- |
| Width                       | `Theme.notificationWidth + contentPadding*2` = 384 + 32 = **416**                                                     | CC:139, Theme:227, :155       |
| Content width               | **384**                                                                                                               | derived                       |
| Padding                     | 16 (`popupPadding`)                                                                                                   | ShellPopup:96, Theme:155      |
| Radius                      | 20 (`cardRadius`); inner radius `insetRadius` = 4                                                                     | ShellPopup:95, 106, Theme:158 |
| Height                      | `ceil(controlsHeight) + 32`                                                                                           | CC:150                        |
| `controlsHeight` (overview) | `min(max(96, controls.implicitHeight), max(0, maximumPopupHeight − 32))`                                              | CC:142                        |
| `controlsHeight` (detail)   | `activeDetailView.implicitHeight`, capped the same way                                                                | CC:142                        |
| `maximumPopupHeight`        | `min(0.8·H, dockSafeBottom − belowAnchorY)`                                                                           | ShellPopup:56                 |
| `dockSafeBottom`            | `H − dockSafeInset − 8`                                                                                               | CC:141                        |
| `dockSafeInset`             | `max(Theme.dockExclusiveHeight, dock.dockTopFromBottom)`                                                              | `shell.qml:589`               |
| `dockExclusiveHeight`       | 88 + 2·8 = **104**                                                                                                    | Theme:213-215                 |
| Preferred x                 | `anchorPosition.x − popupWidth` (right edge of card on right edge of pill); with no anchor, `width − popupWidth − 12` | CC:151                        |
| Preferred y                 | `anchorPosition.y + 8` (pill bottom + `Theme.gap`); with no anchor, `barHeight + gap` = 40                            | CC:152, Theme:153, 159        |
| Final x                     | `round(max(placementLeft+8, min(preferredX, placementRight − w − 8)))`                                                | ShellPopup:243                |
| Final y                     | `round(max(popupSafeTop, min(preferredY, dockSafeBottom − h)))`                                                       | ShellPopup:244                |
| `popupSafeTop`              | 32 + 8 = 40                                                                                                           | ShellPopup:52                 |
| Card width clamp            | `min(popupWidth, placementRight − placementLeft − 16)`                                                                | ShellPopup:245                |
| Card height clamp           | `min(popupHeight, maximumPopupHeight, H − 16)`                                                                        | ShellPopup:246                |

**At 1920×1080:** `maximumPopupHeight = min(864, 968 − 40) = 864`, so `controlsHeight ≤ 832`. Content scrolls beyond that (Flickable, CC:179-193).

**Height animation.** `controlsHeight` animates 180 ms OutCubic, only when `visible && revealScale === 1` (CC:143-149). This is the size change when switching between overview and a detail page. The card does not move. The plugin stands in for `revealScale === 1` with 250 ms since the card was made, and never animates the card's first height: that is the size it appears at, whenever its first layout comes, so a machine slow to lay the card out does not open it by growing it from nothing.

**Anchor override.** When a control is placed elsewhere (`movedAnchor`, set by `openDetail` if the trigger lives in another window, CC:80-86), the popup anchors under that widget. The anchor window is `movedAnchor.barWindow`, or `topBar` if the pill lives in the "control-centre" zone (`shell.qml:587-588`).

**Scale and multiple outputs.** The window follows `screen: topBar.screen` (`shell.qml:591`), one instance, one output. All sizes are logical px. Pixel snapping (`Math.round` on x and y) is the only scale handling. UNKNOWN: behaviour when the bar exists on several outputs. A single bar instance is visible in the QML. UNKNOWN: fractional-scale behaviour, since the shell was captured at 1× only.

### 2.3 Measured, `gpu/07-control-centre.png`

| What                           | Read                        | Expected from QML                                      |
| ------------------------------ | --------------------------- | ------------------------------------------------------ |
| Card left and right            | x ≈ 1455 / 1871             | 416 wide                                               |
| Card top and bottom            | y ≈ 40 / 593 (height ≈ 553) | 40, then 16+32+12+84+12+1+12+196+12+120+12+28+16 = 553 |
| Header icon centre y           | ≈ 72                        | 56 + 16                                                |
| Volume row centre y            | ≈ 118                       | 100 + 18                                               |
| Mic row centre y               | ≈ 165                       | 148 + 18                                               |
| Divider y                      | ≈ 196                       | 196                                                    |
| Tile top                       | ≈ 210                       | 209                                                    |
| Wi-Fi tile bottom              | ≈ 312                       | 313 (104 high)                                         |
| DND tile y                     | ≈ 322 to 405                | 321 to 405 (84 high)                                   |
| Media card                     | ≈ 419 to 535                | 417 to 537 (120 high)                                  |
| "Customise controls…" centre y | ≈ 562                       | 563                                                    |
| Volume slider track            | x ≈ 1520 to 1756 (236 wide) | 384 − 128 − 20 = 236                                   |

Power options page (`gpu/17-power-menu.png`): card x ≈ 1451 to 1865, y 40 to 288 (248 high). That is 16 + 32 + 12 + (4·40 + 3·4) + 16 = 248.

Network page: card height ≈ 343. Bluetooth page: card top ≈ 40, bottom ≈ 412 (the screenshot height is ≈ 372).

**Metrics popup** (`gpu/04-popup-metrics.png`): card x ≈ 1368 to 1887 (520 wide), y 40 to ≈ 680 (640 high, the cap).

### 2.4 Overview inner layout

`ControlCentreOverview` is a one-column `GridLayout` with `rowSpacing: 12`, `columnSpacing: 0` (Ov:49-51). Section order comes from `controlLayout.groups["control-centre"]`, default `controls-header, controls-audio, control-divider, controls-tiles, control-media, control-customise` (ControlLayout.js:31-38). Each section's `Layout.row` is its index in that list, and it is hidden when absent (Ov:85-89).

| Section   | Height            | Notes                                                                   | Source     |
| --------- | ----------------- | ----------------------------------------------------------------------- | ---------- |
| Header    | 32                | `NativeGroup` rows=1, `columnSpacing: 8`, `rowSpacing: 0`               | Ov:213-219 |
| Audio     | 36 + 12 + 36 = 84 | `rowSpacing: 12`; slider rows 36 high                                   | Ov:298-304 |
| Divider   | 1                 |                                                                         | Ov:333-354 |
| Tiles     | see below         | 2-column grid, `columnSpacing: 8`, `rowSpacing: 8`, `uniformCellWidths` | Ov:355-362 |
| Media     | 120               |                                                                         |            |
| Customise | 28                | right-aligned                                                           | Ov:495-520 |
| Error row |                   | `StateMessage` compact, danger; shown when `services.error !== ""`      | Ov:521-529 |

**Tiles.** Each tile is 188 wide ((384 − 8) / 2).

- Heights: network and Bluetooth 104; compact tiles (DND, Night Light) 84 without a subtitle or 96 with one.
- Wide tiles (VPN, power, awake; also DND or Night Light when alone) span both columns and are 56 high.
- Placement uses `controlCell(name)` (Ov:186-212), a 2-column flow in `widgetOrder` with `controlSpan` (Ov:179-185):
    - VPN, power and awake span 2.
    - DND and Night Light span 1 if both are visible, otherwise 2.
    - Awake is appended to the order if missing (Ov:188).
    - A tile is visible only if `controlVisible` is true (Ov:168-178). That requires: permitted in this context, not individually placed elsewhere, `name === "awake" && keepAwake`, or `widgetOrder.includes(name)`; then network and bluetooth are always shown, vpn requires `showVpn`, and the rest require `services.showControl(name)`.

**Empty state.** If `controls.implicitHeight === 0` the card shows `StateMessage` "No controls here" / "Choose which controls appear in Customise." with `fill: true`, icon `preferences-system-symbolic` (CC:170-178). The minimum content height is 96 (CC:142).

**Scrollbar.** Overview scrollbar is 8 px wide at `x = overview.width + 4` (in the right padding), full height (CC:186-193). UNKNOWN: the skin, which is Qt Controls default; see §9.

## 3. Visual spec

### 3.1 Tokens used (`Theme.qml`)

Surfaces are listed as gpu (translucent, blur requested) and flat (`flatSurfaces = softwareRendering`; opaque and flattened).

| Token                                                  | gpu                                   | flat                                                | Line     |
| ------------------------------------------------------ | ------------------------------------- | --------------------------------------------------- | -------- |
| `popupSurface` (card fill)                             | rgba(48,48,48,0.80)                   | **#2c2c2c** (flatten over #1b1b1b)                  | :101     |
| `elevated` (tiles, media card, segmented rail, inputs) | rgba(64,64,69,0.28)                   | **#343436**                                         | :106     |
| `hover`                                                | rgba(107,107,112,0.34)                | **#414143**                                         | :109     |
| `pressed`                                              | rgba(133,133,138,0.46)                | **#555557**                                         | :110     |
| `selection`                                            | accent @ 0.28                         | dark accent: **#3b4c61**; light accent: **#2e4460** | :111     |
| `outline`                                              | rgba(80,80,80,0.75)                   | **#474747**                                         | :124     |
| `panelOuterOutline`                                    | rgba(0,0,0,0.5)                       | **#0b0b0b**                                         | :121     |
| `shellSurface` (art tile)                              | rgba(27,27,27,0.5)                    | ≈ #181818                                           | :100     |
| `controlOffTrack` / `controlOffOutline`                | #3c3c40 / #9b9ba0                     | same                                                | :128-129 |
| `text` / `muted`                                       | #fafafa / #b0b0b0                     | same                                                | :131-132 |
| `danger` / `dangerInk` / `success` / `warning`         | #ff7b63 / #ffad90 / #8ff0a4 / #f9f06b | same                                                | :141-146 |
| `background`                                           | #f5161616                             | #161616                                             | :93      |
| `contentShadow`                                        | rgba(0,0,0,0.34)                      | transparent                                         | :130     |

**Accent** (`accentColorFor`, :276-294). Blue is the default.

| Scheme                      | Rule                            | Blue                      |
| --------------------------- | ------------------------------- | ------------------------- |
| `prefer-dark`               | base lightened 22% toward white | rgb(97,159,234) ≈ #619fea |
| `default` or `prefer-light` | base unchanged                  | rgb(53,132,228) = #3584e4 |

Accent names: blue, teal, green, yellow, orange, red, pink, purple, slate; the base values are at :278-286. The accent follows `gsettings org.gnome.desktop.interface accent-color` and `color-scheme`, kept live by `gsettings monitor` (:350-363).

**Flat mode** (`BINGUX_SOFTWARE_RENDERING=1` or detected llvmpipe, :8-81): all surfaces are opaque, there is no backdrop blur (`BackgroundEffect.enabled: requested && !softwareRendering`, `BackgroundEffect.qml:14`), no layer effects, no decorative shadows, and `reducedMotion` is true, so **every duration below is 0** (:233).

**Fonts.** Family `Theme.fontFamily` = `appearance.font_family` or **Adwaita Sans** (:211). `fontSize` 14, `fontHeading` 16, `fontSmall` 12 (:208-209, 180). Tabular numerals (`tnum`) on the readouts noted below.

**Icons.** `SymbolicIcon` (colourised monochrome SVG via `MultiEffect colorization:1`, `SymbolicIcon.qml:13-25`). The icon files are in `shell/bingux/icons`, resolved through `BinguxIcons.source`.

### 3.2 Card chrome

- Fill `Theme.popupSurface` (ShellPopup:93, 265).
- 1 px border `Theme.outline` (ShellPopup:266-267).
- A sibling `PanelOutline` stroke extends 1 px outside the card: 1 px, `Theme.panelOuterOutline`, radius +1 (PanelOutline.qml:20-27).
- Backdrop blur is requested natively at `cornerRadius` 20 (`ShellPopup:222-226`, via `Bingux.Effects BinguxBackgroundEffect`). Blur radius is UNKNOWN (native plugin, `BackgroundEffectNative.qml`).
- **No QML shadow.** `windowShadow` is false for CC, so `PopupShadow` is not loaded. The soft glow in the gpu screenshots must come from the compositor. UNKNOWN: the compositor shadow parameters.
- The body clips (`clip: true`, ShellPopup:284).

### 3.3 Header (Ov:213-297)

| Element      | Spec                                                                                                                                                                                                                                                    | Source                                                   |
| ------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------- |
| Account      | `IconButton` 32×32, `avatar-default-symbolic` 16 px in `Theme.text`. If `/var/lib/AccountsService/icons/$USER` loads, a 24×24 circular (radius 12) crop replaces it. Click opens Settings "users". Its label is "User account" (no tooltip, below).     | Ov:220-228, 21; IconButton:23-76                         |
| Header space | `BarSpace`, flexible when un-placed: min width 0, max ∞, fillWidth. Its fixed width is `widgetOptions["control-header-space"].width`, default 16.                                                                                                       | Ov:229-251, 239-250                                      |
| Battery      | `BatteryStatus` (IconButton). Visible only if `laptopBatteryAvailable` (or in edit mode). Icon `battery-level-N[-charging]-symbolic` (N = charge rounded to 10, `-charged` icon when fully charged). Label such as "84%". Click opens the "power" page. | Ov:252-272, SystemIndicators:232-254, BatteryStatus:1-24 |
| Settings     | 32×32, `preferences-system-symbolic`, label "Settings"                                                                                                                                                                                                  | Ov:273-280                                               |
| Power        | 32×32, `system-shutdown-symbolic`, label "Power options", opens the "session" page                                                                                                                                                                      | Ov:281-288                                               |
| Lock         | 32×32, `network-wireless-encrypted-symbolic` (a padlock in this theme), label "Lock"                                                                                                                                                                    | Ov:289-296                                               |

All icons are 16 px. The icon colour is `Theme.text`, or `Theme.muted` when disabled (IconButton:51, 58). Order is `controls-header` members: account, header-space, battery, settings, session, lock (ControlLayout.js:39-46). Buttons are visible when `permitted(widgetId.slice(8))` and positioned in the group (Ov:105).

**IconButton states** (IconButton:23-90, ControlCentreButtonSurface):

- Surface is the quiet button surface, radius 8.
- Hover: `Theme.hover` at 0.42 opacity.
- Press: `Theme.pressed` at 0.72.
- Keyboard focus: 1 px `Theme.accent` border.
- `highlighted` adds `Theme.selection` at 0.44.
- Pressed glyph scale 0.88, 80 ms OutCubic.
- **No tooltip in the card.** `IconButton` has a `ShellTooltip` for a hovered or focused button (`IconButton.qml:85-90`; delay 500 ms, 0 while another was up within 1 s, 8 s timeout, `Theme.qml:175-198`; opacity and scale 0.96→1 over 160 ms, `ShellTooltip.qml:12-42`), but the card turns it off on every button it draws: the header actions have `tooltipEnabled: barLayout` (`ControlCentreOverview.qml:109`), the volume rows' mute buttons and chevrons `level.barLayout` (`AudioLevel.qml:40, 130`), the tiles' chevrons `root.barLayout` (`ControlRow.qml:200`), the battery `barLayout` (`BatteryStatus.qml:12`) and the back buttons `false` (`ControlCentreDetails.qml:347`, `ControlCentreExtras.qml:83`). `barLayout` is true only for a control the layout editor has put in the bar, and nothing turns the editor on (§0), so the QML card never shows one. The reference agrees: with the pointer resting on Settings and on the mute button for 2.5 s (and nudged, to be sure it moved) the card draws a hover surface and no bubble (reference session, flat look, 2026-12-21). The bubble itself, for a control in the bar, is `TooltipBubble.qml` (`bingux_ui::desktop::tooltip_bubble`) and belongs to the top bar's page.

### 3.4 Audio rows (AudioLevel.qml; Ov:298-331)

A `RowLayout` with `spacing: 8` and 36 px height.

1. **Mute IconButton**, 32×32.
    - Output icon is `root.indicators.audioIconName()` (muted, low <0.34, medium <0.67, high). Input icon is `audio-input-microphone-symbolic`, with the muted variant `audio-input-microphone-muted-symbolic`. Output uses `audio-volume-muted-symbolic`.
    - `highlighted` when muted.
    - Its label is "Mute volume" or "Unmute volume" (or "microphone" in place of "volume"); there is no tooltip (§3.3).
2. **SeekSlider**, 36 high, fills the width.
    - Track: 6 px high, 8 px when hovered, pressed or focused (120 ms OutCubic), `Theme.outline`, fully rounded.
    - Fill: `Theme.text` normally, `Theme.accent` when interacting, `Theme.muted` when muted or disabled (colour fades 120 ms).
    - Hover preview fill: `Theme.muted` at 0.32 opacity, 120 ms.
    - Over-amplification (>100%, output only, maximum 1.5): the part past `warningFrom: 1` is `#ff737d`; a 2 px marker (`Theme.background`, 0.7 opacity, `trackHeight − 2` high) sits at 100% (SeekSlider:4-9, 116-126).
    - Handle box 20×20; thumb 16 px circle, `Theme.text`, 1 px `Theme.elevated` border; scale 1.3 when hovered or focused, 1.1 when pressed (120 ms OutCubic); focus ring is a 24 px circle with a 1 px accent border (SeekSlider:128-174).
    - Disabled: track and thumb opacity 0.4.
    - `stepSize` 0.05 with snap. Wheel: ±5% per notch, animated 180 ms OutCubic (`mediaActionMotion`), re-armed by a 240 ms timer (AudioLevel:44-111).
    - Cursor: pointing hand.
    - Moving the slider unmutes.
3. **Percent text**, 40 px wide, right-aligned, 12 px `Theme.muted`, `tnum`. Text is `round(volume·100)%`, or "—" when the node is unavailable or not ready.
4. **Chevron IconButton**, 32×32, `go-next-symbolic`, label "Output devices" or "Input devices". It opens the "audio" page on the matching tab (Ov:317, 330).

The microphone slider has `maximum` 1 (no boost). The reference shows "—" and a greyed slider because the null PipeWire device is not "ready" (INDEX.md:42).

### 3.5 Divider

A 1 px rectangle, `Theme.outline` at 0.5 opacity, full width (Ov:333-354).

### 3.6 ControlRow, the shared row and tile

`ControlRow` is an `AbstractButton` (ControlRow.qml:7).

| Variant                    | Properties                                                                                  | Source                              |
| -------------------------- | ------------------------------------------------------------------------------------------- | ----------------------------------- |
| Default row                | height 40, or 56 if `tileSurface` or `leadingBadge` or a subtitle is set                    | :50                                 |
| Tile                       | `tileLayout`: height 104; `compactTile`: 84, or 96 with a subtitle; padding 16 (12 compact) | :50-51, Theme:172-173               |
| Tile surface               | background `Theme.elevated`, radius **12**                                                  | :74-77                              |
| Row surface                | background transparent unless destructive (danger @ 0.10)                                   | :75                                 |
| `leadingBadge` radius      | 10                                                                                          | :77                                 |
| Default radius             | 8                                                                                           | :77                                 |
| Hover, press, focus        | as `ControlCentreButtonSurface` (see §5.1)                                                  | ControlCentreButtonSurface.qml:6-53 |
| `selected` (row, not tile) | `Theme.selection` at 0.44                                                                   | :74                                 |

**Row interior** (a 3-column `GridLayout`, `columnSpacing: 10`):

- **Icon box:** `Layout.leftMargin: 12`, 18×18 (30×30 for `leadingBadge`, radius 10, fill `Theme.selection` if selected else `Theme.elevated`), glyph 18 px.
- **Title/subtitle column:** spacing 1.
    - Title: `MarqueeText` 14 px, weight Normal (Medium for tile and badge), colour `Theme.text`, `Theme.muted` when disabled, `Theme.danger` when destructive.
    - Subtitle: `MarqueeText` 12 px `Theme.muted`.
    - Both scroll only on hover or keyboard focus (§4).
    - When there is no icon, the title gets `leftMargin: 12`.
- **Trailing box:** `rightMargin: Theme.padding` (12), spacing 10.
    - `valueText` in 12 px muted.
    - Secondary action button (`actionLabel`): height 32, width = text + 16, radius 7, 12 px muted; accessible name "<action> <title>".
    - `ControlSwitch` when `toggleVisible`.
    - A 12 px icon when `(navigation && rowInteractive)` or `(selected && !toggle && !navigation)`: `go-next-symbolic` in `Theme.muted` (rotates by `navigationRotation`, 120 ms OutCubic), or `object-select-symbolic` in `Theme.accent`.
    - An `IconButton` 32×32 "go-next" when `navigation && !rowInteractive` (the tile chevron).

**Tile interior** (2-column grid, `columnSpacing` and `rowSpacing` = 8):

- Icon box 24×24, radius 7, glyph 18 px.
- Title/subtitle on row 1 spanning both columns.
- Trailing box in column 1: spacing 4, `rightMargin: 0`, right-aligned and vertically centred.

**Icon colour:** `Theme.danger` if destructive, `Theme.accent` if selected, else `Theme.muted` (:105).

**Interaction model.** `rowInteractive: false` means no hover, no focus, and a passive surface (`focusPolicy: NoFocus`, :29). Only the embedded switch and chevron button take input. Tiles use this.

**Accessibility.** Name is "title, subtitle". Role is Button when interactive, else Grouping (:30, 52). In bar layout it is checkable when it has a toggle.

### 3.7 ControlSwitch (ControlSwitch.qml)

| Property                | Value                                                                                      |
| ----------------------- | ------------------------------------------------------------------------------------------ |
| Implicit size           | 36×30                                                                                      |
| Track                   | 36×20, radius 10, vertically centred                                                       |
| Colour                  | `Theme.accent` when checked, else `Theme.controlOffTrack` (#3c3c40)                        |
| Border                  | 1 px when unchecked or focused: `Theme.text` if focused else `controlOffOutline` (#9b9ba0) |
| Disabled                | opacity 0.45                                                                               |
| Hover                   | white overlay 0.08                                                                         |
| Pressed                 | black overlay 0.16                                                                         |
| Thumb                   | 16×16, radius 8, y = 2                                                                     |
| Thumb x                 | 2 when off, `width − 18` when on                                                           |
| Thumb colour            | white when on, `Theme.text` when off                                                       |
| Thumb size when pressed | width 18 (80 ms OutCubic)                                                                  |
| Thumb x animation       | 100 ms OutCubic                                                                            |

Reference: the Bluetooth tile shows the on state (accent track, thumb at right), and the DND tile shows the off state (grey track with outline).

### 3.8 Tile definitions (Ov:355-473)

| Tile               | Layout                                     | Content                                                                                                                                                                                                                           | Source     |
| ------------------ | ------------------------------------------ | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------- |
| **Network**        | tile, `navigation`, `rowInteractive:false` | Icon from `indicators.networkIconName()`. Title: "Ethernet" if wired, "VPN" if vpn, else "Wi-Fi". Subtitle: "Not connected" (offline), "Unavailable" (unknown), else "Connected". Selected if connected. Chevron opens "network". | Ov:363-376 |
| **Bluetooth**      | tile, switch + chevron                     | Icon `bluetooth-active-symbolic`, title "Bluetooth", subtitle "On", "Off" or "Unavailable". Disabled if no adapter. Switch toggles `adapter.enabled`. Chevron opens "bluetooth".                                                  | Ov:377-393 |
| **VPN**            | wide (not tile layout), `tileSurface`      | Icon `network-vpn-symbolic`, subtitle: connected names joined by ", " or "Disconnected". Selected if any connected. Chevron opens "vpn".                                                                                          | Ov:394-407 |
| **Do Not Disturb** | compact tile, switch                       | Icon `notifications-disabled-symbolic`, title "Do Not Disturb", subtitle "". Switch enabled if `state.dndAvailable && !busy`. Toggle action: `{kind:"dnd", enabled: !doNotDisturb}`.                                              | Ov:408-425 |
| **Night Light**    | compact tile, switch                       | Icon `night-light-symbolic`. Subtitle: "Unavailable", or "Scheduled" if enabled but not active, else "". Toggle action: `{kind:"nightLight"}`.                                                                                    | Ov:426-443 |
| **Power mode**     | wide, chevron                              | Icon `power-profile-balanced-symbolic` (always this glyph). Subtitle: "Unavailable", "Power Saver", "Performance" or "Balanced". Disabled when unavailable. Opens "power".                                                        | Ov:444-457 |
| **Keep Awake**     | wide, switch                               | Icon `display-brightness-symbolic`, subtitle "Until sign out" when on, else "". Switch enabled if `awakeAvailable`.                                                                                                               | Ov:458-472 |

**Visibility defaults** (Svc:41-48): vpn true, dnd true, nightLight false, power false, awake false. Network and Bluetooth are always shown. VPN additionally needs at least one VPN row (Ov:41).

Each tile also has a bar tooltip (editing only, never reached today).

Reference: gpu and flat 07-control-centre show Wi-Fi and Bluetooth tiles in 2 columns and DND spanning both. In the flat set, tile surfaces are visible as opaque #343436 cards. In the gpu set they are barely distinguishable, since `elevated` is 28% alpha.

### 3.9 Media card (ControlCentreMedia → MediaControls, compact, Ov:474-493)

`ControlCentreMedia` sets `compact: true`, `cornerRadius: 16`, `player: null` (ControlCentreMedia.qml:4-9).

| Element             | Spec                                                                                                                                                                                                 | Source                          |
| ------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------- |
| Card                | `Theme.menuWidgetBackground` (= `elevated`), radius **16**                                                                                                                                           | MediaControls:150-158           |
| Card height         | `contents.implicitHeight + 24 + expandedArtSpace + playerSelectorHeight` = **120** (no player)                                                                                                       | :34                             |
| Margins             | 12 on all sides                                                                                                                                                                                      | :281-282                        |
| Art tile            | 48×48, radius `insetRadius(16,4)` = 12, fill `shellSurface`. Placeholder when no art (`AlbumArtwork`). Click toggles an expanded square art (animated 280 ms InOutCubic, size = content width − 24). | :104, 222-259                   |
| Title               | `MarqueeText` 14 px (compact) DemiBold `Theme.text`: track title, else player identity, else "Not Playing"                                                                                           | :315-325                        |
| Artist/identity     | 12 px muted, elide: artist, else identity, else "Music and audio"                                                                                                                                    | :326-335                        |
| Seek slider         | `SeekSlider` 36 high, accent; shown only when the player reports position and length                                                                                                                 | :338-442                        |
| Transport row       | Elapsed button (left, fill) · Previous · Play/Pause · Next · Total (right, fill)                                                                                                                     | :443-558                        |
| Transport buttons   | 40×40 circles (`controlHeight + gap`), radius 20, glyph 16 px                                                                                                                                        | :561-671                        |
| Previous/next glyph | `media-skip-backward/forward-symbolic`, or `media-seek-backward/forward-symbolic` with labels "Back 10 seconds" / "Forward 10 seconds" when `MediaMatch.prefersSeeking`                              | :498-499, 532-533               |
| Play/Pause          | primary: fill `Theme.accent`, hover +16% toward white, press +8%; glyph `PlayPauseGlyph` 24 px in `Theme.background`; focus ring `Theme.text`                                                        | :507-528, 107-108, 119, 645-669 |
| Disabled buttons    | opacity 0.4                                                                                                                                                                                          | :649                            |
| Time labels         | `RollingNumber`, 12 px muted, roll duration 320 ms                                                                                                                                                   | :477-486, 546-557               |
| Player selector     | Shown only with more than one player: a 32 px row (previous/next buttons, app icon 16 px, identity 12 px, "n / N" muted) plus 8 px gap                                                               | :14-15, 159-221                 |

Reference: the media card matches this exactly (art placeholder, "Not Playing", "Music and audio", prev/next muted, play blue at 0.4 opacity, as disabled).

### 3.10 "Customise controls…" (Ov:495-520)

`ActionButton`, `flat`, height 28, right-aligned.

- Text "Customise controls…"; its icon is `pencil-symbolic` but is not drawn in the reference (the card face uses `presentation.showIcon`, which is false in native mode, `DesktopLayout.presentation(…, nativeIcon=barLayout=false, nativeText=true)`, Ov:512; DesktopLayout.js:104-119).
- Text 14 px `Theme.text`, horizontal padding 12.
- Corner radius 8 (`insetRadius(20,12)`).
- Hover `Theme.hover`, press `Theme.pressed`.
- Active-focus ring is 2 px `Theme.accent`.
- Click opens the customise page.

Measured: text right edge x ≈ 1840, centre y ≈ 563.

### 3.11 Detail pages (Det.qml; common frame at 333-608)

`detailLayout` is a `ColumnLayout`, `spacing: 12`, filling the card body.

**Header row** (spacing 8): back `IconButton` 32×32 (`go-previous-symbolic`, tooltip off, label "Back to Control Centre"), a title, and a switch on the right for Wi-Fi and Bluetooth.

- Title: 16 px, **DemiBold**, `Theme.text`. Titles are "Network", "Bluetooth", "Sound", "Display" (:350-357).
- The Extras title is 16 px **Medium** and reads "Tailscale" (Tailscale open), "VPN", "Power mode", "Power options", else "Customise controls" (Ex:86-93). The weight difference is as written in the QML.
- Switch: `ControlSwitch`, `controlBluetoothPower` (:358-366) and `controlWifiPower` (:367-375).

**Audio page extras:**

- A `SegmentedControl` (options "output", "input", labelled "Output" and "Input") above (:377-384). It is 32 high, radius 9 (`buttonRadius 7 + 2`), `Theme.elevated`, inner margin 4, spacing 4, segment radius 7, checked segment `Theme.hover`. Text is 12 px, `Theme.text` when selected, else muted (SegmentedControl:4-70).
- An `AudioLevel` for the default sink (label "Output", max 1.5) or source (label "Microphone", max 1) (:385-398).

**Device list** (`deviceList` Flickable, `Layout.fillHeight`, preferredHeight = sections + 8):

- Sections are 12 apart (:437-441).
- Top and bottom edge fades: a 16 px top and 20 px bottom gradient mask, applied only when scrollable and not software-rendered (:303-329, 409-419).
- Scrollbar is 8 px wide, outside the list at `x = list.right + 4`, an AsNeeded thumb 4 px wide, radius 2, `Theme.muted` (`Theme.text` when pressed), opacity 0.8 when scrollable (:421-436).

**`DetailSection`** (:613-636): a 12 px **Medium** `Theme.muted` title with `leftMargin: 4`, `topMargin: 2`, 4 px below, then rows spaced 2.

**Footer:** a 1 px separator (`Theme.outline` at 0.4) and a navigation `ControlRow` with no icon and a trailing chevron: "Network settings…", "Bluetooth settings…", "Sound settings…" or "Display settings…" (:595-607). Clicking spawns Settings with panel `network`, `bluetooth`, `sound` (for the audio page) or `display`.

**`EmptyMessage`** is a compact `StateMessage` (§3.12). For the empty network list it shows a spinner (`loading`) plus text.

**Page-specific content**

| Page      | Content                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                               | Source            |
| --------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------- |
| network   | "Connected" section: `ConnectionEntry` (`leadingBadge`, tile surface, selected, action button "Disconnect", not focusable). "Wi-Fi networks" section: nearby networks as rows with signal icon (`network-wireless-signal-excellent/good/ok/weak-symbolic` for >75 / >50 / >25 / else), subtitle "Open network" or "Secured · <security>", chevron; click opens Network settings (it does not join). "Saved networks": non-connected physical connections as rows with a chevron (click connects). Messages: "Wi-Fi is off" row with "Turn on" action; "Looking for networks…" (spinner) / "No other networks nearby"; "Loading connections…"; "No active network connection" (`network-offline-symbolic`). Error line in danger tone. | :442-504, 637-659 |
| bluetooth | "Bluetooth is off" or "Bluetooth is unavailable" message; "My devices" (paired or connected, connected first; "Connecting…", "Disconnecting…" or "Connected" subtitle; click toggles connect; "No paired devices"); "Nearby devices" with a Search row ("Search for devices" / "Searching…" / "Stop searching", icon `view-refresh-symbolic` or `process-stop-symbolic`), unpaired devices with a "Pair…" action (opens Bluetooth settings), and "Searching for devices…" / "No nearby devices found". Device icon from `bluetoothIcon()`.                                                                                                                                                                                            | :505-561          |
| audio     | Section "Play sound through" or "Use microphone"; rows list PipeWire sinks or sources (title `description                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                             |                   | name`, selected if default, icon `audio-speakers-symbolic`or`audio-input-microphone-symbolic`); "No output devices" / "No microphones". | :562-583 |
| display   | One message "Adjust brightness, resolution and connected screens in Display settings." Reachable only through IPC.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    | :584-587          |

**Reference** (`gpu/07-control-centre-page-network.png`):

- Header: back chevron at x ≈ 1486, "Network" bold, switch on at right.
- Wi-Fi section: a spinner and "Looking for networks…".
- Saved networks: Home Network with a Wi-Fi glyph and chevron.
- Below: a faint "No active network connection" with an offline glyph.
- A separator, then "Network settings…" and a chevron.

Bluetooth reference shows: switch on, "My devices" with "No paired devices", "Nearby devices" with a "Stop searching" row (a filled-circle stop glyph) and Keyboard and Headphones rows each with a "Pair…" action.

**Extras pages** (Ex): the same frame plus:

- **vpn**: rows per VPN (icon `network-vpn-symbolic`, `rowInteractive:false`, switch; Tailscale also has a chevron to its page). "Connection details" row (`network-wired-symbolic`, chevron rotates 90° when open, subtitle "Checking public connection…" / the IP / "Show current IP, provider and region"). Expanded card: `Theme.elevated`, radius 10, 1 px `Theme.outline`, margins 8, padding 10, rows "Current IP", "ISP / Provider", "Country / Region" in 12 px, label muted, value text right-aligned, with a danger `StateMessage` on error and "Looking up public connection…" while busy (Ex:151-250). "No VPN connections" / "Add one in Network settings." when empty (Ex:251-258).
- **power**: one row per `state.power.profiles` (`Power Saver`, `Balanced`, `Performance`, icon `power-profile-<id>-symbolic`, selected shows the accent tick, disabled while busy) (Ex:259-273).
- **customise**: help text (12 px muted, wrapped) "Choose the controls to show. Adding a control does not turn it on."; one switch row for each choice: VPN, Do Not Disturb, Night Light, Power mode, Keep Awake. Subtitle "Unavailable on this device" when unavailable. The switch is enabled if available or already shown (Ex:95-103, 12-43, 274-288).
- **session**: `SessionPower` (§5.6).
- Footer (vpn and power pages only): separator and "Network settings…" or "Power settings…" (Ex:310-324).
- `controlsError` `StateMessage` (Ex:303-309).

**Row IDs** (for tests): `controlVpn_<id>`, `controlPower_<profile>`, `controlOption_<id>`, `controlVpnPublicNetwork*` (Ex:134, 153, 164, 200-232, 263, 278).

### 3.12 StateMessage (StateMessage.qml)

- Compact form: leading glyph (16 px), left-aligned, `inset` 12.
    - Title 13 px, Normal; `Theme.muted` when neutral, `Theme.text` otherwise.
    - Detail 12 px muted.
    - Optional `ActionButton`.
- Full form: centred, glyph 28 px, `inset` 20, title 14 px DemiBold, detail 12 px.
- Tone colours: danger `Theme.danger` with `dialog-error-symbolic`; warning `dialog-warning-symbolic`; success `object-select-symbolic`.
- Loading shows `PreviewSpinner`: 2 px ring at 0.2 opacity plus a quarter-ring arc, radius `w/2 − 3`, rotating 850 ms per turn, fade 180 ms (`PreviewSpinner.qml`). Reduced motion: no rotation, no fade.

## 4. Animations

All durations are 0 when `Theme.reducedMotion` (env `BINGUX_REDUCED_MOTION=1`, or software rendering). Reduced motion is stated per row only where behaviour differs.

| #   | What                                 | Property                                                                                 | From → to                                                                          | Duration, easing                                                                                                   | Trigger                                                                                                                                | Interruption                                                                            | Source                                                                                                                                                                                        |
| --- | ------------------------------------ | ---------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------ | -------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 1   | Popup open                           | `revealScale`, card `opacity`                                                            | 0.9 → 1, 0 → 1; origin (card centre x, top y)                                      | 160 ms OutCubic (`popupOpenMotion`)                                                                                | `visible` true                                                                                                                         | `reveal.stop()`; restarts from current values. If still retained the card is not reset. | ShellPopup:112-157, Theme:239-241                                                                                                                                                             |
| 2   | Popup close                          | card `opacity`                                                                           | current → 0                                                                        | 120 ms OutCubic (`popupCloseMotion`), no scale                                                                     | `visible` false                                                                                                                        | `dismiss.stop()` on next change; `retained=false` on finish                             | ShellPopup:158-169                                                                                                                                                                            |
| 2b  | Compositor fade                      |                                                                                          |                                                                                    |                                                                                                                    | If the compositor advertises `layer-animation-policy` with an exit "fade", 120 ms, ease-out-cubic, matching `PopupTransitions.matches` |                                                                                         | PopupTransitions:16-21 (the compositor fade is applied separately). UNKNOWN whether QML opacity is also animated then; `SurfaceFade` makes the card a layer while fading (SurfaceFade:10-16). |
| 3   | Height change                        | `controlsHeight`                                                                         | current → target                                                                   | 180 ms OutCubic                                                                                                    | content or detail page size changes while shown and settled                                                                            | retargets                                                                               | CC:143-149                                                                                                                                                                                    |
| 4   | Detail slide                         | `detailProgress`                                                                         | 0 ↔ 1                                                                              | 160 ms OutCubic                                                                                                    | `detailOpen`                                                                                                                           | retargets from current value                                                            | CC:69-75                                                                                                                                                                                      |
| 4a  | Overview during slide                | `opacity`, `transform`                                                                   | `1 − p`, x = `−12·p`                                                               | tied to #4                                                                                                         |                                                                                                                                        | overview `visible: p < 1`, `enabled: !detailOpen`                                       | CC:194-199                                                                                                                                                                                    |
| 4b  | Detail page during slide             | `opacity`, `x`                                                                           | `p`, `(1 − p)·12`                                                                  | tied to #4                                                                                                         |                                                                                                                                        | `visible: p > 0 && page kind`; `enabled: detailOpen && page kind`                       | CC:234, 241-244, 252-260                                                                                                                                                                      |
| 5   | Switch thumb                         | `x`, `width`                                                                             | 2 ↔ 18+; 16 → 18                                                                   | 100 ms OutCubic; 80 ms OutCubic                                                                                    | toggled, pressed                                                                                                                       |                                                                                         | ControlSwitch:40-52                                                                                                                                                                           |
| 6   | Hover, press, selected, focus layers |                                                                                          |                                                                                    | **immediate** by design                                                                                            |                                                                                                                                        |                                                                                         | ControlCentreButtonSurface:3-5                                                                                                                                                                |
| 7   | IconButton press                     | `scale`                                                                                  | 1 → 0.88                                                                           | 80 ms OutCubic                                                                                                     | press                                                                                                                                  |                                                                                         | IconButton:39-45                                                                                                                                                                              |
| 8   | Slider                               | track `height` 6→8, thumb `scale` 1→1.3/1.1, thumb opacity, fill colour, preview opacity |                                                                                    | 120 ms OutCubic (`Theme.motion`)                                                                                   | hover, press, focus                                                                                                                    |                                                                                         | SeekSlider:40-172                                                                                                                                                                             |
| 8b  | Volume wheel                         | `value`                                                                                  | → new value                                                                        | 180 ms OutCubic, guarded by a 240 ms timer; only when the wheel is active and not pressed                          | wheel                                                                                                                                  | cancelled on press, disable, node change                                                | AudioLevel:59-85                                                                                                                                                                              |
| 9   | Row chevron rotation                 | `rotation`                                                                               |                                                                                    | 120 ms OutCubic                                                                                                    | `navigationRotation` changes (the public-network row 0 ↔ 90°)                                                                          |                                                                                         | ControlRow:186-191, Ex:159                                                                                                                                                                    |
| 10  | Title scroll                         | `MarqueeText.offset`                                                                     | 0 → `textWidth + 32`, then reset                                                   | linear at 32 px/s (min 1000 ms), then 800 ms pause, infinite; starts 500 ms after active (hover or keyboard focus) | width, text, `active` changes reset it; with reduced motion it does not run                                                            |                                                                                         | MarqueeText:23-64                                                                                                                                                                             |
| 11  | Media artwork expand                 | `artExpansion`                                                                           | 0 ↔ 1                                                                              | 280 ms InOutCubic                                                                                                  | art click                                                                                                                              |                                                                                         | MediaControls:109-114                                                                                                                                                                         |
| 12  | Transport glyph swap                 | `iconOpacity`, `iconOffset`                                                              | fade to 0 while moving 4 px, swap, then back                                       | 90 ms out + 90 ms in (`mediaActionMotion` 180 / 2)                                                                 | prev or next click                                                                                                                     | stop on icon change                                                                     | MediaControls:577-623, Theme:221                                                                                                                                                              |
| 13  | Rolling numbers                      | glyph `progress`                                                                         | 0 → 1                                                                              | `duration` (140 default; 320 for media times) OutCubic; digits only; direction by value change                     | text change                                                                                                                            | queued, one at a time                                                                   | RollingNumber:33-142                                                                                                                                                                          |
| 14  | Playhead                             | `playheadFrame`                                                                          | per frame                                                                          | `FrameAnimation` while menu active, playing, not seeking; with reduced motion a 1 s timer                          |                                                                                                                                        |                                                                                         | MediaControls:139-148                                                                                                                                                                         |
| 15  | Spinner                              | rotation                                                                                 | 0 → 360                                                                            | 850 ms linear, infinite; opacity fade 180 ms                                                                       | `loading`                                                                                                                              |                                                                                         | PreviewSpinner                                                                                                                                                                                |
| 16  | Metrics tab underline                | `opacity`                                                                                | 0 ↔ 1                                                                              | 120 ms                                                                                                             | tab change                                                                                                                             |                                                                                         | SystemPerformance:62-66                                                                                                                                                                       |
| 17  | Session power                        | `blackout`                                                                               | 0 → 1 (300 ms InOutCubic) + 50 ms pause + request; recover 1 → 0 (180 ms OutCubic) | see §5.6                                                                                                           |                                                                                                                                        | cancel stops fade-out (if the request has not run)                                      | SessionPower:93-125                                                                                                                                                                           |
| 18  | Tooltips                             | opacity, scale 0.96 → 1                                                                  |                                                                                    | 160 ms OutCubic                                                                                                    | hover                                                                                                                                  | not in the card (§3.3)                                                                  | ShellTooltip                                                                                                                                                                                  |

## 5. Interactions and states

### 5.1 Pointer, focus, keyboard

- **Row, tile and button states:** hover 0.42 × `Theme.hover`, press 0.72 × `Theme.pressed`, selected 0.44 × `Theme.selection`, keyboard focus a 1 px `Theme.accent` border inside the surface. Layers apply only when `control.enabled`. Disabled controls skip hover and press (ControlCentreButtonSurface:25-52).
- **Tab order:** natural `StrongFocus` for interactive controls. Tiles (`rowInteractive:false`) are skipped, but their switch and chevron take focus.
- **Detail page:** Left or Escape calls `backRequested` (Det:155-156). In Extras, Escape or Left goes back one level (Tailscale → VPN → overview, Ex:52-57, 70-71).
- **Popup:** Escape closes (ShellPopup:219).
- **Focus handoff:** opening a page from the keyboard (trigger has `visualFocus`) sets `pendingDetailFocus`. A 16 ms timer then focuses the back button with `TabFocusReason` once the page is visible (CC:92, 96-104). Closing returns focus to the original trigger if the page was keyboard-navigated (`keyboardNavigation = back.visualFocus`, CC:105-123).
- **Popup keyboard focus:** `contentItem.forceActiveFocus()` on open (ShellPopup:130-131).
- **Volume slider** keyboard: Qt `Slider` steps 0.05.
- **Wheel:** over the slider only (±5% per notch, trackpad-aware). Not over the popup generally. The overview Flickable scrolls by wheel or drag when content exceeds the height (`StopAtBounds`).
- **Context menus:** none on the control centre itself. The popup swallows native context menus (ShellPopup:233-234).

### 5.2 Buttons

| Control              | Action                                                              | Calls                                                                                                                                                                  |
| -------------------- | ------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Account              | `settings("users")`                                                 | Spawns `Python.python Python.applicationSpawn -- Python.settings users`; closes the popup. Guarded by `SessionServices.allows("settings")` (CC:156-161)                |
| Settings             | `settings("")`                                                      | same, no panel                                                                                                                                                         |
| Lock                 | `lockRequested`                                                     | `bingux-lock` detached (standalone) or `BsmSession.request("lock",{notify:true})` (integrated, `BsmMode.integrated`); guarded by `allows("lock")`; closes (CC:214-225) |
| Power                | `openDetail("session", button)`                                     | page "session"                                                                                                                                                         |
| Battery              | `openDetail("power", button)`                                       | page "power"                                                                                                                                                           |
| Volume mute          | toggle `node.audio.muted`                                           | PipeWire                                                                                                                                                               |
| Volume chevron       | `openDetail("audio", …, "output")`                                  |                                                                                                                                                                        |
| Mic chevron          | `openDetail("audio", …, "input")`                                   |                                                                                                                                                                        |
| Network tile chevron | `openDetail("network")`                                             |                                                                                                                                                                        |
| Bluetooth tile       | switch toggles `adapter.enabled`; chevron `openDetail("bluetooth")` | Quickshell.Bluetooth                                                                                                                                                   |
| VPN tile             | `openDetail("vpn")`                                                 |                                                                                                                                                                        |
| DND, Night Light     | `services.action({kind, enabled})`                                  | Python worker → GSettings                                                                                                                                              |
| Power-mode tile      | `openDetail("power")`                                               |                                                                                                                                                                        |
| Keep Awake           | `services.toggleAwake()`                                            | inhibitor process (§6.3)                                                                                                                                               |
| Customise            | `openDetail("customise")`                                           |                                                                                                                                                                        |

`openDetail` from a trigger in another window re-anchors the popup under it and shows it (CC:80-86).

### 5.3 States

- **Busy.** While `services.busy` (a worker action in flight), the DND and Night Light switches and the power-profile rows are disabled; the VPN switches also require `services.ready`.
- **Worker unavailable.** If the worker exits, `ready` and `busy` are cleared, `error = "Desktop controls are unavailable."`, and a restart is scheduled in 5 s (Svc:160-172). The error shows as the `controlsError` message in the overview and extras (Ov:521-529, Ex:303-309). Actions are ignored while `!ready` (Svc:72-80).
- **Unavailable features:**
    - No Bluetooth adapter: tile disabled, subtitle "Unavailable".
    - `dndAvailable` false: switch disabled.
    - Night Light unavailable: subtitle "Unavailable", switch disabled.
    - Power unavailable: tile disabled, subtitle "Unavailable".
    - No battery: the header button is hidden.
    - No default sink: slider disabled, "—" readout.
    - No media player: card shows "Not Playing", buttons disabled.
- **Loading:** network page spinner states (§3.11); Wi-Fi radio busy shows "Turning on Wi-Fi…" with the action "Turning on…".
- **Errors on pages:** `errorText` danger message at the bottom of the device list (Det:588-592). Texts:
    - "Could not load connections. Open Network settings to manage them."
    - "Could not change this connection. Open Network settings to check it."
    - "Wi-Fi is off. Turn it on before connecting."
    - "Saved connection not found; refresh the network list".
    - "Could not enable Wi-Fi. Check Network settings."
    - "Could not disable Wi-Fi."
    - "Could not read the Wi-Fi radio state."
- **Timeouts:**
    - Network refresh every 10 s while the page is active (Det:197-202).
    - Command-started Bluetooth discovery ends after 30 s (Det:49-53).
    - Services worker polls every 4 s while monitoring (`tick`, py:482-488, `GLib.timeout_add_seconds(4)`).
    - `SystemIndicators` polls `nmcli device` every 5 s with `timeout 2s` (SystemIndicators:171-197).
    - Network connect waits `--wait 10`; VPN worker commands have a 12 s timeout.

### 5.4 Overview wiring: layout-driven placement

Every control can be "placed" (moved) into a bar zone, the dock or the sidebar through `desktop.layout`. The overview reparents the item (`parent: placed ? widgetLayout.hostFor(item) : <group>`), and the popup re-anchors under it when opened. A placed item takes the bar presentation (`barLayout`, `barStyle`, 32 px height) rather than the card one. This system exists in QML but is not user-editable (§0). Defaults place nothing.

### 5.5 Presentation overrides

`DesktopLayout.presentation(desktop, id, container, label, icon, nativeIcon, nativeText, parentContainer)` (DesktopLayout.js:104-119) decides icon and text visibility from `widgetOptions[id]` (`display`: native / icons / text / icons+text / inherit, `label`, `icon`) and `containers[container].display`. In the card, `native` shows icon and no text for header buttons and audio, and icon + text for tiles and media. Reproduce only if the plugin supports saved layouts.

### 5.6 Session power page (SessionPower.qml)

**List step.** Four `ControlRow`s (40 high, chevron, `navigation`):

| Row       | Icon                           |
| --------- | ------------------------------ |
| Suspend   | `weather-clear-night-symbolic` |
| Log Out   | `system-log-out-symbolic`      |
| Restart   | `system-reboot-symbolic`       |
| Shut Down | `system-shutdown-symbolic`     |

In integrated mode a fifth row, "Switch User" (`system-switch-user-symbolic`), is appended (`:21`). Spacing between rows is 4.

**Confirm step**, entered by clicking a row (:205-208):

- Heading "<Action>?" in 16 px Medium.
- Body 12 px muted, wrapped: "Your session will remain open." for suspend and switch-user, else "Save your work before continuing."
- An action row with the action's title and icon, `destructive` for Log Out, Restart and Shut Down (the glyph and title go `Theme.danger` and the row gets a danger tint at 0.10 alpha), disabled while busy.
- A "Cancel" row (`window-close-symbolic`), never greyed.
- In integrated mode a phase label `BsmSession.phaseLabel + "…"` while busy.
- A `powerError` message (danger).

**Execute** (:58-76): refused if `!selected`, busy or `!SessionServices.allows("power")`.

- Integrated: `BsmSession.request(pending)`; on false the error is "Power options are not available. Try again in a moment." The result is followed through `BsmSession.finished` (:185-196).
- Standalone: the compositor's `gnoblin.session` method `suspend`, `logout`, `reboot` or `poweroff`, called through the SDK (`Host::call_verb_with`; the QML ran `gnoblinctl session <verb>`, :72, a form the pinned Gnoblin's `gnoblinctl` does not have). The black overlay fades in over 300 ms InOutCubic, then a 50 ms pause, then the request runs. The recovery timer is 10 s. When the compositor refuses the call, or it cannot go out, the error is "Could not complete this request. Try again." and the overlay is restored (fade-in 180 ms OutCubic). After success of a suspend the recovery timer is 1.5 s.
- The black overlay is one Overlay-layer `PanelWindow` per screen: namespace `bingux-session-fade`, no keyboard focus, empty input mask, exclusion Ignore (:132-159).

The step state resets when the page is hidden, unless busy (:54-57).

**Reference:** `gpu/17-power-menu.png` and flat match the list step. In the gpu shot a foreign window's controls show through (the screenshot catches GTK demo content behind; the card is translucent with no blur, so the card's lower portion shows the window beneath). The confirm step, the busy and error states, and the overlay have no reference shot.

### 5.7 VPN / Tailscale page

Opened by the VPN row's chevron (`navigation: modelData.id === "tailscale"`, Ex:141-142).

`TailscalePage` (`implicitHeight: 560`, loaded when open):

- **Tabs** (`SegmentedControl`): "Devices", "Exit nodes", "Settings".
- **Connection row:** icon `network-vpn-symbolic`, title "Connected" (or `service.subtitle` / "Unavailable"), subtitle "N of M tailnet devices online" on the devices tab, switch `toggleLabel` "Tailscale connection" (enabled when `services.ready && !busy && canToggle`, TailscalePage:156-173). Hidden on the exit tab.
- **Current exit row** (exit tab, height 48): "Direct connection" or the exit label; subtitle "Tailscale is disconnected" / "Current exit node" / "Exit node is offline" / "Choose a location to use an exit node"; the action "Stop using" sets `pendingExit = {id:""}`.
- **Search field** (`FilterField`, 36 high, radius 7, search icon 14 px at x=10, clear button; placeholder "Search name or address" / "Search location or server"). Down arrow moves focus into the table.
- **Source segmented** (exit tab, only when provider nodes exist): "All", "My devices", "VPN locations".
- **`DataTable`**: devices columns Name / Address / State / OS, row height 34, widths `[max(136, w−210), 126, 84, 80]`, header 34 with sort buttons; exit rows 56 high with a country flag (Noto Color Emoji, 22 px) or a `computer-symbolic` fallback, label "City, Country", sub-label "provider · host · Offline", "Connected" accent label, and a 16 px radio ring (1 px outline, 8 px accent dot when chosen).
- Sorting, with the exit tab keeping selected, then online, then country, city and name order; right-click or the Menu key opens a `TrayMenu` with "Copy IP address" (feedback "Copied" for 1.8 s).
- **Apply bar** (exit tab, 40 high): status text "Select a location" / label / "Connecting…", "Cancel" and "Connect" or "Disconnect" (`tailscaleApplyExit`).
- **Settings tab:** four switch rows (Tailscale DNS, Subnet routes, Local network access, Block incoming connections), each with its description; a danger message "Could not read Tailscale preferences" / "Check that your account may change Tailscale settings." when the preferences are empty.
- Empty texts: "No matches. Try a different search.", "No exit nodes available", "No tailnet devices available".
- Escape clears `pendingExit`, then the query, then goes back.

No reference shot exists for the VPN or Tailscale page. All of the above is from the QML only.

### 5.8 Preferences-driven placement

See §7. The overview and detail pages do not otherwise vary with context, apart from the session gating in §1.

### 5.9 System monitors popup (SystemMetricsPopup.qml)

**Open and close.**

- Click, Return or Space on the metrics pill calls `showPage(false)`.
- Right-click, Menu key, or Shift+F10 calls `showPage(true)` (the settings page).
- `showPage` toggles closed if the same page is already open, otherwise resets scroll to the top and opens (SystemMetricsPopup:8-16).
- IPC `panel metrics open|close|toggle|status`.

**Geometry.** Anchored to the pill, **horizontally centred** (`anchorAlignment: AlignHCenter`, `shell.qml:601-606`). Width 520, or 336 on the customise page (:18). Height `min(content + 32, min(640, maximumPopupHeight))` (:17-19). Padding is the standard 16. Content scrolls in a `PopupScroll` (8 px scrollbar at the inset, `PopupScroll.qml`).

**Customise page.** Heading "System monitors" (16 px DemiBold). One `ControlRow` per monitor (`rowInteractive:false`, no icon, switch, `valueText` = the live reading in 12 px muted). Rows are:

- Processor
- Memory
- Network receive
- Network send
- CPU temperature
- System load (1m)
- Swap
- Disk reads
- Disk writes

A switch is enabled when the metric is supported (or already on) and, if on, at least 2 are selected (:42-53, SystemMetrics:50-61, 95-97). The preferences are stored in `~/.config/bingux/monitors.ini` (§7).

**Overview page** (`SystemPerformance`, `compact: true`):

- **Tabs:** "Overview", "Processes", "Services" (3 columns, 32 high, 12 px; selected DemiBold `Theme.text` with a 2 px underline the width of the label; hover or focus background `Theme.hover` radius 5; unselected `Theme.muted`). Two columns below 210 px width. Spacing to content 16 (compact) or 24 (SystemPerformance:15, 28-81). In the reference the tab labels sit at y ≈ 71 with "Overview" selected and underlined.
- **Processor block** (`ProcessorDetails`):
    - Header "Processor" 12 px DemiBold, with a 1m/5m segmented control (88×28, radius 4+2) docked at the right of the header.
    - CPU model in 12 px muted, wrapped.
    - A big percentage (`RollingNumber`, 24 px, colour `Theme.usageColor`: ≥95 danger, ≥80 warning, else text) and the clock "N.NN GHz" (18 px, right-aligned if width ≥ 220).
    - "N logical processors · 0–100%" or "Waiting for per-core readings…".
    - Per-core grid: columns = clamp(floor(width/100), 1 to 4), spacing 10/14. Each cell has "CPU n" (10 px muted) and the percentage (10 px, usage colour, `tnum`), above a 54 px `MetricGraph` with a 1 px `Theme.hover` border.
    - Detail rows (12 px; label muted, value right-aligned text): Temperature, Logical processors, Load average ("a / b / c"), Uptime, Kernel.
- **Memory and Swap graphs:** `UsageGraph` (title 12 px muted, minimum 28 high header, 26 px `RollingNumber` coloured by usage, 56 px graph in compact mode with axis labels "0–100%" and "Peak N%", 10 px muted). Memory adds "16G total · 15G available". Swap adds "N swap capacity".
- GPU and Storage (`HardwareDetails`) and the disk and network `TrafficGraph` (72 px graphs with "↓"/"↑" or "R"/"W" 18 px readouts and "1 minute ago / Now" or "5 minutes ago / Now" axis labels).
- The overview grid is 1 column below 500 px width (this popup is 488 wide), 2 columns otherwise.
- **Processes** tab: `HardwareDetails page: processes` → `ProcessTable` (filter, sortable table, multi-select, context menu with Copy PID(s), Pause, Resume, End process(es), Force quit; actions run `Helper.command("process-action", ["--batch", action])`).
- **Services** tab: `ServicesPanel` (User/System scope segmented control, `systemctl list-units --type=service --all --output=json`, refresh every 10 s, table with State column, context menu Start/Stop/Restart through `systemctl --no-ask-password <action> -- <units>`; messages "Could not read services", "Started/Stopped/Restarted <name>", "Could not <action> <name>." with the detail "Changing system services needs administrator permission." for System scope).

**`MetricGraph`** (MetricGraph.qml):

- A Canvas over `History.windowPoints(history, endTime, duration)`.
- Plot inset is 3 px for the detailed variant, 1 px for the bar variant.
- The detailed variant draws horizontal guides at 0%, 50% and 100% in `Theme.barDivider`.
- The primary line has a gradient fill (alpha 0.22 at the top, 0.02 at the bottom); the secondary line is `Theme.muted` with no fill.
- Line width 1.8 (detailed) or 1.3; round joins and caps.
- A head dot, radius 3 or 1.7.
- Gaps over 5 s or invalid samples break the line (`History.segments`).
- Hover (detailed only) snaps to the nearest sample within 2.5 s and draws a 1 px `Theme.muted` vertical line at 0.45 alpha.
- The rate maximum is `2^ceil(log2(max(1024, peak)))`.
- "Collecting history…" (12 px muted) is shown with fewer than 2 points in the detailed variant.
- Default colours: `Theme.accent` for CPU and receive, otherwise `Theme.muted`.

The data comes from `Metrics.qml`, sampled from the metrics socket. History is capped at 300 points over 300 000 ms (MetricsHistory.js:26-29). The record is stale after 5 s (Metrics.qml:19, 251-260).

**Reference:** `gpu/04-popup-metrics.png` shows Overview with Processor 100% (red-coral, ≥95), 3.20 GHz, 8 cores in 2 rows of 4 (the cells read CPU 0/1/4/6/7/8/10/11, from the box's own `cpuCores`), then Temperature "—", Logical processors 8, Load average, Uptime, Kernel, then Memory 1.1G with "16G total · 15G available". The popup is cropped at 640 px; the rest is reachable by scroll. Flat set not inspected. The Processes tab, Services tab, 5m range, customise page, hover inspection and the right-click paths have no reference shots.

## 6. Data and actions

### 6.1 Sources

| Value                             | Source                                                                                                                                                                                                                          |
| --------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Volume (sink), mic (source), mute | `Pipewire.defaultAudioSink` and `defaultAudioSource`, tracked by `PwObjectTracker` (SystemIndicators:84-85, 265-267)                                                                                                            |
| Audio device lists                | `Pipewire.nodes.values` filtered (Det:108, 148)                                                                                                                                                                                 |
| Network state, icon, name         | `nmcli -t -f DEVICE,TYPE,STATE device` every 5 s (`wifi`, `wired`, `vpn` via `tun`, `network`, `offline`, `unknown`), with `timeout 2s` (SystemIndicators:96-197)                                                               |
| Connections                       | `nmcli --terse --escape no --fields UUID,TYPE,NAME,DEVICE connection show` (Det:205)                                                                                                                                            |
| Nearby Wi-Fi                      | `nmcli --terse --escape yes --fields IN-USE,SSID,SIGNAL,SECURITY device wifi list --rescan auto` (Det:280)                                                                                                                      |
| Wi-Fi radio                       | `nmcli --terse --fields WIFI radio` (Det:244)                                                                                                                                                                                   |
| Bluetooth                         | `Quickshell.Bluetooth` (`defaultAdapter`, `devices`, `discovering`) (CC:133, Det:92-107, 149-150)                                                                                                                               |
| Battery                           | `UPower.displayDevice` (`isLaptopBattery`, `percentage`, `state`) (SystemIndicators:87, 94, 232-254)                                                                                                                            |
| Media                             | `Quickshell.Services.Mpris` players: the selected, else the first playing, else the first (CC:136-138)                                                                                                                          |
| DND                               | GSettings `org.gnome.desktop.notifications show-banners` (inverted); writable check (py:287-293)                                                                                                                                |
| Night Light                       | GSettings `org.gnome.settings-daemon.plugins.color night-light-enabled`; active flag from D-Bus `org.gnome.SettingsDaemon.Color NightLightActive` (py:287-310)                                                                  |
| Power profiles                    | D-Bus `org.freedesktop.UPower.PowerProfiles` (or `net.hadess.PowerProfiles`): `ActiveProfile`, `Profiles` (py:20-62)                                                                                                            |
| VPN rows                          | `mullvad status --json`, `tailscale status --json` plus `tailscale debug prefs`, and `nmcli … connection show` filtered to `vpn` and `wireguard`; the NM row `wg-mullvad` is dropped if the Mullvad CLI row exists (py:165-212) |
| Public IP                         | `https://ipapi.co/json/` only if `bingux-config get privacy.public_ip_lookup` is `true` (py:215-265)                                                                                                                            |
| Keep Awake availability           | `gnome-session-inhibit` or `systemd-inhibit` on PATH (py:300-303)                                                                                                                                                               |
| Metrics, hardware                 | `$XDG_RUNTIME_DIR/bingux/metrics-v1.sock` (Metrics.qml)                                                                                                                                                                         |
| Services list                     | `systemctl --user\|--system list-units --type=service --all --output=json --no-pager` (ServicesPanel:30)                                                                                                                        |
| Account image                     | `file:///var/lib/AccountsService/icons/$USER` (Ov:21)                                                                                                                                                                           |

### 6.2 Worker protocol (control-centre-services.py)

Newline-delimited JSON over stdio (started by Svc:126-131, or `$BINGUX_CONTROLS_HELPER`).

| Request                                          | Effect                                                                                                                                                                                                                                                             |
| ------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `{op:"active",value}`                            | Starts or stops polling (every 4 s via `tick`); refreshes immediately when set true                                                                                                                                                                                |
| `{op:"action",kind:"dnd"\|"nightLight",enabled}` | GSettings write; `dnd` writes `show-banners = !enabled`; `Gio.Settings.sync()`                                                                                                                                                                                     |
| `{op:"action",kind:"vpn",id,enabled}`            | `mullvad connect\|disconnect`; `tailscale up\|down`; `nmcli --wait 10 connection up\|down uuid <id[3:]>` (12 s timeout). Only rows with `canToggle` in the last snapshot.                                                                                          |
| `{op:"action",kind:"power",profile}`             | D-Bus `Properties.Set ActiveProfile`, validated against the current profiles                                                                                                                                                                                       |
| `{op:"action",kind:"tailscale",setting,…}`       | `exit-node` (re-validates the peer is online and an exit option, then `tailscale set --exit-node=<ip>`; empty clears) or `accept-dns\|accept-routes\|shields-up\|exit-node-allow-lan-access` → `tailscale set --<name>=<bool>`. Requires Running or Stopped state. |
| `{op:"public-network"}`                          | Runs the lookup in the executor                                                                                                                                                                                                                                    |

Responses: `{ready:true, state}` (first line), `{state}`, `{publicNetwork}`, `{actionDone:true, error}`, `{error}`.

- Errors: only `ValueError` messages pass through; anything else becomes "The service could not complete this change." Generic failures read "The service could not complete the request. Check its settings or permissions."
- A refresh failure gives "Some controls are unavailable."
- A GSettings `changed` signal re-emits the settings state immediately.
- After each action the worker emits `actionDone`, re-emits the settings and refreshes if active.

`Svc.state` is merged with each response (Svc:139-146). `busy` clears on `actionDone` (Svc:154-155).

**Status strings** (py:65-146):

- Mullvad: Connected (with the country: "Connected - <country>"), Connecting, Disconnecting, Disconnected, "Connection error", "Disconnected - traffic blocked", "Unavailable".
- Tailscale: "Private network connected", "Disconnected", "Sign in required", "Unavailable", "Exit node active", "Exit node unavailable".
- A CLI that fails shows "Service unavailable" with `canToggle: false`.

### 6.3 Keep Awake and local state

- `toggleAwake()` flips `keepAwake` if `awakeAvailable` (Svc:89-93). `keepAwake` is **not persisted**.
- A process holds the inhibition while on: `gnome-session-inhibit --inhibit idle:suspend --reason 'Keep Awake from Control Centre' sleep infinity`, or `$BINGUX_SESSION_INHIBIT` in place of the first command, or `systemd-inhibit --what=idle:sleep --who=Bingux --why='Keep awake' --mode=block sleep infinity` (Svc:173-183). If it exits while on: `keepAwake=false` and the error "Keep Awake could not be started."
- Monitoring is active while the popup is visible, while any placed movable widget is placed, or while the bar's status pill is visible: `monitoring = active || statusVisible` (CC:62-66, Svc:10, SystemIndicators:17-22).

## 7. Preferences

Stored in `~/.config/bingux/bingux.toml` via `bingux-config` (`BinguxPreferences.qml:56-60`), under `desktop`:

| Key                                                                                 | Default                                                                                                                                                                                                  | Effect                                                                                                                                                                                                                                        |
| ----------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `desktop.controlCentre`                                                             | `null` → `{vpn:true, dnd:true, nightLight:false, power:false, awake:false}`                                                                                                                              | Which optional tiles show. Written by the Customise page through `BinguxPreferences.saveDesktop` when the key is set; otherwise written to the local file below (Svc:48-71)                                                                   |
| _(local file)_ `Quickshell.statePath("control-centre")/controls.json`, mode 700 dir |                                                                                                                                                                                                          | Used when `desktop.controlCentre` is null. Atomic writes; only booleans for the five known keys are read back. A failed save gives the error "Could not save control preferences." (Svc:100-125)                                              |
| `desktop.controlOrder`                                                              | `["network","bluetooth","vpn","dnd","nightLight","power","awake"]` (`DesktopLayout.controlOrder()`)                                                                                                      | Order and membership of tiles (Ov:155, DesktopLayout.js:92-103)                                                                                                                                                                               |
| `desktop.controlLayout`                                                             | `{version:1, groups:{control-centre:[header, audio, divider, tiles, media, customise], controls-header:[account, header-space, battery, settings, session, lock], controls-audio:[volume, microphone]}}` | Order, membership and visibility of sections and members. Validated by `ControlLayout.valid` (exact key set, ≤256 members, no duplicates, only accepted ids; extension and external ids allowed in `control-centre`) (ControlLayout.js:48-72) |
| `desktop.layout`                                                                    | `null` → zone defaults                                                                                                                                                                                   | Moves a control or group to `top-left/top-center/top-right/dock/sidebar` (placed widgets leave the card) (DesktopLayout.js:120-128, `ControlLayout.validPlacement`)                                                                           |
| `desktop.containers`, `desktop.widgetOptions`                                       | `{}`                                                                                                                                                                                                     | Per-widget `display`, `label`, `icon`, header-space `width` (default 16)                                                                                                                                                                      |
| `desktop.metrics`                                                                   | `true`                                                                                                                                                                                                   | Shows the metrics pill (`profileSettings.metricsEnabled`)                                                                                                                                                                                     |
| `appearance.fontFamily`                                                             | `""` → "Adwaita Sans"                                                                                                                                                                                    | Font                                                                                                                                                                                                                                          |
| `privacy.public_ip_lookup`                                                          | off                                                                                                                                                                                                      | Enables the VPN page's public IP lookup; otherwise it shows "Public address lookup is off. Enable privacy.public_ip_lookup in bingux.toml."                                                                                                   |
| `~/.config/bingux/monitors.ini` (QtCore Settings)                                   | cpu, memory on; the rest off                                                                                                                                                                             | Which readouts show in the bar pill and the popup's customise page; at least one must stay on                                                                                                                                                 |
| Environment                                                                         |                                                                                                                                                                                                          | `BINGUX_REDUCED_MOTION=1`; `BINGUX_SOFTWARE_RENDERING=0/1`; `BINGUX_CONTROLS_HELPER`; `BINGUX_SESSION_INHIBIT`; `BSM_SESSION_ID` (integrated mode, `BsmMode.integrated`); `BINGUX_LAYOUT_IMPORT=0`                                            |
| GNOME                                                                               |                                                                                                                                                                                                          | `org.gnome.desktop.interface accent-color` and `color-scheme`                                                                                                                                                                                 |

One-time layout import: `src/import.rs` writes the layout the session runs with through `bingux_config::import_layout` when `layout_version` is not 1 or `control_layout` is missing (the dock answers `dock::layout`, the sidebar `sidebar::status`); `controls::layout-snapshot` answers the snapshot; `BINGUX_LAYOUT_IMPORT=0` turns it off.

## 8. Edge cases

- **Long text.** Row titles and subtitles marquee on hover or focus, after a 500 ms dwell, and are elided at rest, with a 12 px edge fade mask (not in software mode) (§4 #10). Static texts (StateMessage, Detail rows, ProcessTable) elide or wrap as stated per element. Tile titles also marquee.
- **Many items.** Detail lists scroll in a Flickable with edge fades; the overview scrolls if the card hits `maximumPopupHeight`; `layout.nativeGroup.sidebarColumns` re-flows header members in the sidebar when they do not fit (Ov:65-73). Tables use a virtualised `ListView` (rows `reuseItems`). No cap on Bluetooth device count.
- **No data.** Every list has an empty message (§3.11). Slider shows "—"; media shows idle text; hardware readouts show "—"; graphs show "Collecting history…".
- **Duplicate or odd data.** Wi-Fi networks are de-duplicated by SSID and sorted by connected then signal (Det:285-299). Saved Wi-Fi profiles are filtered out of "nearby" when the same name is current (ControlCentreModel.js:12-24). A connected Ethernet row is renamed "Ethernet"; `tailscale0` is shown as "Tailscale" (ControlCentreModel.js:7-11).
- **Wi-Fi radio off:** nearby list cleared, saved Wi-Fi rows disabled, the "Wi-Fi is off" row shown.
- **Multiple outputs.** The popup is clamped to its own output (`placementRight`, `height`), and the session fade covers every screen (SessionPower:132-136). The anchor window decides which output hosts the popup.
- **Small screens.** The card shrinks to `H − 16` at most and to 80% of the height; width is clamped to the output width − 16.
- **RTL.** No `LayoutMirroring` is set anywhere in these files. Sliders are mirror-aware (`mirrored`). Everything else would use Qt defaults. UNKNOWN: intended RTL behaviour; settle by running with `LayoutMirroring.enabled`.
- **Restricted contexts.** Only permitted controls render (§1); actions are refused with a console log (`SessionServices.allows`).
- **Missing icons.** `BinguxIcons.source` resolves names; a missing glyph shows the theme's checkerboard (seen in the notifications reference for `mail-unread`). Not specific to this surface.
- **Selected player vanishes.** `mediaPlayer` falls back to the first playing player, then the first one, then none (CC:138).
- **Focus after close.** If the popup closes while a page is open, `detailOpen` resets, so the next open starts on the overview.

## 9. Parity checklist

The reference shots are at 1920×1080, scale 1. "gpu" means `gpu/`, "flat" means `flat/`.

| #   | Scenario to test                                                                         | Reference                                                                                             | Notes                                                                                                                 |
| --- | ---------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------- |
| 1   | Open from the cluster pill: card geometry, position and clamp (416 × ≈553, x≈1455, y=40) | gpu and flat `07-control-centre.png`                                                                  | Pill tooltip: `gpu/01-bar-hover-cluster.png`; pill pressed: `gpu/02-bar-pressed-cluster.png`                          |
| 2   | Header: avatar fallback, settings, power, lock; no battery                               | `07-control-centre.png`                                                                               | With a battery: no reference                                                                                          |
| 3   | Volume row at 100%, ≤150% boost colouring, mute, wheel                                   | `07-control-centre.png` (100%)                                                                        | No boost, muted, hover or pressed reference                                                                           |
| 4   | Microphone row null device ("—", disabled)                                               | `07-control-centre.png`                                                                               | A live mic: no reference                                                                                              |
| 5   | Tiles: Wi-Fi connected, Bluetooth on, DND off spanning 2 columns                         | `07-control-centre.png`                                                                               |                                                                                                                       |
| 6   | Tile variants: VPN, Night Light (pair with DND in 1 column), Power mode, Keep Awake      | none                                                                                                  | Needs the `controlCentre` preference set                                                                              |
| 7   | Media card idle; playing; seek; multiple players; expanded art                           | idle only                                                                                             |                                                                                                                       |
| 8   | Customise button                                                                         | `07-control-centre.png`                                                                               |                                                                                                                       |
| 9   | Overview → Network page, back; loading state                                             | `07-control-centre-page-network.png`                                                                  | With networks, connecting, error, Wi-Fi off: none                                                                     |
| 10  | Bluetooth page, discovery, pair action                                                   | `07-control-centre-page-bluetooth.png` (also the mislabelled sound-click image)                       | Bluetooth off, unavailable, connected devices: none                                                                   |
| 11  | Sound page (output and input tabs, device lists, level)                                  | **none** (`07-control-centre-page-sound.png` shows the overview; `…-sound-click.png` shows Bluetooth) | Needs a re-capture: `controls page audio` and `controls page audio --input`                                           |
| 12  | Power options list                                                                       | `17-power-menu.png` (gpu and flat)                                                                    | Confirm step, busy, error, black fade: none                                                                           |
| 13  | VPN page and public-IP details; Tailscale page, all 3 tabs                               | none                                                                                                  |                                                                                                                       |
| 14  | Power-mode page; Customise page                                                          | none                                                                                                  |                                                                                                                       |
| 15  | Display page (IPC only)                                                                  | none                                                                                                  |                                                                                                                       |
| 16  | Open and close motion: scale 0.9→1, opacity; height animation; detail slide              | none (the burst frames show no popup)                                                                 | Re-capture with the popup opening inside the burst                                                                    |
| 17  | Keyboard: Tab order, Left/Escape back, focus return, Escape closes                       | none                                                                                                  |                                                                                                                       |
| 18  | Focus ring on tile chevron, switch, slider thumb                                         | none                                                                                                  |                                                                                                                       |
| 19  | Hover and pressed on tile chevron, rows, buttons                                         | none                                                                                                  |                                                                                                                       |
| 20  | Outside click closes; another panel opens closes this                                    | none                                                                                                  |                                                                                                                       |
| 21  | Flat palette: opaque card #2c2c2c, tiles #343436, no motion                              | `flat/07-control-centre.png`                                                                          | Flat set "not inspected frame by frame" per INDEX.md                                                                  |
| 22  | Metrics popup: Overview tab at 520×640, per-core grid                                    | `04-popup-metrics.png` (gpu and flat)                                                                 | Processes tab, Services tab, customise page, 5m range, hover crosshair, scroll to the memory and network graphs: none |
| 23  | Context-restricted rendering (lock, greeter)                                             | none                                                                                                  |                                                                                                                       |
| 24  | Scale 1.25, 1.5, 2, and multiple outputs                                                 | none                                                                                                  |                                                                                                                       |
| 25  | Control errors: worker down ("Desktop controls are unavailable.")                        | none                                                                                                  |                                                                                                                       |

**States the reference set is missing** (summary): Sound, VPN, Power, Customise, Display and Tailscale pages; the power confirm, busy and error steps and the black fade; any open or close motion; battery present; muted or boost volume; playing media; Bluetooth off or unavailable; Wi-Fi off; connection errors; hover, press and focus states on every control; and the flat set beyond a quick look.

**UNKNOWN, with what would settle it**

- Compositor shadow and blur parameters behind the card: Gnoblin config or a gpu capture with blur.
- The default Qt Controls scrollbar skin: a screenshot of a scrolled list.
- Behaviour with the bar on several outputs: a multi-output capture.
- RTL behaviour: run with a mirrored locale.
- Fractional-scale rendering: capture at scale 1.25, 1.5 and 2.
- Whether the QML card opacity is also animated when the compositor advertises the fade policy (PopupTransitions:16-21): read the Gnoblin layer-animation-policy handler or capture frames on the Gnoblin compositor (the test box used portable mode).
- The intended future layout editor (none exists in the repo): the product owner.

## Outputs (decision)

The QML shell shows this surface on one output only, the one the top bar is on (`Dock { screen: topBar.screen }`, `shell.qml`). The port matches that. The wallpaper is the only surface on every output.

# Plugin

`shell/plugins/control-centre` draws the card with `bingux_ui::desktop` components and opens it as a popup of the host.

## Wiring

| Fact         | Value                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                             |
| ------------ | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Node         | `bingux-controls`, a popup on the overlay band, 416 px wide, as tall as its content (`+ 2` for the outline)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                       |
| Output       | the output the control that opened it is on (the primary one when opened with no control); the QML has one card on the bar's output                                                                                                                                                                                                                                                                                                                                                                                                                                                                                               |
| Placement    | `placement::card`: right edge on the control's, 8 px under it, 8 px from the sides, 40 px from the top, above the dock's room (`max(104, the dock's edge)` and 8 px, from `bingux.dock.edge`, also while the card is open); 80 % of the output at most                                                                                                                                                                                                                                                                                                                                                                            |
| Opening      | `bingux.panel.request` (panel `controls`: `toggle`, `open`, `close`, with the control's rectangle and the output), `controls::panel` and `controls::page` exports of `gnoblinctl plugin call`                                                                                                                                                                                                                                                                                                                                                                                                                                     |
| Closing      | Escape (one page back first), an outside click, another panel's `bingux.panel.opened`, Lock and the Settings buttons                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                              |
| Events out   | `bingux.panel.opened` and `bingux.panel.closed` with `controls`                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                   |
| Keyboard     | the popup takes it; Left goes back a page                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                         |
| Motion       | the card fades in over 160 ms while it grows from 0.9 about the middle of its top edge (`PopupSpec::zoom_from`: one scale track on the card, whose `pivot_y` is 0, the top edge, and `pivot_x` 0.5), and fades out over 120 ms (out cubic); the host starts the opening when the card's first picture is written, so a card that is slow to draw still plays all of it; pages slide 12 px over 160 ms inside the root; the card's height follows its page over 180 ms (out cubic) once it has opened. `BINGUX_REDUCED_MOTION=1` and the software renderer (`Theme.reducedMotion`, `Theme.qml:233`) give the card no motion at all |
| Session fade | one `bingux-session-fade` node per output on the overlay band, black, no input, opacity 0 at rest; a session action raises it over the card (a popup is made after it and would stay over it), then 300 ms in-out cubic to 1, 50 ms pause, then the compositor's session method; 10 s recovery (1.5 s after a suspend), 180 ms out cubic back on a refusal                                                                                                                                                                                                                                                                        |

## Data

| Value                                                                                                                                       | Source in the plugin                                                                                                                   |
| ------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------- |
| Output and microphone level, mute, device lists                                                                                             | Gnoblin `Audio` (`sources.rs`), written back with `set_volume`, `set_muted`, `set_default`                                             |
| Media                                                                                                                                       | Gnoblin `Media`: the selected player, else the first playing, else the first; the position is read every second while the card is open |
| Battery                                                                                                                                     | Gnoblin `Power`                                                                                                                        |
| Network link (every 5 s), connections, Wi-Fi radio and networks in range (every 10 s on the page), connecting and disconnecting (10 s wait) | `bingux-system` `NetworkManager` in place of the QML's `nmcli` calls; the same texts and intervals                                     |
| Bluetooth                                                                                                                                   | `bingux-system` BlueZ; the scan runs while the page is open and the adapter is on                                                      |
| VPN rows and toggles                                                                                                                        | `bingux-system` `Vpns` (Mullvad, Tailscale, NetworkManager profiles)                                                                   |
| Power modes                                                                                                                                 | `bingux-system` `Power`                                                                                                                |
| Night light                                                                                                                                 | `bingux-system` `NightLight`, with `NightLightActive` from the colour service                                                          |
| Do Not Disturb                                                                                                                              | `gsettings org.gnome.desktop.notifications show-banners`, inverted                                                                     |
| Public address                                                                                                                              | `curl https://ipapi.co/json/` only when `privacy.public_ip_lookup` is on                                                               |
| Keep Awake                                                                                                                                  | a child process: `gnome-session-inhibit`, `$BINGUX_SESSION_INHIBIT` or `systemd-inhibit`, not persisted                                |
| Tiles shown, tile order                                                                                                                     | `desktop.control_centre`, `desktop.control_order`; the state file `controls.json` while the first is unset                             |

Blocking reads run on `Worker`s of the host (`work.rs`): threads that end when the plugin's generation retires, each answering with a
closure that is posted to the plugin thread and applied there, so no write to the model happens anywhere else and nothing that waits
(NetworkManager, BlueZ, the VPN programs, `gsettings`, `curl`, the session request) runs on the compositor's plugin thread. The
Bluetooth scan is a worker that holds the adapter until the page is left. The card's timers run only while it is open (one second
apart; the session action's clock every 50 ms while one runs), and the network link is read every 5 s.

## What is a separate program

Nothing: the plugin is a native library of the compositor like the other surfaces. The programs it starts are the same ones the QML
shell started (`bingux-settings`, `bingux-lock`, `wl-copy`, the inhibitor of Keep Awake); none of them is a part
of the card.

## Blocked and not done

Done since the first port:

- The device lists' soft top and bottom edge fades: `capped_scroll` fades its content over 16 px at the top once the list has
  scrolled and over 20 px at the bottom while more is below, each as strong as the distance scrolled (`ControlCentreDetails.qml:303-329,
409-419`), on the glass look only. It is the vendored Freya's `EdgeFade` effect (`vendor/README.md`); the QML's mask is applied to the
  list's whole layer, the plugin's to each element in it, so two overlapping translucent elements inside a fade show a little more of the
  lower one. The mask's mapping (`maskThresholdMin: 0.5`, `maskSpreadAtMin: 1`) is taken as a smoothstep of the gradient's alpha, which
  was not compared with a capture: the reference has no list long enough to scroll.
- The keyboard hand-off: a page that opens from the keyboard takes it on its back button, and going back from that button gives it to
  the control that opened the page (`ControlCentre.qml:89-123`; the Customise link has no opener in the QML and none here).

Not a gap:

- Tooltips on the header buttons: the QML card has none (§3.3: `tooltipEnabled: barLayout` is false in the card, and the reference draws
  none), so there is nothing to port.

Fixed after the last parity pairs:

- "Customise controls..." ended 8 to 14 px further from the card's right edge than in the reference: a `desk_button` was its
  36 px minimum width plus its content (a row with a minimum width is taken to the minimum before its children are stacked onto
  it), 176 px for that label where `ActionButton.qml:28-29` gives the label's width plus 2 x 12. The face of `DeskButton` is a
  column now, and the button is as wide as its label and padding at 1x and 2x (`a_button_is_its_label_and_its_padding_wide_at_1x_and_2x`,
  with the control centre's primary button among the cases). The overview pair shows the label ending where the reference's does.
- The card grew about its top edge with two tracks (a scale and a lift of the node) that a busy compositor applied a few frames
  apart. It is one scale track on the card now, whose Gnoblin node pivot (`pivot_x` 0.5, `pivot_y` 0: fractions of the node's own
  box) is the middle of its top edge, and the session test is strict: every part-grown frame of an opening has its top edge on
  the card's.
- Every host popup is one buffer node that carries its place, slide, fade and zoom, with no group around it. The host derives
  the pivot from the anchor that places the card (`popup_pivot` in `shell/host/src/shell.rs`): a card that rises above its
  anchor has `pivot_y` 1, one beside it has `pivot_x` 0 or 1, every other 0 and 0.5.

Not done, with the reason:

- The system monitors popup (`SystemMetricsPopup.qml`) is not a control-centre gap: it is ported, and the top-bar plugin owns it
  (`shell/plugins/top-bar/src/popups.rs`, `design/surfaces/top-bar.md`).
- The restricted contexts (lock, greeter, kiosk): those surfaces are not plugins of the desktop session. The session manager's
  requests are ported for the desktop session it hosts (`src/bsm.rs`, `src/plugin/hosted.rs`; `BSM_SESSION_ID`, `BINGUX_BSMCTL`).
- The layout editor and the saved placement of controls in other zones: the QML has no way to turn the editor on (§0). What it saved
  is read: `desktop.control_layout` orders and hides the overview's sections and the header's and volume rows' members
  (`layout::Groups`, `ui/overview.rs`), and a change of `bingux.toml` while the card runs is followed (a `bingux-config` `Watch` wakes
  the shell, `Plugin::reload_prefs` reads on the plugin thread). `desktop.layout` placing a `control-*` widget in the bar is drawn by
  no plugin: the bar draws its own items only (`design/surfaces/top-bar.md`), and the sidebar and the dock have their own keys.

## Tests

- `cargo test -p bingux-shell-control-centre`: unit tests (tile layout, placement, network sections, preferences, events, VPN
  words), `tests/contract.rs` (Gnoblin's test compositor: overlay nodes, card place, Escape, the session fade and a refused
  request) and `tests/render.rs` (the card drawn at 1x and 2x, glass and flat, every page; `BINGUX_CC_SHOTS=<dir>` writes the frames).
- `crates/ui`: `desktop::tests` for the row, the tile and the hover layer.
- `tests/desktop/session/test_control_centre.py`: the card in a headless Gnoblin session with real input: opening and closing,
  every page by its chevron and back, the toggles, slider drags against a private PipeWire daemon, the power options with their
  confirmation, the black overlay and a refused request (the contract tests put a stand-in for the compositor's session verbs in place of the call, `Plugin::use_session_call`), the
  open motion and the animated height (glass look, `--renderer gles`; the flat look opens at once, which `--renderer software` checks),
  the keyboard hand-off with real Tab, Enter and Escape, and the full-output captures the parity pairs are made of. The open motion
  is read from frames of eight capture threads at once (`frames_around`): one `grim` run takes longer than a tenth of the motion.
- `tests/desktop/parity-control-centre.py`: the pairs under `~/.cache/bingux-shell-port/parity/control-centre/`.
