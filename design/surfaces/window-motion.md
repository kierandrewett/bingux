# Window motion

How a window of the Bingux desktop opens, closes, minimises into the dock and comes back. Plugin: `shell/plugins/window-motion`
(block `window-motion`) for open and close; minimise and restore are Gnoblin's `window-state` motion with the numbers of the
`window-state` block of `gnoblin/bingux.kdl`. Use and settings: `docs/window-motion.md`.

The QML shell drew none of this. The compositor of the Quickshell session played it from the animation presets of its session file
(`gnoblin/bingux.lua`, last in the tree at `0377a69e^`) and the preset table of the Gnoblin it ran on. The table below is what those
said, and the last column is what plays it here.

| Event                     | What moves                                                    | Time   | Curve                                   | About                   | Here                          |
| ------------------------- | ------------------------------------------------------------- | ------ | --------------------------------------- | ----------------------- | ----------------------------- |
| Open                      | scale 0.9 to 1, opacity 0 to 1                                | 280 ms | ease-out-expo; the opacity is 1 at 0.45 | the middle of the frame | `window-motion`               |
| Close                     | scale 1 to 0.94, opacity 1 to 0                               | 180 ms | ease-out-quad                           | the middle of the frame | `window-motion`               |
| Dialog open               | scale along y 0.01 to 1, opacity 0 to 1                       | 100 ms | ease-out-quad                           | the middle of the frame | `window-motion`               |
| Dialog close              | scale along y 1 to 0.01                                       | 100 ms | ease-out-quad                           | the middle of the frame | `window-motion`               |
| Minimise                  | the picture goes to the dock tile's rectangle, opacity 1 to 0 | 400 ms | ease-out-expo                           | the frame's top left    | `window-state` (`minimize-*`) |
| Restore                   | the picture comes from the dock tile's rectangle              | 400 ms | ease-out-expo                           | the frame's top left    | `window-state` (`minimize-*`) |
| Maximise, restore, resize | the window's rectangle                                        | 250 ms | ease-out-quad                           | the rectangle           | `window-state` (`maximize-*`) |
| Workspace switch          | the windows slide by one output width                         | 250 ms | ease-out-cubic                          | the output              | the bundled `workspace-slide` |

A dialog is a window with a parent (`kind` `dialog` or `modal`). "The middle of the frame" is the middle of the window and the title
bar above it: the plugin reads the room the bar takes (`ClientState.inset`) and sets the node's `pivot_y` to
`(height - top) / (2 height)`. A dialog's 0 is 0.01 here: the tree refuses a scale of 0 (`bad-value`).

## What differs from the session this comes from

- **A motion starts from what is on screen:** the session's presets always ran from their first pose, so a close during an open
  started again at full size. Here every motion is a timed write of the window node's `scale` and `opacity`, and the compositor
  starts a timed write from the value the node is drawn with. A close during an open goes on from the scale and opacity the window
  has, over the close's 180 ms. The same holds for a restore during a minimise and a minimise during a restore, which Gnoblin's
  `window-state` turns round from the progress reached. Nothing queues and nothing jumps.
- **A restore fades in as the reverse of a minimise:** the session's restore kept the picture at full opacity from the first frame.
  Gnoblin's motion fades with the progress, so a minimise that is turned round half way has no jump in opacity.
- **A fullscreen window minimises to the dock like any other:** the session faded a window that fills its output in place.
- **The compositor's own slide of a window that a plugin places elsewhere is off:** `window-motion` turns `builtin_motion` off, which
  stops it with the fades, so a window a plugin moves lands at once. Gnoblin's maximise, restore, minimise and snap motion are not
  `builtin_motion` and play as before.
- **The title bar's close button no longer fades the window itself:** `bingux-window-frames` used to fade the window out over 180 ms
  and ask it to close afterwards, and to fade it back if it was still there 1.5 s later. Nothing could turn that second close motion
  round, and it showed a window half gone while the window's client asked a question ("save changes?"). The button asks
  for the close and the window goes with the plugin's motion, whoever asked: the button, a key, the client.

## How it is built

- Every window gets `linger_ms` when it opens, and the windows that exist when the plugin starts get it too. When the client closes
  a window, the compositor keeps its last picture and `closed` turns true. The plugin plays the close and calls `release` when the
  compositor reports (`track_ended`) that the close's timed writes reached their targets, so a machine that draws late does not lose
  the end of the motion. A timer 300 ms past the close's time lets it go if no end is heard. It calls `release` at once for a window
  that is minimised or not visible: there is nothing to see go.
- A motion is two timed writes, `scale` and `opacity`, each with the sampled curve of its own (`curve.rs`: 101 samples, which the
  compositor interpolates linearly, so the gap to the true curve is under 0.3 % of the travel). The open's opacity is
  `ease-out-expo(min(t / 0.45, 1))`, and every other curve runs over the whole time.
- The first frame of an open shows the away pose: the plugin writes it outright in the turn the window is created, before the
  timed writes.
- The pivot is written only while no motion plays on the window, because a write of the pivot of a scaled window moves it.
- Reduced motion (`g.motion(ms)` is 0): an open writes nothing and a close releases the window at once.
- `window-motion::history` answers the motions started, as `{window, kind, at_ns, millis}` with `at_ns` on `CLOCK_MONOTONIC`, the
  clock of `time.monotonic()` and of the frame recorder, so a session test puts a recorded frame on the curve from the real start.
- Minimise and restore are Gnoblin's `window-state` motion. The compositor plays them from the look the window has on screen, so a
  minimise or restore that meets a plugin's motion on the same window goes on from it. The window's `minimising` property is true
  from the start of a minimise until it ends or a restore turns it round: the dock reads `minimised || minimising`, so a click on
  the tile of a window on its way into the dock brings it back instead of asking again for the minimise that plays.

## Tests

- `shell/plugins/window-motion/src/curve.rs`: the curves are exact at both ends, are the formulas above, the open fade is done at
  0.45, and the samples stay within 0.3 % of the true curve.
- `tests/desktop/session/test_window_motion.py`: every presented frame (`bxdesktop/frames.py`) against the curves from the plugin's
  own start time, for open, close, dialog open and close, and minimise and restore to the dock. Its interruption tests close a window
  at about 30, 50 and 70 % of its open, restore at the same points of a minimise and minimise at the same points of a restore. Each
  holds the frames to the curve that goes on from the interrupted value, with no frame-to-frame jump beyond one step of the curve and
  the right end state.
