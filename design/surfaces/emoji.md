# Surface: emoji

The emoji picker: a searchable grid card opened with `Super+period`. It is the Gnoblin plugin `shell/plugins/emoji`; it replaces
`EmojiPicker.qml`, `EmojiHost.qml`, `EmojiShell.qml` and `EmojiSearch.js` (line numbers are from `shell/bingux`).

## What the Gnoblin SDK cannot do yet

The picker's job in the QML is to put the chosen emoji into the focused text field. The plugin stops short of that, because the
SDK at the pinned revision (and at Gnoblin's head) has nothing for it, and the shell does not go round the gap (no key synthesis
of a hex code, no child process that types, no connection of its own to the compositor's text-input protocol).

| QML needs                           | QML                                                                    | What Gnoblin lacks                                                                                                                                                                                                                               |
| ----------------------------------- | ---------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Insert text into the focused client | `ShortcutSession.requestTextTarget`, `insertText` (`:278-308,369-389`) | a call that commits a string to the text input of the focused window (`input.text_target` and `input.insert_text` of the old socket API have no SDK form). The seat's `send_key` sends Linux key codes, which cannot type an arbitrary sequence. |
| Copy to the clipboard               | `Quickshell.clipboardText = emoji` when `copyOnSelect` (`:206-208`)    | any clipboard access for a plugin. `copyOnSelect` has no setting in the QML either, so nothing is lost today.                                                                                                                                    |
| Place the card under the caret      | `bingux.input-anchor`, `caret-anchor.py` (`:129-132,182-195`)          | the position of the focused text input's caret. The QML itself skips this under the native protocol (`:129-130`): the card is centred.                                                                                                           |

**Gnoblin API gap: insert text into the focused client.** What the plugin does with a choice: it puts the emoji first in the recents
(`recent.json`), emits the plugin event `bingux.emoji.chosen` (one text argument), and follows the QML's failed-insertion path
(`insertionFailed`, `EmojiPicker.qml:262-277`): the footer shows the reason in the danger colour ("Could not insert: Gnoblin cannot type
into the focused app yet.") and the picker stays up. The QML's other fallbacks do not apply: copying happens only with `copyOnSelect`, which
nothing sets, and the "Press Super+. again" notice and the "Emoji inserted" notification belong to a successful two-step insertion. The
"Could not insert emoji" notification of that path is not sent, because a plugin has no way to send one with the shell's app name yet.
A plugin or a Gnoblin call that can insert text listens for `bingux.emoji.chosen`. The footer's right side still says "Enter to insert".

## Corrections to the QML's docs

- `docs/emoji-picker.md` says the card is placed at the caret. Under the native protocol it never was (`EmojiPicker.qml:129-130`); the
  default position below is the only one.
- The card's fill is `popupSurface` (80 %), not the 55 % `docs/background-effects.md` gives: the picker sets no `surfaceColor`.
- `BINGUX_EMOJI_SHORTCUT` is read by nothing: the chord is fixed (`:361-368`).

## Surface

| Surface                  | Band    | Where                               | Size    | Keyboard | Input                                   |
| ------------------------ | ------- | ----------------------------------- | ------- | -------- | --------------------------------------- |
| `bingux-emoji` (carrier) | overlay | top left of the primary output      | 8x8     | no       | none, draws nothing                     |
| `bingux-emoji-card`      | overlay | a popup of the host, see "Position" | 440x408 | yes      | the card, and a click outside closes it |

The carrier only tells the plugin which output is primary. The card is a host popup with an outside-click catcher (the QML window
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
`bingux.emoji.chosen`, and `bingux.panel.opened` / `closed` with `"emoji"`. Another panel opening closes the picker, as `closePanelsExcept` did.

## Not done

- Insertion, clipboard and caret placement, above.
- The tooltips of the tone button and the categories (`ShellTooltip`): the shell has one tooltip card, in the top bar plugin, and no shared one yet.
- Cards narrower than 456 px or shorter than 380 px follow the QML's size rule, but the grid's cell size under a narrow card has no test.
- A recents file written by the QML is not read: its folder name depends on where Quickshell ran.

## Tests

- `src/catalogue.rs`, `src/model.rs`, `src/store.rs`, `src/surface.rs`: the search (the cases of `tests/emoji-search.test.mjs`), the key table above, the files, the position.
- `tests/contract.rs`: the card against Gnoblin's test compositor: position and size, the keyboard, the motion and its curves, a flat renderer, toggling,
  a choice kept and announced, Escape in the tone row, no writes while idle.
- `crates/ui/src/desktop/tests.rs`: the component at 1x and 2x in both schemes and the flat palette.
- `tests/desktop/session/test_emoji.py`: the plugin loaded by a headless Gnoblin with real input and screenshots.
