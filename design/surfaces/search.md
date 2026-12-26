# Surface: search

The Spotlight-style launcher: one input above the middle of the screen, a result list that grows under it and a side pane that
previews a file. It is the native Gnoblin plugin `shell/plugins/search` (a library the compositor loads; the bare Super tap is read by an input
filter in the same plugin, as the switcher reads its chords); it replaces `SearchOverlay.qml`, `SearchHost.qml`, `SearchShell.qml`, `SearchResult.qml`, `SearchPreview.qml`,
`SearchSocket.qml`, `SearchLaunchEffect.qml`, `SearchGroups.js`, `PreviewService.qml`, `PreviewMedia.qml`, `PreviewDatabase.qml`,
`PreviewSpinner.qml` and `DocumentPreviewRequest.qml` of the Quickshell shell. File and line numbers below are from `shell/bingux`
before the removal.

The data is not the plugin's. Two helpers stay separate processes, each for a reason the plugin thread cannot meet:

- `bingux-searchd` (`services/searchd`) answers queries over `$XDG_RUNTIME_DIR/bingux/search-v1.sock`. It walks and indexes the
  home directory and the desktop entries, which is unbounded disk and CPU work that must not run on the compositor's plugin thread
  (every surface shares it, with a per-turn time budget). A crash or a stuck index must also leave the compositor and the card
  running: the card shows its offline state and reconnects.
- The Python preview worker (`preview-document.py serve`, or `$BINGUX_PREVIEW_HELPER serve`) prepares previews. It decodes
  untrusted files (documents, archives, pictures, databases) with third-party libraries, which can crash, hang or allocate without
  bound; in the compositor's process any of those takes the desktop down. The plugin restarts it 500 ms after it exits.

Everything else of the surface (the card, the pane, the menu, the launch effect) lives in the plugin, which is a native plugin: a
library in the compositor's process, on its shared plugin thread (`design/shell.md`, "Native plugins"). So the plugin's own threads
(the daemon's reader, the launch-feedback calls, the thumbnailers, the preview worker's pipe, the browser lookup) are
`bingux_shell_host::Worker`s that the retire of the generation tells to stop; the preview worker's process is killed first so a
thread waiting on its pipe ends at once. Nothing on the plugin thread waits for a process: `xdg-mime`, which names the browser to
focus after a web result, runs on a worker whose answer is posted back.

## Corrections to the design table

- `ApplicationLauncher`, `ApplicationCatalog` and `FilterField` are not part of search. `ApplicationLauncher` is used by
  `CalendarPopup.qml:257`, `ApplicationCatalog` by `ShellCommands.qml:14` and `HardwareDetails.qml:162`, `FilterField` by
  `ProcessTable.qml:195` and `TailscalePage.qml:192`. Search starts applications through the daemon's `activate` record. Their QML
  stays with the surfaces that use them.
- Quick chat is dead code. `quickChatEnabled: false` (`SearchOverlay.qml:227`) drops chat results from every merge (`:528`) and
  `activateChatResult` returns at once (`:610`). The chat transcript, the "Ask a follow-up" placeholder and the `[search.ai]` hint
  are not ported.
- The open animation is a no-op: both of its animations run 1 to 1 for 0 ms (`:882-899`). The card appears at once.
- The card is not drawn over the dock: the layer window is the area the bar and the dock leave (see "Geometry").

## What opens and closes it

| Trigger                                                         | Path                                                                                                                                                                                                      | QML                               |
| --------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------- |
| Bare Super tap                                                  | the plugin's own input filter (`shell/plugins/search/src/tap.rs`) reads the tap in the compositor's input path, passes every key on (Super still reaches clients) and posts a toggle to the plugin thread | `SearchHost.qml:7-19`             |
| The bar's search button                                         | `bingux.panel.request` with panel `search` (`design/shell.md`, "Decisions"): `toggle`, `open` or `close`, with the control's rectangle and its output                                                     | `shell.qml:246-249`, `:1140-1148` |
| Plugin export `search::open`, `search::close`, `search::toggle` | the way a `call` shortcut or `gnoblinctl plugin call` reaches it; `search::query TEXT` opens it with text                                                                                                 | `SearchOverlay.qml:740-780`       |
| Escape                                                          | clears the input in command mode (a `>` first), otherwise closes; with the app menu open it closes the menu only                                                                                          | `:464-470`, `:1612-1620`          |
| Press outside the card                                          | closes                                                                                                                                                                                                    | `:926-936`                        |
| Super again                                                     | closes                                                                                                                                                                                                    | `:356-361`                        |
| A successful activation                                         | closes (the launch effect keeps playing)                                                                                                                                                                  | `:867-873`                        |
| Another panel opens                                             | `bingux.panel.opened` for another panel closes it                                                                                                                                                         | `shell.qml:127`                   |

Opening resets the text, the results, the selection and any error (`:363-388`), emits `bingux.panel.opened` with `search` and takes
the keyboard. Closing emits `bingux.panel.closed`, cancels the daemon requests, and gives the keyboard back. Opening while a close
is running aborts the close.

### Keys typed before the card has the keyboard

A plugin that draws the card does not have the keyboard in the turn it opens. The card asks for it by a write to the compositor's
seat, and that write waits behind the transaction in flight (`shell/host/src/shell.rs`, `Hooks::on_keyboard`). Someone who taps Super
and types at once ("fir" for Firefox) types some of the word in that gap, and without a remedy those keys go to the window that
still has the keyboard: the first letters are missing from the query and are typed into the application.

The input filter that reads the tap (`shell/plugins/search/src/tap.rs`, `early.rs`) holds those keys, in order with every other
key, and the card types them when it has the keyboard:

- The hold begins on the compositor's thread, in the event that ends the tap, before the plugin's thread has opened the card, and
  also when the card is opened another way (the bar's button, an export), from the turn that opens it. It ends when the compositor
  gives the card the keyboard (`Hooks::on_keyboard`), when the card goes, and after one second from the first key event, so a
  compositor that never gives the keyboard cannot eat what is typed.
- A key press the card can type is dropped from the event stream and queued, with its release. The release of a held key is held
  too, however late it comes, so no window hears half a key. The queue is the whole of the card's input in the gap, edge by edge,
  in the order the keys came.
- When the card has the keyboard it types the queue before any other input or turn, ahead of the keys the compositor sends it
  from then on, so a later key never overtakes a held one. It types through the same path as a key from the compositor, so the
  rows, the arrows, Return and Escape typed in the gap act as they do later.
- Not held: modifier keys (they go on as always and are tracked), a key typed with Control, Alt, Super, Hyper or AltGr down (a
  chord keeps working, as Super+key does), a key the compositor marks `key_flags::SHORTCUTS_INHIBITED` (a window that grabbed the
  shortcuts owns it), and a key whose text the filter cannot know. Gnoblin's input events carry the key's keysym at the first
  level of the layout and nothing of the keyboard's state, so the filter knows the text of a key that types its first level (a
  letter, a digit, a space, a punctuation key) and of a letter with Shift down. A shifted digit or punctuation key, an AltGr key and
  a dead key still go to the window when typed in the gap, as before. With Caps Lock on, a letter typed in the gap is replayed in
  the case it has with the lock off: the event does not say whether it is on.
- The tap that closes the card holds nothing.

What Gnoblin's input filters lack for a complete answer is the text and the modifier state of a key, and a way to put a held key
back into the event stream when the card has the keyboard: a filter can inject only right after an event it is filtering.

What the QML did that has no plugin form and is not ported:

- The `shortcut-input` handoff's messages (`prepared`, `ready`, `closed`, `:13-45`) existed so that a separate process could
  hand over the keys typed before it had the keyboard. The plugin has no second process, but it has the same gap: the input
  filter does what the handoff did (see "Keys typed before the card has the keyboard" above).
- Revealing the bar and dock above a fullscreen window and the dismissal surface (`SearchHost.qml:84-109`, `:131-174`): search
  does not close the plugins' chrome, and Gnoblin keeps panels above fullscreen windows by its own rule. See "Not ported".
- The `ui-session` closing of the switcher, capture and emoji sessions (`SearchHost.qml:113-123`): other plugins close their popups
  on `bingux.panel.opened`.

## Geometry per output

One output hosts search: the primary output, or the output a `bingux.panel.request` names. The QML had a layer window with no
`screen`, so it was the compositor's choice (`:728-733`).

Layer area: the QML window has `exclusiveZone: 0` between the bar (32, `shell.qml:1080`) and the dock (104,
`Theme.dockExclusiveHeight`, `Theme.qml:213-215`), so it is `H = output height - 32 - 104` tall and starts 32 px down
(`design/shell.md` notes the contradiction with `docs/desktop-shell.md:283`; the screenshot decides: 944 px at 1080). The plugin
takes `bar-height` (32) from its config block and the dock's room from the dock's published edge (`bingux.dock.edge`,
`design/surfaces/dock.md`): `max(104, edge)` while the dock is shown, 0 while it is hidden (`shell.qml:211`), 104 while no dock reports.
It reads it when the card opens.

| Quantity             | Formula                                                                                                 | At 1920x1080       | QML                  |
| -------------------- | ------------------------------------------------------------------------------------------------------- | ------------------ | -------------------- |
| `W`                  | output width                                                                                            | 1920               |                      |
| `H`                  | output height - bar - dock                                                                              | 944                |                      |
| `searchUsableBottom` | `max(16, H - dockSafeInset - 16)`, `dockSafeInset` = the same dock room                                 | 824                | `:48-52`             |
| `searchUsableHeight` | `max(0, usableBottom - 16)`                                                                             | 808                | `:52`                |
| `searchListHeight`   | `max(0, usableHeight - 52 - 16)`                                                                        | 740                | `:53`                |
| Card width           | `max(0, min(660, W - 32))`                                                                              | 660                | `:953`               |
| Card height          | `min(content + 12, usableHeight)`; content is the sum of the visible column items and 4 px between them | 64 empty, 488 full | `:954`, `:1010-1020` |
| Card x               | centred: `(W - width) / 2`                                                                              | 630                | `:974-976`           |
| Card y               | `max(16, min(H * 0.38 - (52 + 16) / 2, usableBottom - height))` in the layer, plus 32 for the bar       | 324.7 + 32         | `:956`               |
| List height          | `min(rows, 420, max(0, searchListHeight))`                                                              | up to 420          | `:1391`              |

Preview card: beside the search card when `W - card.x - card.width >= 344`, 500 wide at most (`min(500, W - right edge - 24)`), its
left edge 10 px from the card, less 18 px of slide while it reveals; otherwise over the card with the card's x and width.
`min(480, H - 48)` tall, `y = max(16, min(card.y, H - height - 24))`, radius 18 (`:1534-1563`).

The card is a tight popup node of the host, so the buffer is the card and nothing else. The QML's `searchComposition` item (256 px of
room round the card for the shadows) is node effects here.

## Card

| Fact    | Value                                                                                            | QML                            |
| ------- | ------------------------------------------------------------------------------------------------ | ------------------------------ |
| Radius  | 18 (`Theme.searchCardRadius`); inner radius 12 (`insetRadius(18, 6)`)                            | `Theme.qml:269`, `:951`        |
| Fill    | `overlaySurface`: rgba(48,48,48) at the overlay opacity; flat palette flattened over (27,27,27)  | `:991`, `Theme.qml:102`        |
| Edge    | 1 px `outline` inside, 1 px `panelOuterOutline` outside                                          | `:992-996`, `PanelOutline.qml` |
| Shadow  | three layers: (y 18, blur 64, spread 8, 0.38), (8, 24, 2, 0.26), (2, 6, 0, 0.32); none when flat | `PopupShadow.qml:11-34`        |
| Blur    | compositor backdrop blur under the corner mask, radius 18; none when flat                        | `BackgroundEffect.qml`         |
| Content | 6 px inset, 4 px between the field, the body message and the list                                | `:950`, `:1010-1020`           |

## Input row (`:1022-1205`)

52 px tall, 648 wide at the full card, corner radius 12, transparent.

| Part           | Value                                                                                                                                                                                                                                                                                                                                                 |
| -------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Glyph          | `system-search-symbolic`, 20 px, `muted`, 18 px from the left, centred vertically                                                                                                                                                                                                                                                                     |
| Text           | 19 px (`Theme.searchInputFontSize`), `text`, at 56 px from the left; right margin is the status width plus 52 with a clear button, 28 without; at most 512 characters; selection colour `textSelection` over `text` ink; I-beam cursor                                                                                                                |
| Placeholder    | "Search apps, files, web…" in `muted`, same font and margins, only while the text is empty                                                                                                                                                                                                                                                            |
| Selection hint | the rest of the selected row's title after the typed text (`inputHint`), `text` at 0.35 opacity, on the input's baseline; the title when it does not start with the query, as `  ·  title`. Shown only with text, no pending results, not closing, not in command mode, the caret at the end, no selection and the typed text narrower than the field |
| Inline status  | a 12 px `muted` word at the right: "Searching" (waiting with no rows), "Opening" (an activation is pending); empty while offline or after an error; 46 px from the right with a clear button, else 14                                                                                                                                                 |
| Clear button   | shown with text: 32x32, radius 8, 8 px from the right; `edit-clear-symbolic` 16 px, `muted` (`text` on hover); `hover` and `pressed` fills; tooltip "Clear search · Ctrl+L selects the query"; disabled while activating or closing                                                                                                                   |
| Read only      | while an activation is pending or the card is closing                                                                                                                                                                                                                                                                                                 |

## Rows (`SearchGroups.js`, `SearchResult.qml`, `:1334-1530`)

Plain column, 2 px between rows, clipped to the list height (420 at most), `StopAtBounds`.

Groups: key by provider (`web`, `web-suggestions` and `web-shortcuts` are `web`), then kind (application, file or folder to files,
calculation, weather, chat to `ai`, command to `commands`), else the provider id. Order: commands, calculation, weather, ai,
applications, files, other groups by name, web last; inside a group the daemon's order. The first row of a group has 24 px above it
and the header "Commands", "Calculator", "Weather", "Assistant", "Applications", "Files" or "Web" (other ids title-cased, split at
hyphens) at x 14, y 3, 12 px semibold `muted`.

| Row                                               | Height | Layout                                                                                                                                                                                                                                                                                        |
| ------------------------------------------------- | ------ | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Standard (applications, files, commands, actions) | 50     | icon 34 at left 14; text column 12 from the icon, right margin 34 (96 with a preview offered on the selected row); title 14 px medium `text`, subtitle 12 px `muted` (2 px apart), both marquees; selection chevron `go-next-symbolic` 16 px at `width - 30`                                  |
| Web                                               | 38     | icon 20 at left 21 (`web-browser-symbolic`, the set's globe, tinted `muted`; the QML drew the engine's own logo, a file outside the icon set); the title alone, 19 px from the icon, right margin `engine label + 26`; the label "DuckDuckGo" 11 px `muted`, 14 px from the right; no chevron |
| Calculation                                       | 78     | symbolic icon 50, text 14 from it, right margin 16; title 23 px semibold in the accent, subtitle 12 px `muted`                                                                                                                                                                                |
| Weather                                           | 84     | icon 46; title "Weather" 11 px semibold `muted`, subtitle 14 px `text` in two wrapped lines, provider label 11 px (accent when selected)                                                                                                                                                      |
| Failed                                            | +28    | a line at x 14 under the row: `dialog-error-symbolic` 14 px in `danger` and the message, 12 px `text`, elided                                                                                                                                                                                 |

Surface: radius 12; selected rows are filled `selection` (accent at 0.28 over the popup surface) inside a 1 px `searchSelectionOutline`
ring (a Qt `Rectangle` fills only inside its border, so the ring blends over what is behind the row, not over the fill; the row is a
frame that draws the ring and a fill box 1 px inside it);
there is no hover look. Rows are at 0.58 opacity (1 when flat) while `activationEnabled` is false: waiting for results, activating or
closing. A file or folder row shows the file's own icon (a thumbnail where the system has one, see "File thumbnails"), a symbolic name is
tinted `muted`, the rest is the theme's icon for the name with the defaults of `defaultIcon()` (`SearchResult.qml:248-264`).

Matches in titles and subtitles are bold in the accent. The mask follows the daemon's lexical rules: the query is trimmed and a leading
`?` dropped; quoted words are literal; `-word`, `OR`, `AND` and `filetype:` or `ext:` terms are skipped; other words match as
substrings, else as an ordered run of characters spanning at most twice the word. Paths are shortened to fit by taking out unmatched
characters in the order: the middle of the file name, the rest of the name, the directory, the root slash, each run one "…".

## File thumbnails (`render-os-icons.py`, `file_preview`, `FileThumbnails`)

A file row, the launch effect of that row and the preview pane's header ask for the picture of the file. The QML did it in a helper
that used GNOME's thumbnail factory; the plugin does the same with no GNOME library, in `bingux_files::thumbnailer`, on two worker
threads of the plugin (`thumbs.rs`):

1. The row shows the file type's icon at once.
2. A worker looks the file up in the freedesktop thumbnail cache (`$XDG_CACHE_HOME/thumbnails/{large,x-large,xx-large}/<md5 of the
URI>.png`, valid when its `Thumb::MTime` is the file's modified time). A hit replaces the icon.
3. A file with no cached picture and no earlier failure (`thumbnails/fail/*`) goes to the thumbnailer that claims its type, found in
   `thumbnailers/*.thumbnailer` under `$XDG_DATA_HOME` and `$XDG_DATA_DIRS` (`Exec` with `%i %u %o %s`, `TryExec`, `MimeType`). The
   picture is made for the `large` class (256), stopped after 5 s, and put in the cache with `Thumb::URI` and `Thumb::MTime`, as
   every other program expects. A failure is recorded in `fail/bingux-files`.
4. At most 2 programs run at once and 40 files wait; a file asked for twice is asked for once.

A directory, a file that cannot be read and a type no program claims keep the icon. The QML's `metadata::custom-icon` (a GIO
attribute the Files application never sets) is not read.

## State messages (`StateMessage.qml`, `:1209-1224`)

A glyph, a 13 px title (`muted` when neutral, `text` otherwise), a 12 px `muted` detail and an optional "Try again" button, 12 px
inside all round.

| State               | Tone    | Glyph                      | Title                               | Detail                                | Action                                |
| ------------------- | ------- | -------------------------- | ----------------------------------- | ------------------------------------- | ------------------------------------- |
| Offline (no daemon) | warning | `network-offline-symbolic` | Search is not available             | Search keeps trying to reconnect.     | none                                  |
| No results          | neutral | `system-search-symbolic`   | No results                          | Try a different word, or fewer words. | none                                  |
| Failed with no rows | danger  | `dialog-error-symbolic`    | the error without its full stop     | none                                  | Try again, when the text is not blank |
| Partial             | warning | `dialog-warning-symbolic`  | Some search sources are unavailable | none                                  | none                                  |

The message sits under the field and replaces the list.

## Motion

Every duration is 0 under reduced motion and in the flat look.

| What                        | Property                 | From to            | Duration                    | Curve     | Trigger                                                                         | QML                                  |
| --------------------------- | ------------------------ | ------------------ | --------------------------- | --------- | ------------------------------------------------------------------------------- | ------------------------------------ |
| Card height and y           | node height and y        | previous to new    | 90 ms                       | out cubic | content size changes with the keyboard in the card                              | `:957-972`                           |
| Close                       | opacity                  | 1 to 0             | 65 ms                       | out cubic | the compositor's exit policy for `bingux-search` fades it (a popup motion here) | `:902-919`                           |
| Preview reveal              | opacity and x            | 0 to 1, 18 px to 0 | open 200 ms, close 150 ms   | out cubic | the preview opens or closes                                                     | `:1551-1557`                         |
| Selection chevron           | opacity, x               | 0 to 1, -24 to 0   | 230 ms                      | out cubic | a row becomes selected, once for each index since the card opened               | `SearchResult.qml:23-37`, `:431-449` |
| "Preview" label and chevron | x, rotation              | previous to new    | 180 ms                      | out cubic | the preview opens or closes                                                     | `:373-429`                           |
| Keyboard scroll             | list offset              | current to row     | 150 ms                      | out cubic | an arrow key moves the selection past the edge                                  | `:1375-1381`                         |
| Marquee                     | text offset              | 0 to width + 32    | 32 px a second, 800 ms rest | linear    | the row is selected 500 ms and its text overflows                               | `MarqueeText.qml`                    |
| Launch effect               | scale, opacity           | 1 to 4, 1 to 0     | 260 ms                      | out cubic | an activation: the row's icon, centred on the click or on the icon              | `SearchLaunchEffect.qml`             |
| Preview body                | opacity, x               | 0 to 1, 10 px to 0 | 180 ms                      | out cubic | the file changes                                                                | `SearchPreview.qml:80-90`            |
| File switch                 | opacity                  | 1 to 0             | 150 ms                      | out cubic | the selected file changes                                                       | `:32-52`                             |
| Page                        | opacity                  | 0 to 1             | 180 ms                      | out cubic | a raster arrives                                                                | `:318-336`                           |
| Zoom                        | zoom                     | previous to target | 180 ms                      | out cubic | the buttons or Ctrl+wheel                                                       | `:67-72`                             |
| Facts                       | reveal 0 to 1, expansion |                    | 260 ms, 180 ms              | out cubic | the first metadata arrives, the Information toggle                              | `:489-515`                           |
| Spinner                     | ring angle               | 0 to 360           | 850 ms                      | linear    | loading                                                                         | `PreviewSpinner.qml`                 |

Rows do not react to a stationary pointer while the card moves or the list scrolls (`pointerBlocked`, `:267`); after the model
changes a row takes the pointer only after fresh movement (`:1398-1422`).

## Keyboard and pointer

| Input                          | Action                                                                                                                       | QML                        |
| ------------------------------ | ---------------------------------------------------------------------------------------------------------------------------- | -------------------------- |
| Type                           | edit; every change sends a query at once, no debounce                                                                        | `:1081`                    |
| Up, Down, Shift+Tab            | move the selection, wrapping; the list scrolls to keep the row                                                               | `:1103-1111`               |
| Tab                            | put the selected title in the input (not in command mode, while waiting or activating)                                       | `:1100`, `:583-592`        |
| Return                         | activate the selected row; with no row and an error, ask again                                                               | `:1112-1123`               |
| Escape                         | command mode clears the text, otherwise close                                                                                | `:464-470`                 |
| Right at the end of the text   | open the preview of a previewable selected row                                                                               | `:1094`                    |
| Left, with the preview open    | close the preview                                                                                                            | `:1091`                    |
| Ctrl+L                         | select the text                                                                                                              | `:1097`                    |
| Menu, Shift+F10                | app menu of the selected application row                                                                                     | `:1083`                    |
| Ctrl+0, Ctrl+wheel             | reset the zoom, zoom the preview                                                                                             | `:1621-1637`               |
| Click a row                    | activate it, the launch effect starting at the click; in the right 96 px of the selected previewable row, toggle the preview | `SearchResult.qml:554-565` |
| Right-click an application row | the app menu: Open, Pin to dock or Unpin from dock                                                                           | `:71-125`                  |
| Move the pointer               | select the row under it (only on real movement)                                                                              | `:1398-1422`               |
| Wheel                          | over an overflowing path, scroll it; otherwise scroll the list                                                               | `SearchResult.qml:543-553` |

## Query flow (`:472-563`, `:781-880`)

1. Every text change cancels the running request, clears the error and sends `query` with limit 20. Old rows stay, dimmed, while
   new ones are awaited; the selection stays on row 0.
2. Empty text clears everything. Text that is only blank fails locally with "Enter search text." and text with a control character
   with "Search text is invalid."
3. Results arrive as `results` records (several with `complete: false`), are merged by `resultId`, sorted by score (descending),
   provider, title and id, cut to 20 and grouped. An empty partial batch keeps the old rows. A keyboard selection is kept by id.
4. An offline daemon clears the rows and shows the offline message; a reconnect sends the text again.
5. An activation sends `activate {resultId}` after the launch feedback started; `activated` closes the card; `error` puts the message
   on the row (a command: "Could not run `<command>`."). A web result is followed by a browser focus handoff. A timer of 3 s fails
   the row with "Opening timed out. Try again." and cancels.

Error messages by daemon code: `unavailable` "Search unavailable.", `unknown-result` "Result unavailable.", `invalid-request`
"Search failed.", `unsupported-protocol` "Search needs an update.", `provider-failed` on a query "Some search sources are
unavailable." (rows stay), anything else "Search failed.".

## Preview pane (`SearchPreview.qml`)

480 tall card, a 1 px margin round a column:

| Region   | Height                                            | Content                                                                                                                                                |
| -------- | ------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Header   | 52                                                | file icon 24x28, title 14 px semibold middle-elided, summary 11 px `muted` ("type · size", "Preview" until loaded)                                     |
| Rule     | 1                                                 | `outline`                                                                                                                                              |
| Viewport | fill                                              | `#222222` (dark; `#f4f4f4` light) with a tiled noise texture; pages, text, media or a table; a spinner while loading, centred 14 px `muted` error text |
| Rule     | 1                                                 | `outline`                                                                                                                                              |
| Toolbar  | 32                                                | label ("n / N", "First 256 KiB", "Preview"), background toggle, zoom out, `NNN%`, zoom in, fit; 28 px buttons                                          |
| Facts    | `(36 + min(rows * 21, 168) * expansion) * reveal` | "Information" with a rotating chevron; rows of 21 px: label 98 px 11 px `muted`, value 11 px medium right-aligned, a 1 px separator                    |

The facts, in order: Created (when the file system has one), Modified, Content created, Dimensions or Pages, Duration, Dimensions,
Codec, Tables, Resolution, Colour space, Colour profile, front matter, front matter warning, Where.

Behaviour: opened only by the user, follows the selection, closes with the card; zoom 0.5 to 4, buttons step by 1.25, Ctrl+wheel by
1.1; pages ask for a raster of `ceil(width x 2)` when within one viewport above or two below the visible part; the worker caches
(64 MiB), refuses files over `min(20 MB, previews.max_megabytes)`, and answers `info`, `page` and `table`.

## Data

| Value             | Source                                                                                                                                                                                                                                                                                                                               |
| ----------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Rows              | `bingux-searchd`, protocol v1 (newline-delimited JSON, records up to 64 KiB, unknown fields drop the connection): `query`, `activate`, `cancel` out; `results`, `error`, `activated` in                                                                                                                                              |
| Reconnect         | 250 ms doubling to 5 s, reset on a valid record; none without `XDG_RUNTIME_DIR`                                                                                                                                                                                                                                                      |
| Preview           | the worker `preview-document.py serve` (or `$BINGUX_PREVIEW_HELPER serve`): `{op:request,id,args}`, `{op:cancel,id}`, `{op:preload,paths}`; replies `{ready}`, `{id,data}`; restarted 500 ms after it exits                                                                                                                          |
| Pinned apps, dock | the menu reads `desktop.dock_apps.pinned_apps` from `bingux.toml` when it opens and asks the dock plugin with `bingux.dock.pin`, which owns pinning                                                                                                                                                                                  |
| File pictures     | the freedesktop thumbnail cache and the installed thumbnailers (see "File thumbnails")                                                                                                                                                                                                                                               |
| Launch feedback   | `org.gnoblin.LaunchFeedback.Begin` over D-Bus, 3000 ms                                                                                                                                                                                                                                                                               |
| Preferences       | `previews.enabled`, `previews.prewarm` and `previews.max_megabytes` from `bingux.toml`, through `bingux-config`: the card switches previews off, prepares nearby files in advance only with `prewarm`, and leaves out of that those over the megabyte limit (1 to 20). The worker refuses a file over the limit with its own message |
| Accent, scheme    | followed by the host                                                                                                                                                                                                                                                                                                                 |

## Plugin events and exports

| Name                                                               | Direction                          | Arguments                                  |
| ------------------------------------------------------------------ | ---------------------------------- | ------------------------------------------ |
| `bingux.panel.request`                                             | the bar to `search`                | panel, action, x, y, width, height, output |
| `bingux.panel.opened`, `bingux.panel.closed`                       | `search` to every plugin, and back | panel                                      |
| `search::open`, `search::close`, `search::toggle`, `search::query` | exports                            | none, none, none, text                     |

## Configuration

```kdl
search {
    path "/path/to/libbingux_shell_search.so"
    bar-height 32          // logical pixels the bar reserves, default 32
}
overview false         // the bundled overview opens on the same bare Super tap
```

## Not ported

| QML                                             | Reason                                                                                                                           |
| ----------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------- |
| Chat transcript, quick chat                     | dead code in the QML (`quickChatEnabled: false`)                                                                                 |
| Chrome reveal over a fullscreen window          | it depends on layer-shell ordering of other plugins' surfaces; Gnoblin orders them by band                                       |
| Preview of audio and video (`PreviewMedia.qml`) | the pane draws the file's facts and a message in place of the player: bingux-ui has no playback component (see "The media pane") |
| `metadata::custom-icon` of a file               | a GIO attribute that nothing in Bingux sets                                                                                      |
| Selection colour of the text field              | the field's own selection colour                                                                                                 |

Everything else of the QML surface is ported: the application menu (Open, Pin to dock), the clear button's tooltip, horizontal
wheel scrolling of a long path, the browser focus handoff after a web result, the 150 ms fade when the selected file changes, paging
of pages as the viewport reaches them, horizontal panning of a zoomed page, rich text (Markdown, HTML, CSV, mail, archive lists), the
database table pane with its chooser, the viewport's noise texture and file thumbnails.

## The media pane

`PreviewMedia.qml` played the selected audio or video file in the pane (a `MediaPlayer` with seek, volume and a poster). The plugin
shows the facts and a message instead, because bingux-ui draws no moving picture and plays no sound. The ways to close the gap:

| Option                                                            | What it is                                                                                                                                                                                           | For                                                                                                                                                                                                                | Against                                                                                                                                                                                                                                          |
| ----------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| A playback component in bingux-ui over libmpv's software renderer | `bingux_ui::media_view(path)`: an mpv handle (`bingux-media` already wraps one in `crates/media/src/mpv`) rendering into a pixel buffer that the tree draws as an image, with mpv's own audio output | One engine for the Media app and the pane, every codec, seeking and the first-frame code of `crates/media/src/thumbnail.rs` are there; no GL context in the plugin; a general component the other surfaces can use | libmpv and ffmpeg become run-time dependencies of the shell plugin and decode in its process (a hang in a decoder stalls the card); frame pacing needs the embed root to ask its host for a turn per frame; a software render and copy per frame |
| The same engine in a helper process                               | the preview worker (or a small Rust helper) decodes and sends raw frames over shared memory; the plugin draws them and sends play, pause and seek                                                    | A decoder crash or hang cannot touch the card; the plugin links nothing new                                                                                                                                        | A second protocol to design and keep; audio comes from the helper, so volume and device follow need their own path; more moving parts to start and stop with the card                                                                            |
| A poster and a button                                             | the first frame (the thumbnail of this document) and "Open in Media"                                                                                                                                 | Small, no new dependency                                                                                                                                                                                           | Not what the QML did: no playback in the pane                                                                                                                                                                                                    |
| A compositor-side video node                                      | the host places an external texture (dmabuf) in the card, fed by mpv's GL render                                                                                                                     | No copy, best frame pacing                                                                                                                                                                                         | Needs a Gnoblin node type for external textures and its lifetime rules; the largest piece of work                                                                                                                                                |

The first is the closest to the QML at the least cost; the second is the safest if decoders in the shell's process are unacceptable.
