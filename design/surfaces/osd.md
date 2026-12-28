# Surface: osd

The on-screen display: a card that shows volume, microphone and brightness feedback for 1.5 seconds. It is the Gnoblin
plugin `shell/plugins/osd`; it replaces `OsdSurface.qml` of the Quickshell shell, and `OsdCard.qml`, `OsdState.qml` and
`SessionOsd.qml` were kept for the lock screen's own copy of the OSD and are removed with the QML lock (file and line numbers
below are from `shell/bingux` before the removal; `git log --diff-filter=D -- shell/bingux/OsdCard.qml` names the commit).

## Surface per output

| Surface      | Band    | Anchors | Size                                                                                         | Margin from the bottom | Takes input | Draws        |
| ------------ | ------- | ------- | -------------------------------------------------------------------------------------------- | ---------------------- | ----------- | ------------ |
| `bingux-osd` | overlay | bottom  | 360x100 at start; then the card on show: 360x100, 360x80, 80x80, narrower on a narrow output | dock's edge + 24       | no          | one OSD card |

- The QML had one full-output transparent window per screen (`OsdSurface.qml:15-66`), unmapped while idle. The plugin has a
  buffer node tight to the card on every output, fully transparent while idle, so hit tests and blur never see an output-sized
  buffer (`design/shell.md`, "Decisions").
- No exclusive zone, no keyboard (`ExclusionMode.Ignore`, `keyboardFocus: None`, `:30-36`), and the input region is empty
  (`mask` of a 0x0 item, `:45-50,63-65`): the node has `input false`, so a click goes to the window below.
- The card is on every output, as `Variants { model: Quickshell.screens }` made it. A record names the outputs it is for by connector
  name, never by index (`:26`).
- Placement: centred horizontally, bottom edge 120 px up on the default dock. The QML computed it as `dockTopFromBottom +
dockPadding + gap * 2` (`shell.qml:354`, `Dock.qml:446`, `Theme.qml:214`) = 88 + 8 + 8 + 16. The dock plugin publishes the first term
  (`bingux.dock.edge`, `design/surfaces/dock.md`, "Geometry"), the card follows it as the dock's icons grow and shrink (a dock of 80
  puts it at 144, one of 32 at 96), and takes the QML's value while no dock reports (120). The edge is the same on every output, as the
  QML's number was.
- The sidebar's inset (`leftInset`, `rightInset`, `:22-25,57-58`) centres the card in the area the sidebar leaves on its output. The
  surface is made with `spec.inset` and `inset::follow` (`osd/src/lib.rs`), so the host re-places it while the sidebar slides. The
  `follow` callback is empty: the card draws nothing of the insets. The surface sets `spec.side_gap = 16` (`OsdCard.qml:66` leaves 16
  free at each side of that area), and the host cuts each output's node to its own room. The plugin keeps no list of output widths.

## Card

Drawn by `bingux_ui::desktop::osd_card` (taxonomy: Containers, Desktop surfaces, "On-screen display card").

| Fact          | Value                                                                                                                                | QML                          |
| ------------- | ------------------------------------------------------------------------------------------------------------------------------------ | ---------------------------- |
| Size          | 360 wide (less when the output is narrower than 392), 100 tall with a bar and 80 without; the icon alone is 80 square (`iconOnly`)   | `OsdCard.qml:30,66-67`       |
| Fill          | `popupSurface`, rgba(48,48,48) at 0.8; flat palette `#2c2c2c`                                                                        | `:76`, `Theme.qml:101`       |
| Edge          | 1 px `outline` just inside, 1 px `panelOuterOutline` (black at 0.5) just outside, corners of 24                                      | `:77-78`, `PanelOutline.qml` |
| Shadow, blur  | none                                                                                                                                 | no effect in the file        |
| Content inset | 16 px each side, vertically centred, 12 px between the row and the bar                                                               | `:104-111`                   |
| Row           | the tile, then the text column taking what is left (`fillWidth`), then the percentage flush with the right content edge, 12 px apart | `:113-168`                   |
| Tile          | 48x48, radius 8, `elevated`                                                                                                          | `:117-121`                   |
| Icon          | 24 px, accent; `muted` ink when the name contains `muted` (an action that is unavailable is the accent)                              | `:122-127`                   |
| Title         | 16 px semibold, `text`, one line, elided                                                                                             | `:132-142`                   |
| Detail        | 12 px, `muted`, one line, elided, hidden when empty; 4 px under the title                                                            | `:143-153`                   |
| Percentage    | 20 px semibold, tabular figures, `text`, a rolling count (no stepping), shown only with a level                                      | `:155-168`                   |
| Bar           | 8 px, radius 4; track `outline`, fill accent; `level / maximum` capped at the full track                                             | `:170-199`                   |
| Notch         | 2 px in the card's own colour at `1 / maximum` of the track, only when `maximum > 1`                                                 | `:192-198`                   |

Text comes from the reading's icon name (`OsdReading::title` and `detail`, `:35-56`): `audio-input-` and `microphone-` give
"Microphone", `audio-` "Volume", `display-brightness` "Brightness", `keyboard-brightness` "Keyboard brightness",
`action-unavailable-symbolic` "{label} unavailable" (or "Action unavailable"), and anything else its label (or "System control").
A name containing `muted` adds the detail "Muted"; otherwise a label that differs from the title is the detail. The percentage is
`round(max(0, level) * 100)`, not scaled by the maximum, so 1.25 reads "125%". A `maximum` of 0 counts as 1. A negative level or
maximum is a status: no bar and no number, and the card is 80 tall. `action-unavailable-symbolic`, and a status with no label whose icon names no control, is the icon alone in the accent on a transparent tile, 80 by 80, with no text (`OsdCard.qml:30,66,111,125`); a screen reader says "Action unavailable". The surface takes the size of the card on show (`Osd::fit`, `set_surface`); the host cuts the width on each output to what that output leaves it, its width less the sidebar's inset there and 32 (`SurfaceSpec::side_gap`). A screen reader gets the title and the percentage.

**A card shows whole.** The icon is a raster made on a worker, and the QML's card has its icon in its first frame. Before its first
record the plugin's root draws `osd_idle`, which rasterises the icons the desktop's senders ask for (the audio service's volume and
microphone icons, brightness, an action that is unavailable) in the tints the card draws them in, so the first card finds its icon in the
cache. A card whose icon is not there yet (a name nobody warmed) is drawn at once and shown when the root says it is whole
(`EmbedRoot::is_whole`: its tree is built and every picture in it has landed): the node stays transparent and the entrance, and the
spoken label, wait for it. Without this a card of the software renderer under reduced motion showed up to a few frames without its icon,
which `test_reduced_motion_shows_the_card_whole_at_once` caught in one run of 20.

## Motion

The compositor plays what moves the whole card, with the QML curves sampled. The card repaints what moves inside it.

| What         | Property    | From   | To  | Duration | Curve    | When                                          | QML                         |
| ------------ | ----------- | ------ | --- | -------- | -------- | --------------------------------------------- | --------------------------- |
| Enter, fade  | opacity     | 0      | 1   | 160 ms   | OutCubic | a record arrives and the card is invisible    | `OsdCard.qml:79-85`         |
| Enter, scale | scale       | 0.9    | 1   | 160 ms   | OutCubic | the same moment                               | `:58-64,86-93`              |
| Return       | opacity     | now    | 1   | 160 ms   | OutCubic | a record arrives while the card is fading out | `:79-85`; no scale as `:58` |
| Exit         | opacity     | now    | 0   | 180 ms   | OutCubic | the record expired                            | `:82`, `Theme.qml:256`      |
| Bar fill     | fill width  | before | new | 120 ms   | OutCubic | the level changed while the card is on show   | `:184-190`                  |
| Percentage   | digits roll |        |     | 70 ms    | OutCubic | the percentage changed                        | `AnimatedCount.qml:35,82`   |

- A card that appears sets its bar; one that is fading out and comes back slides it (the QML enables the slide when the card is not
  fully transparent and a record exists).
- Reduced motion (`BINGUX_REDUCED_MOTION=1`, the compositor's `reduced-motion`, or a renderer with no `program` effects, which the QML calls
  software rendering, `Theme.qml:233`) makes every duration 0 and selects the flat palette on a renderer without programs.
- The pivot of the scale is the node's middle, which is also where the QML scaled the card (its `transformOrigin` default).
- The QML stopped the entrance when a close began during it. Closing happens 1.5 s after the last record and an entrance lasts 160 ms,
  so a close never meets an entrance, and the plugin does not model it.

## Records, timing and data

| Fact                  | Value                                                                                                                 | Source                          |
| --------------------- | --------------------------------------------------------------------------------------------------------------------- | ------------------------------- |
| On show for           | 1500 ms from the moment the record is read; a newer record for the same monitor replaces it and restarts the clock    | `OsdState.qml:15,134-140`       |
| Which output          | the first unexpired record, by monitor, whose list names the output's connector                                       | `:88-96`                        |
| Volume and microphone | the default output and input of Gnoblin's audio service, the highest channel on the cubic scale of `wpctl`            | `services/statusd/src/audio.rs` |
| Change rule           | the same device, level moved by more than 0.004 or mute flipped; another default device shows nothing; 50 ms debounce | `audio.rs:15-19,110-116`        |
| Icon and label        | thirds of the range, muted at 0 or mute, overamplified above 1; the label is the device description; muted shows 0    | `audio.rs:118-152`              |
| Maximum               | 1 for audio, so an amplified level fills the track and reads above 100%, with no notch                                | `audio.rs:151-152`              |
| Other records         | the export `osd::show ICON LABEL [LEVEL [MAX]]` shows a card on every output                                          | the plugin                      |

`bingux-statusd` sent a record per logical monitor, each listing that monitor's outputs. Audio feedback is for every output, so the
plugin sends one record that names them all, which is the same picture.

The 1500 ms is from the moment the record is read, except for a card that cannot be drawn yet. The QML's card was always ready; a native
card is a root that waits for the process's text engine (the host's font warm-up reads the interface font from the disk, which on a
busy machine with a cold page cache takes seconds) and then for its icon, which a worker rasterises. A record that aged meanwhile would
expire before its card was ever seen, so while a card waits its record's clock is restarted at each of the card's turns
(`State::postpone`), and the card is on show for its 1.5 s from the moment it can be seen. The wait is the first stage of the warm-up
only (`design/shell.md`, "Native plugins"): the text engine is handed over as soon as the interface font is in it, and nothing a card
needs waits for the rest of the warm-up.

The clock does not wait for the compositor's frame: the card is on screen from a frame a few milliseconds after its clock starts. The turn
that restarts the clock for the last time writes the card's picture and sets the node's opacity (a card under reduced motion is whole and
opaque in that write), and Gnoblin's frame hook (`Host::frame_hook`, phase `Presented`) reported the frame that has the card 1 to 46 ms
after it and the frame without it 1 to 32 ms after the record ran out, so the card was on screen for 1.49 to 1.53 s (10 runs on each
renderer, on a busy machine with a cold page cache, the card's first). A clock started and stopped by screenshots taken from outside
measured up to 0.4 s less than that on the GLES renderer, because the first capture of a frame that changed takes longest to come back;
`test_the_first_card_on_a_cold_and_busy_machine_comes_up_and_stays_its_time` takes the time from captures stamped at their start and
their end for that reason (`docs/desktop-testing.md`).

Configuration (`config.kdl`):

```kdl
osd {
    path "/path/to/libbingux_shell_osd.so"
}
```

## Not ported yet

- The compositor's own OSD requests have no Gnoblin 0.2 equivalent in the SDK, so the plugin never shows them. Gnoblin 0.1
  raised `gnoblin.osd.requested` on its control socket, `bingux-statusd` forwarded it, and which Mutter actions raised it was never
  established; the daemon no longer subscribes. A request would need an event of the compositor with an icon name, a label, an
  optional level and the output it is for.
- Volume and microphone cards are not a gap: the plugin follows the default output and input of Gnoblin's audio service (`service.rs`,
  `audio.rs`), and the daemon's `osd-v2.sock` serves only the lock screen's copy of the card.
- Brightness has no producer, as in the QML (`docs/desktop-shell.md`, "OSD socket protocol v2"). The card supports it and `osd::show` accepts it.
- `SessionOsd` (the lock screen's copy: centred in the lock surface, white palette) belongs to the lock (`shell/lock/src/osd.rs`). The lock
  handles the volume and microphone keys itself with `wpctl` (`osd::Action::of`, `app.rs`), because Gnoblin's key bindings do not run while the
  session is locked; the card comes from the daemon's record. This line used to say the keys were missing.
- The workspace-change label (`WorkspaceChangeSurface.qml`) is part of the `window-tools` surface, not of this one.
