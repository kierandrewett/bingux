# Surface: emoji

The emoji picker: a searchable grid card opened with `Super+period`. It is the Gnoblin plugin `shell/plugins/emoji`; it replaces
`EmojiPicker.qml`, `EmojiHost.qml`, `EmojiShell.qml` and `EmojiSearch.js` (line numbers are from `shell/bingux`).

## Insertion

The picker's job is to put the chosen emoji into the focused text field, at its caret, and to open its card beside that caret. The QML did
both through the old socket API (`ShortcutSession.requestTextTarget`, `insertText`, `input.text_target` and `input.insert_text`), in two
steps (choose, then press the shortcut again in the field). A plugin of the native shell asks the compositor's seat instead; the seat
reads both from the application's own `zwp_text_input_v3`:

| What                              | Seat member                                                                                                                                           | Used for                                                                |
| --------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------- |
| Whether a field can be typed into | `Seat.text_input` (bool): the window with the keyboard has an enabled text field                                                                      | the wait before typing, and `bingux_shell_host::text_input::text_field` |
| The caret                         | `Seat.caret` (`list<double>`): x, y, width, height in layout pixels, empty when the field did not say                                                 | where the card opens (`bingux_shell_host::text_input::caret`)           |
| Typing                            | `Seat.commit_text(text)`: the compositor sends the enabled field `commit_string` and `done`, and answers `ok`, `no-text-input`, `locked` or `refused` | the choice (`bingux_shell_host::text_input::commit_text`)               |

**Where the card goes.** The caret and whether the window has a field are read when the card opens, before the card takes the keyboard
(the field is disabled then and the seat's `caret` is empty). With a caret, the card is placed as `PopupPlacement.place(..., Theme.gap,
12)` placed it: above the caret's line with a gap of 12 px, else below it, else beside it, its left edge 24 px left of the caret and
kept 8 px inside the output that holds the caret. The compositor maps the caret of a field in a popup of a window (a popover, an
address-bar popup) like that of a field in the window, so the picker has no case for it. With no caret (a field that did not say, a
window with no field, a field of a layer surface) it opens at the resting place of "Position". `emoji::status` has the caret that placed
the card (`caret`, null when it went to the resting place).

**How a choice is typed.** Choosing closes the card, which gives the keyboard back to the window that had it, and keeps the choice
(`shell/plugins/emoji/src/insert.rs`). That window enables its text field again, the compositor says so with `Seat.text_input`, and the
picker then calls `commit_text`. It never guesses the order of those two events: with a field already there it types at once, else it
waits for the seat's `text_input` to turn true. The picker keeps no copy of the field's state; the seat is read each time.

**When it cannot.** No clock decides anything. A card that opened over a window with no text field has nothing to type into, which the
picker knows when it opens: the choice is announced and the person is told at once, in the notification the QML sent ("Could not
insert emoji", with the reason; `bingux-shell-client notify-message`). A card that opened over a field waits for that field, and the
wait ends on an event: another window has the keyboard (the seat's `focus` names a window other than the one the card opened over), and
the choice is dropped with the same notification instead of being typed into a window the person did not choose. The compositor
refusing the call (`no-text-input`, `locked`, `refused`) is told the same way. The choice is in the recents either way and is announced
as the plugin event `bingux.emoji.chosen`. A newer choice, or a new card, replaces one that is still waiting.

**A gap.** The wait has no end when the keyboard comes back to the window the card opened over and that window never enables a text
field (the person clicked a button, not the field): the seat's `focus` names the window at once, and `text_input` is false until the
application's `enable` arrives a round trip later, so the plugin cannot tell "not yet" from "never". The choice is then typed whenever
a field of that window is next enabled. Gnoblin has no event that says a window has settled its text input after a focus change;
it is filed as [gnoblin#934](https://github.com/kierandrewett/gnoblin/issues/934), and the contract test
`a_window_that_has_the_keyboard_back_without_a_field_keeps_the_wait_until_the_seat_can_say_it_settled` pins the behaviour until it
exists. Opening the card again ends the wait.

## Corrections to the QML's docs

- `docs/emoji-picker.md` says the card is placed at the caret, and the QML did so only for text targets it could read
  (`EmojiPicker.qml:129-130`). The native picker reads the caret from the seat, so it does for every application that reports one.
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

| Part        | Value                                                                                                                                                                                                                      | QML                      |
| ----------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------ |
| Card        | radius 20, `popupSurface` fill, 1 px `outline` inside and 1 px `panelOuterOutline` outside, blur 20, no shadow                                                                                                             | `ShellPopup.qml:257-277` |
| Field       | fills the row, 40 high, padding 12, radius 8, `elevated`, a 1 px `outline` while focused, 14 px `text`, placeholder "Search emoji…" in `muted`                                                                             | `:503-540`               |
| Tone button | 40x40, `ControlCentreButtonSurface` radius 8, the hand in the chosen tone at 24 px, selected while the row is open                                                                                                         | `:541-626`               |
| Tone row    | 4 px under the button, right edge on the button's, padding 6, the popover surface (opaque), radius 10, 1 px `outline`, the raised shadow, on a paint layer of its own; six 36x38 buttons 2 px apart, radius 6, glyph 24 px | `:577-625`               |
| Categories  | eleven buttons of equal width, 32 high, 2 px apart, radius 8; "All emoji" and "Recently used" are 16 px symbolic icons, the rest 18 px glyphs                                                                              | `:628-684`               |
| Grid        | 8 columns of width/8, rows of 48; the button is the cell less 2 px each way; glyph 28 px; selection layer on the chosen one                                                                                                | `:685-733`               |
| Empty grid  | centred 14 px `muted`: the error, else "Your recent emoji will appear here" (Recently used, empty query), else "No matching emoji"                                                                                         | `:719-731`               |
| Footer      | 12 px: the chosen name (or the error in #ff737d) elided at the left, "Enter to insert" at the right, both `muted`                                                                                                          | `:734-750`               |

The glyphs are `Noto Color Emoji` (`:588,712`), as the QML names it.

## Motion

| What             | Property     | From | To                     | Duration | Curve    | When                                 | QML                       |
| ---------------- | ------------ | ---- | ---------------------- | -------- | -------- | ------------------------------------ | ------------------------- |
| Open, fade       | card opacity | 0    | 1                      | 160 ms   | OutCubic | the card opens                       | `ShellPopup.qml:112-135`  |
| Open, scale      | card scale   | 0.9  | 1                      | 160 ms   | OutCubic | the same, about the card's middle    | `:141-157`                |
| Close            | card opacity | 1    | 0                      | 120 ms   | OutCubic | the card closes, no scale            | `:158-169`                |
| Selection scroll | grid offset  | now  | the chosen row in view | 140 ms   | OutCubic | a key moved the choice (not a hover) | `EmojiPicker.qml:309-333` |

All are 0 under reduced motion (`BINGUX_REDUCED_MOTION=1`, the compositor's setting) and on a renderer with no `program` effects, which
also takes the flat palette. The open and the close are compositor-side timed writes on the popup's node (`PopupSpec::zoom_from` with
`zoom_origin` (0.5, 0.5) for the scale, which the host starts with the card's first picture); the scroll is `DeskMotion::GridScroll` through `ScrollController::glide_to_y` (the vendored controller's timed glide:
the duration and the curve are the theme's), from where the content is drawn. The list has one scroll position: a wheel turn, a drag or
another key takes the content over from the glide where it is drawn and at the speed it has (the QML stops its animation on
`onMovementStarted`), and a key under reduced motion jumps. The scroll bar shows while the content moves and fades out at rest, as the
QML's `ScrollBar.vertical` does.

**Where the tone row differs from the QML, on purpose (owner defect E7).** `EmojiPicker.qml:577-625` fills the row with `Theme.elevated`,
which is translucent in the glass look, so the grid and the categories showed through it and the owner saw "no proper background". The
port draws the popover surface, which is opaque in every look, with a raised shadow (`Elevation::Raised`, as the library's other
popovers have) on a paint layer of its own. The QML has no shadow. A parity pass must not put the translucent fill back.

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

`src/catalogue.rs` is `EmojiSearch.js` over `data/emoji-data.json` of the plugin (Unicode 17, 3,944 sequences, compiled in; the licence is
`data/emoji-data.LICENSE`, and `scripts/generate-emoji-data.py` regenerates the file from Unicode's `emoji-test.txt`). The sequences that differ by a skin
tone fold into one row (1,914 rows); the row shows the glyph of the chosen tone. A query is lower-cased, `:` and `_` become spaces, and every word must be
in the name, the keywords or the glyph; twelve aliases stand for a word (`lol` for laugh, `yes` for thumbs up). An exact name comes first,
then shorter names. "smile" finds only "cat with wry smile", as the reference shot shows.

## Data

| What      | Where                                         | Notes                                                                                   |
| --------- | --------------------------------------------- | --------------------------------------------------------------------------------------- |
| Recents   | `$XDG_STATE_HOME/bingux/emoji/recent.json`    | up to 32 strings under 64 UTF-16 units, newest first; mode 700 directory, atomic writes |
| Skin tone | `$XDG_STATE_HOME/bingux/emoji/skin-tone.json` | an integer 0 to 5                                                                       |

The QML kept them under Quickshell's state directory, in a folder named by a hash of the shell's path. Until the plugin has a file of its
own, it reads the recents and the skin tone the QML wrote from `<state>/quickshell/*/<shell id>/emoji/` (`EmojiHost.qml:27`); it checks each folder and uses the newest.
The first-login card (`window-tools`) already looks at `emoji/recent.json` in the new place.

## Exports and events

`emoji::open`, `emoji::close`, `emoji::status` (JSON; the QML's `emoji status` fields that still mean something, plus the card's rectangle),
`bingux.emoji.chosen` (the text, announced as the program starts), and `bingux.panel.opened` / `closed` with `"emoji"`. Another panel opening closes the picker, as `closePanelsExcept` did.

## Tooltips

The tone button's "Skin tone" and each category's name show on 500 ms of rest (`EmojiPicker.qml:566-570,677-681`) in a free popup above the
control and outside the card, as the QML's tips are: the picker's controls report where the pointer is (`EmojiActions::on_tip`, `EmojiTip`) and
the plugin drives the tooltip card the top bar and the sidebar use (`bingux_shell_panes::tooltip`), so the card's edge does not cut it. The
tone button's tip is held back while the tone row is open (`!tonePopup.opened`).

## Not done

- Cards narrower than 456 px or shorter than 380 px follow the QML's size rule; `a_narrow_emoji_card_has_eight_cells_an_eighth_of_its_grid_wide_each` (`crates/ui/src/desktop/tests.rs`) holds the grid's cell size at 284 by 380.
- Caret placement of the QML's 220 ms anchor wait (`EmojiPicker.qml:177-195`) is not kept: the card takes its place from the seat's caret when it opens.

Read since the first version: the recents and the skin tone the QML wrote, under
`<state>/quickshell/*/<shell id>/emoji/` (`EmojiHost.qml:27`; the folder's name depends on where Quickshell ran, so each is looked at and
the newest is used) until the plugin has a file of its own in `<state>/bingux/emoji`.

## Tests

- `src/catalogue.rs`, `src/model.rs`, `src/store.rs`, `src/surface.rs`: the search (the cases of `tests/emoji-search.test.mjs`), the key table above, the files, the position.
- `tests/contract.rs`: the card against Gnoblin's test compositor: position and size, the keyboard, the motion and its curves, a flat renderer, toggling,
  a choice kept, announced and typed and closing the card, a typing program that cannot start, Escape in the tone row, no writes while idle.
- `shell/tools/client` (`src/input.rs`) and `shell/tools/test-client`: the worker that types and the window with a text field that the session test types into.
- `crates/ui/src/desktop/emoji_tests.rs`: the component at 1x and 2x in both schemes and the flat palette, with a host that keeps the model's state the way the plugin does: the wheel and the keys scroll the grid, the tone row is a popover nothing shows through, it takes a press on a tone and closes with a press outside.
- `tests/desktop/session/test_emoji.py`: the plugin loaded by a headless Gnoblin with real input and screenshots; a choice is typed into the test
  client's text field twice, and a choice with no field says so in a notification read off the session bus; the wheel runs the grid to its ends and back, the keys scroll it, and the tone row is up, opaque and
  closed by a press outside, on both renderers at 1x and 2x.
