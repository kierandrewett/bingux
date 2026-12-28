# Surface: emoji

The emoji picker: a searchable grid card opened with `Super+period`. It is the Gnoblin plugin `shell/plugins/emoji`; it replaces
`EmojiPicker.qml`, `EmojiHost.qml`, `EmojiShell.qml` and `EmojiSearch.js` (line numbers are from `shell/bingux`).

## Insertion

The picker's job is to put the chosen emoji into the focused text field. A plugin has no call for it: the seat's `send_key` sends Linux
key codes, which cannot type an arbitrary sequence, and the shell does not synthesise keys of a hex code or upload a keymap. The QML
did not either: it asked the compositor for the text input of the focused window (`ShortcutSession.requestTextTarget`, `insertText`,
`input.text_target` and `input.insert_text` of the old socket API), in two steps (choose, then press the shortcut again in the field).
Gnoblin serves the standard route for it, to a program that is a client of the compositor:

| What                                  | Standard route Gnoblin serves                                                                                                                                                                                                                                                                                                                                                                                                   | Used here                                                                                                                                     |
| ------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------- |
| Commit text to the focused text field | `zwp_input_method_v2` with `zwp_text_input_v3`: `crates/protocols/zwp-input-method-v2/src/lib.rs:41` and `zwp-text-input-v3/src/lib.rs:71`; `crates/gnoblin-wayland/src/lib.rs` ("`zwp_text_input_v3` and `zwp_input_method_v2`": a text input is told it has focus, the input method is told when one is enabled, a `commit_string` reaches the focused text input). Not privileged (`crates/protocols/api/src/access.rs:137`) | **yes**: `bingux-shell-client insert-text`                                                                                                    |
| An input method that binds late       | the compositor keeps what a field enabled and replays it to an input method that binds after (`zwp-text-input-v3/src/lib.rs:15`, failure mode 3 at `:28`)                                                                                                                                                                                                                                                                       | what lets the picker close first and the program bind after it                                                                                |
| Key events with a keymap              | `zwp_virtual_keyboard_v1`: `crates/protocols/zwp-virtual-keyboard-v1/src/lib.rs:79`                                                                                                                                                                                                                                                                                                                                             | no: it types keys, and an emoji has none                                                                                                      |
| The clipboard                         | `ext-data-control-v1` (`crates/protocols/ext-data-control-v1/src/lib.rs:38`), `wlr-data-control-unstable-v1` (`zwlr-data-control-v1/src/lib.rs:33`), `wl_data_device_manager` (`wl-data-device-manager/src/lib.rs:67`)                                                                                                                                                                                                          | no: the QML copied only with `copyOnSelect`, which nothing sets                                                                               |
| The caret's place                     | `seat.caret` (`crates/gnoblin-schema/schema/tree/seat.toml:163-182`, `text_input`): the focused field's caret rectangle in layout pixels, empty when there is none or for a layer surface; `Seat::commit_text` types into the field (`docs/guides/text-fields-in-plugins.md`: read `caret` before the card opens, call `commit_text` after the field enables again)                                                             | not used by this plugin yet: it places the card by its default position and types through the client program (above); the route is open to it |

**How a choice is typed.** Two steps, as the QML does it (`EmojiPicker.qml:225-231,371-373`). Choosing closes the card and keeps the
emoji; a notice says "Emoji selected: Press Super+. again to insert it into the focused text field." The next press of the chord does
not open the card: it starts `bingux-shell-client insert-text EMOJI` (`shell/tools/client/src/input.rs`; `BINGUX_SHELL_CLIENT`, else
`<prefix>/libexec/bingux/bingux-shell-client`, else `PATH`) and, when the program ends well, says "Emoji inserted". The picker is gone and
the app has the keyboard, so its text input is enabled; the compositor activates the input method the program holds, and the program
commits the string and the serial and ends. A choice that failed stays kept for another press (`nativeInsertionFailed` leaves
`pendingNativeText`); a press while the program runs does nothing (`inserting`, `:279`). Every notice is sent as `ShellNotifications.send`
sends it (`shell_notify.py`): the `dialog-error-symbolic` icon, the `device.error` category and an HTML-escaped body. The program is a program for the reason the capture tool's is (`capture.md`, "Why a separate program"): a plugin
cannot be a Wayland client of its own compositor.

**When it cannot.** The program waits three seconds for a text field. With none, or with another input method already bound (IBus,
fcitx: the compositor gives a seat one, and says `unavailable` to the next), it sends the notification the QML sent
("Could not insert emoji", with the reason) and exits non-zero; a program that cannot be started gives the same notice. The choice is in
the recents at once and is announced as the plugin event `bingux.emoji.chosen`.

## Corrections to the QML's docs

- `docs/emoji-picker.md` says the card is placed at the caret. Under the native protocol it never was (`EmojiPicker.qml:129-130`); the
  default position below is the only one.
- The card's fill is `popupSurface` (80 %), not the 55 % `docs/background-effects.md` gives: the picker sets no `surfaceColor`.
- `BINGUX_EMOJI_SHORTCUT` is read by nothing: the chord is fixed (`:361-368`).

## Surface

| Surface             | Band    | Where                               | Size    | Keyboard | Input                                   |
| ------------------- | ------- | ----------------------------------- | ------- | -------- | --------------------------------------- |
| `bingux-emoji-card` | overlay | a popup of the host, see "Position" | 440x408 | yes      | the card, and a click outside closes it |

The plugin has no surface of its own: it reads the outputs from the compositor when it opens (`bingux_shell_host::outputs`). The card is a host popup with an outside-click catcher (the QML window
covered its output with an input region for the same purpose, `ShellPopup.qml:199-217`), no keyboard grab, so `Super+period` still
reaches the compositor and closes the card.

### Position

`place` in `src/surface.rs` is `ShellPopup.qml:52-56,243-246` with `EmojiPicker.qml:15-18`: width `min(440, W - 16)`, height
`min(408, min(0.8 H, H - 112 - 40), H - 16)`, `x = (W - 440) / 2` and `y = (H - 408) * 0.32`, then `x` kept 8 px inside the sides and `y`
between 40 (bar and gap) and `H - 112 - height` (dock clearance 104 and a gap). On 1920x1080 that is (740, 215, 440, 408). The card
is on the primary output, else the first; the QML used `Quickshell.screens[0]`.

## Card

`bingux_ui::desktop::emoji_picker` on `popup_card(..).draw(ChromeDraw::Host)` (taxonomy: Containers, Desktop surfaces, "Emoji picker").
Content 408x376 inside the 16 px padding, 8 px between the rows.

| Part        | Value                                                                                                                                                    | QML                      |
| ----------- | -------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------ |
| Card        | radius 20, `popupSurface` fill, 1 px `outline` inside and 1 px `panelOuterOutline` outside, blur 20, no shadow                                           | `ShellPopup.qml:257-277` |
| Field       | fills the row, 40 high, padding 12, radius 8, `elevated`, a 1 px `outline` while focused, 14 px `text`, placeholder "Search emoji…" in `muted`           | `:503-540`               |
| Tone button | 40x40, `ControlCentreButtonSurface` radius 8, the hand in the chosen tone at 24 px, selected while the row is open                                       | `:541-626`               |
| Tone row    | 4 px under the button, right edge on the button's, padding 6, `elevated`, radius 10, 1 px `outline`; six 36x38 buttons 2 px apart, radius 6, glyph 24 px | `:577-625`               |
| Categories  | eleven buttons of equal width, 32 high, 2 px apart, radius 8; "All emoji" and "Recently used" are 16 px symbolic icons, the rest 18 px glyphs            | `:628-684`               |
| Grid        | 8 columns of width/8, rows of 48; the button is the cell less 2 px each way; glyph 28 px; selection layer on the chosen one                              | `:685-733`               |
| Empty grid  | centred 14 px `muted`: the error, else "Your recent emoji will appear here" (Recently used, empty query), else "No matching emoji"                       | `:719-731`               |
| Footer      | 12 px: the chosen name (or the error in #ff737d) elided at the left, "Enter to insert" at the right, both `muted`                                        | `:734-750`               |

The glyphs are `Noto Color Emoji` (`:588,712`), as the QML names it.

## Motion

| What             | Property     | From | To                     | Duration | Curve    | When                                 | QML                       |
| ---------------- | ------------ | ---- | ---------------------- | -------- | -------- | ------------------------------------ | ------------------------- |
| Open, fade       | card opacity | 0    | 1                      | 160 ms   | OutCubic | the card opens                       | `ShellPopup.qml:112-135`  |
| Open, scale      | card scale   | 0.9  | 1                      | 160 ms   | OutCubic | the same, about the card's middle    | `:141-157`                |
| Close            | card opacity | 1    | 0                      | 120 ms   | OutCubic | the card closes, no scale            | `:158-169`                |
| Selection scroll | grid offset  | now  | the chosen row in view | 140 ms   | OutCubic | a key moved the choice (not a hover) | `EmojiPicker.qml:309-333` |

All are 0 under reduced motion (`BINGUX_REDUCED_MOTION=1`, the compositor's setting) and on a renderer with no `program` effects, which
also takes the flat palette. The open and the close are compositor-side timed writes on the popup's node (`Handle::zoom_popup` is new
for the scale); the scroll is repainted by the grid.

## Keys

All keys go to the model (`src/model.rs`) before the tree, because the field would move its caret on Left and Right. The model has
four places for the keyboard: the field, the tone button, the selected category's button and, while the row is open, one tone option.

| Key         | Field                                                | Tone button     | Category button                                   | Tone option            |
| ----------- | ---------------------------------------------------- | --------------- | ------------------------------------------------- | ---------------------- |
| Left, Right | choice -1, +1 (clamped)                              |                 | previous, next category (wraps), keyboard follows | previous, next (wraps) |
| Down        | choice +8                                            |                 | choice 0, grid to the top, back to the field      |                        |
| Up          | choice -8; from the first row to the category button |                 | back to the field                                 |                        |
| Tab         | tone button                                          | category button | choice 0, field                                   |                        |
| Shift+Tab   | category button (the chain wraps)                    | field           | field                                             |                        |
| Return      | choose                                               | open the row    | choice 0, field                                   | choose that tone       |
| Space       |                                                      | open the row    | choose the category, field                        | choose that tone       |
| Escape      | close the card                                       | close the card  | close the card                                    | close the row          |

A new query, category or tone makes a new list: the first emoji is chosen and the grid goes to the top. A hover chooses the emoji
under the pointer without scrolling. A press outside the open row closes it, and a press on the tone button while it is open leaves it open
(the QML closes it on the press and the click opens it again).

## Search

`src/catalogue.rs` is `EmojiSearch.js` over `emoji-data.json` (Unicode 17, 3,944 sequences, compiled in). The sequences that differ by a skin
tone fold into one row (1,914 rows); the row shows the glyph of the chosen tone. A query is lower-cased, `:` and `_` become spaces, and every word must be
in the name, the keywords or the glyph; twelve aliases stand for a word (`lol` for laugh, `yes` for thumbs up). An exact name comes first,
then shorter names. "smile" finds only "cat with wry smile", as the reference shot shows.

## Data

| What      | Where                                         | Notes                                                                                   |
| --------- | --------------------------------------------- | --------------------------------------------------------------------------------------- |
| Recents   | `$XDG_STATE_HOME/bingux/emoji/recent.json`    | up to 32 strings under 64 UTF-16 units, newest first; mode 700 directory, atomic writes |
| Skin tone | `$XDG_STATE_HOME/bingux/emoji/skin-tone.json` | an integer 0 to 5                                                                       |

The QML kept them under Quickshell's state directory, in a folder named by a hash of the shell's path; the plugin starts with no recents.
The first-login card (`window-tools`) already looks at `emoji/recent.json` in the new place.

## Exports and events

`emoji::open`, `emoji::close`, `emoji::status` (JSON; the QML's `emoji status` fields that still mean something, plus the card's rectangle),
`bingux.emoji.chosen` (the text, announced as the program starts), and `bingux.panel.opened` / `closed` with `"emoji"`. Another panel opening closes the picker, as `closePanelsExcept` did.

## Not done

The tone button's "Skin tone" and each category's name show on 500 ms of rest (`EmojiPicker.qml:566-570,677-681`) in a free popup above the control and outside the card, as the QML's tips are: the picker's controls report where the pointer is (`EmojiActions::on_tip`, `EmojiTip`) and the plugin drives the tooltip card the top bar and the sidebar use (`bingux_shell_panes::tooltip`), so the card's edge does not cut it. The tone button's tip is held back while the tone row is open (`!tonePopup.opened`).

- Caret placement, above. Not a Gnoblin gap: `seat.caret` reads the focused field's caret rectangle and `Seat::commit_text` types
  into it, so the card can be put at the caret and the QML's 220 ms anchor wait (`EmojiPicker.qml:177-195`) can be kept. The plugin does not use
  them yet; the QML skips the caret too under the native protocol (`:129-130`).
- Cards narrower than 456 px or shorter than 380 px follow the QML's size rule; `a_narrow_emoji_card_has_eight_cells_an_eighth_of_its_grid_wide_each` (`crates/ui/src/desktop/tests.rs`) holds the grid's cell size at 284 by 380.

Read since the first version: the recents and the skin tone the QML wrote, under
`<state>/quickshell/*/<shell id>/emoji/` (`EmojiHost.qml:27`; the folder's name depends on where Quickshell ran, so each is looked at and
the newest is used) until the plugin has a file of its own in `<state>/bingux/emoji`.

## Tests

- `src/catalogue.rs`, `src/model.rs`, `src/store.rs`, `src/surface.rs`: the search (the cases of `tests/emoji-search.test.mjs`), the key table above, the files, the position.
- `tests/contract.rs`: the card against Gnoblin's test compositor: position and size, the keyboard, the motion and its curves, a flat renderer, toggling,
  a choice kept, announced and typed and closing the card, a typing program that cannot start, Escape in the tone row, no writes while idle.
- `shell/tools/client` (`src/input.rs`) and `shell/tools/test-client`: the worker that types and the window with a text field that the session test types into.
- `crates/ui/src/desktop/tests.rs`: the component at 1x and 2x in both schemes and the flat palette.
- `tests/desktop/session/test_emoji.py`: the plugin loaded by a headless Gnoblin with real input and screenshots; a choice is typed into the test
  client's text field twice, and a choice with no field says so in a notification read off the session bus.
