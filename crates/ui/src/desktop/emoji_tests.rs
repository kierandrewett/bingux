//! The emoji picker, rendered with a host that keeps the model's state the way the plugin does (`shell/plugins/emoji`), at 1x and 2x
//! in the glass look and the flat palette: the grid scrolls with the wheel and the keys, and the row of skin tones is a card of its
//! own that nothing shows through.
//!
//! Set `BINGUX_DESKTOP_SHOTS` to a directory and every frame is also written there.

use std::rc::Rc;

use super::*;

/// The card's size, and the room the stage leaves round it.
const CARD: (f32, f32) = (EMOJI_CARD_WIDTH, EMOJI_CARD_HEIGHT);
const STAGE: (f32, f32) = (CARD.0 + 2.0 * M, CARD.1 + 2.0 * M);

/// How many emoji the catalogue's rows stand for here: more than the grid shows at once, by far.
const COUNT: usize = 400;

fn glyph(index: usize) -> String {
    // The pictographs of U+1F300 on: all of them are emoji with a colour glyph.
    char::from_u32(0x1F300 + index as u32)
        .expect("a scalar value")
        .to_string()
}

fn cells() -> Rc<Vec<EmojiCell>> {
    Rc::new(
        (0..COUNT)
            .map(|index| EmojiCell {
                emoji: glyph(index),
                name: format!("emoji {index}"),
            })
            .collect(),
    )
}

/// What the plugin's model does with what the picker reports, as far as the picker can tell: a hover chooses, the tone button opens
/// the row (and leaves it open when it is pressed again), a press outside closes it, a tone is chosen and a key moves the choice and
/// says so with a new `reveal`.
#[derive(PartialEq)]
struct Host;

impl Component for Host {
    fn render(&self) -> impl IntoElement {
        let cells = use_hook(cells);
        let mut selected = use_state(|| 0usize);
        let mut tone = use_state(|| 0usize);
        let mut focus = use_state(|| EmojiFocus::Search);
        let mut reveal = use_state(|| 0u64);
        let reset = use_state(|| 0u64);
        let view = EmojiView {
            query: String::new(),
            cells,
            selected: selected(),
            category: String::new(),
            tone: tone(),
            tone_open: matches!(focus(), EmojiFocus::ToneOption(_)),
            focus: focus(),
            error: String::new(),
            empty: "No matching emoji".to_owned(),
            hint: "Enter to insert".to_owned(),
            reveal: reveal(),
            reset: reset(),
        };
        let actions = EmojiActions {
            on_query: EventHandler::new(|_: String| {}),
            on_hover: EventHandler::new(move |index: usize| selected.set(index)),
            on_choose: EventHandler::new(move |index: usize| selected.set(index)),
            on_category: EventHandler::new(|_: String| {}),
            on_tone_button: EventHandler::new(move |()| focus.set(EmojiFocus::ToneOption(tone()))),
            on_tone: EventHandler::new(move |index: usize| {
                tone.set(index);
                focus.set(EmojiFocus::Search);
            }),
            on_outside: EventHandler::new(move |()| {
                if matches!(focus(), EmojiFocus::ToneOption(_)) {
                    focus.set(EmojiFocus::Search);
                }
            }),
        };
        rect()
            .expanded()
            .on_global_key_down(move |event: Event<KeyboardEventData>| match &event.key {
                Key::Named(NamedKey::ArrowDown) => {
                    selected.set((selected() + EMOJI_COLUMNS).min(COUNT - 1));
                    reveal.set(reveal() + 1);
                }
                Key::Named(NamedKey::ArrowUp) => {
                    selected.set(selected().saturating_sub(EMOJI_COLUMNS));
                    reveal.set(reveal() + 1);
                }
                _ => {}
            })
            .child(
                popup_card(emoji_picker(view, actions).into_element())
                    .draw(ChromeDraw::Tree)
                    .width_px(CARD.0)
                    .height_px(CARD.1),
            )
    }
}

fn host() -> Element {
    Host.into_element()
}

fn picker(scale: f32, scheme: Scheme, flat: bool) -> Shot {
    render("emoji", host, STAGE, scale, scheme, flat)
}

/// Where the grid is, in logical pixels.
fn grid_of(shot: &mut Shot) -> freya::torin::prelude::Area {
    area_of(&shot.tree(), Some("EmojiGrid"), None)
}

/// The top edge of the tile that shows `glyph`, `None` when no tile does (it is scrolled out of the rendered rows).
fn tile_top(shot: &mut Shot, glyph: &str) -> Option<f32> {
    shot.tree()
        .nodes
        .iter()
        .find(|node| node.text.as_deref() == Some(glyph))
        .and_then(|node| node.area)
        .map(|area| area.min_y())
}

fn turn(shot: &mut Shot, at: (f32, f32), dy: f64, times: usize) {
    for _ in 0..times {
        shot.shot.runner().scroll(
            ((at.0 * shot.scale) as f64, (at.1 * shot.scale) as f64),
            (0.0, dy),
        );
        shot.shot.settle(Duration::from_millis(200));
    }
}

/// Turns the wheel by `dy` until the picture stops changing: the content is at the end it was sent to.
fn run_out(shot: &mut Shot, at: (f32, f32), dy: f64) {
    let mut last = shot.bitmap().bytes;
    for _ in 0..120 {
        turn(shot, at, dy, 1);
        let now = shot.bitmap().bytes;
        if now == last {
            return;
        }
        last = now;
    }
    panic!("the grid never came to rest under a wheel turned {dy}");
}

fn centre(area: freya::torin::prelude::Area) -> (f32, f32) {
    (
        area.min_x() + area.width() / 2.0,
        area.min_y() + area.height() / 2.0,
    )
}

/// What an owner's tone button press does: the pointer goes over the button and presses it.
fn press_tone_button(shot: &mut Shot) {
    let at = centre(area_of(&shot.tree(), Some("EmojiToneButton"), None));
    shot.shot.click(at.0 * shot.scale, at.1 * shot.scale);
    shot.shot.settle(Duration::from_millis(400));
}

/// `EmojiPicker.qml:685-733`, a `GridView` with `boundsBehavior: Flickable.StopAtBounds`: the wheel moves the grid, and stops at both ends.
#[test]
fn the_wheel_scrolls_the_grid_and_stops_at_both_ends() {
    for (scheme, flat, scale) in LOOKS {
        let mut shot = picker(scale, scheme, flat);
        let first = glyph(0);
        let top = tile_top(&mut shot, &first).expect("the first emoji is on show");
        let grid = grid_of(&mut shot);
        let over = centre(grid);
        turn(&mut shot, over, -50.0, 3);
        shot.show("scrolled");
        let moved = top - tile_top(&mut shot, &first).unwrap_or(f32::NEG_INFINITY);
        assert!(
            moved > 40.0,
            "the grid moved up under the wheel ({scale}x): {moved} px"
        );
        // As far as it goes: 400 emoji are 50 rows.
        let content = (COUNT.div_ceil(EMOJI_COLUMNS)) as f32 * EMOJI_CELL_HEIGHT;
        run_out(&mut shot, over, -50.0);
        let last = glyph(COUNT - 1);
        let bottom = tile_top(&mut shot, &last).expect("the last emoji is on show at the end");
        assert!(
            (bottom + EMOJI_CELL_HEIGHT - (grid.min_y() + grid.height())).abs() < 2.0,
            "the last row ends at the grid's bottom edge ({scale}x): {bottom}, content {content}"
        );
        shot.show("end");
        run_out(&mut shot, over, 50.0);
        let back = tile_top(&mut shot, &first).expect("the first emoji is back");
        assert!((back - top).abs() < 1.0, "it stops at the top: {back}");
    }
}

/// A scroll with the pointer over the grid keeps going after the pointer has chosen a tile under it (the model changes on every hover
/// and the picker draws again).
#[test]
fn the_wheel_keeps_scrolling_while_the_pointer_chooses_tiles_under_it() {
    let mut shot = picker(1.0, Scheme::PreferDark, false);
    let first = glyph(0);
    let top = tile_top(&mut shot, &first).expect("the first emoji is on show");
    let grid = grid_of(&mut shot);
    let over = centre(grid);
    let mut last = top;
    for step in 0..6 {
        let at = (over.0 + (step % 2) as f32 * 30.0, over.1);
        shot.shot.hover(at.0, at.1);
        turn(&mut shot, at, -50.0, 1);
        let now = tile_top(&mut shot, &first).unwrap_or(f32::NEG_INFINITY);
        assert!(
            now < last,
            "step {step}: the grid moved on, {last} to {now}"
        );
        last = now;
    }
}

/// `EmojiPicker.qml:309-333`: a key that moves the choice off the screen brings its row into view.
#[test]
fn the_keys_bring_the_chosen_row_into_view() {
    let mut shot = picker(1.0, Scheme::PreferDark, false);
    let grid = grid_of(&mut shot);
    for _ in 0..12 {
        shot.shot.key(Key::Named(NamedKey::ArrowDown));
        shot.shot.settle(Duration::from_millis(250));
    }
    shot.show("keys");
    let chosen = glyph(12 * EMOJI_COLUMNS);
    let top = tile_top(&mut shot, &chosen).expect("the chosen row is rendered");
    assert!(
        top >= grid.min_y() - 1.0 && top + EMOJI_CELL_HEIGHT <= grid.min_y() + grid.height() + 1.0,
        "the chosen row is inside the grid: {top} in {grid:?}"
    );
    // The wheel still moves the grid after the keys have.
    let before = tile_top(&mut shot, &chosen).unwrap();
    turn(&mut shot, centre(grid), 50.0, 2);
    let after = tile_top(&mut shot, &chosen).unwrap_or(f32::INFINITY);
    assert!(
        after > before + 40.0,
        "the wheel moved it after the keys: {before} to {after}"
    );
}

/// How many pixels of the logical rectangle are far from grey: what a colour glyph has and a card has not.
fn coloured(shot: &mut Shot, (left, top, right, bottom): (f32, f32, f32, f32)) -> usize {
    let bitmap = shot.bitmap();
    let scale = shot.scale;
    let mut count = 0;
    for py in (top * scale) as usize..(bottom * scale) as usize {
        for px in (left * scale) as usize..(right * scale) as usize {
            let pixel = bitmap.pixel(px, py);
            let channels = [pixel.r(), pixel.g(), pixel.b()];
            let spread = channels.iter().max().unwrap() - channels.iter().min().unwrap();
            // The accent of the selection and the outline are tints of at most this much.
            if spread > 48 {
                count += 1;
            }
        }
    }
    count
}

/// `EmojiPicker.qml:577-625`: the row of tones hangs under the button, 4 px below it and right-aligned to it, and it is a card of
/// its own: what is under it (the category glyphs, the first row of the grid) does not show through its padding or the gaps.
#[test]
fn the_tone_row_is_a_card_nothing_shows_through() {
    for (scheme, flat, scale) in LOOKS {
        let mut shot = picker(scale, scheme, flat);
        press_tone_button(&mut shot);
        shot.show("tones");
        let tree = shot.tree();
        let button = area_of(&tree, Some("EmojiToneButton"), None);
        let row = area_of(&tree, Some("EmojiToneRow"), None);
        assert!(
            (row.min_y() - (button.max_y() + 4.0)).abs() < 1.0,
            "the row hangs 4 px under the button ({scale}x): {row:?} under {button:?}"
        );
        assert!(
            (row.max_x() - button.max_x()).abs() < 1.0,
            "it ends at the button's right edge ({scale}x): {row:?} against {button:?}"
        );
        assert!(
            (row.width() - 224.0).abs() < 1.0 && (row.height() - 50.0).abs() < 1.0,
            "six 36 by 38 tones, 2 px apart, in 6 px of padding ({scale}x): {row:?}"
        );
        // The padding above and below the tones and the 2 px gaps between them: no glyph of what is behind.
        let options: Vec<_> = tree
            .nodes
            .iter()
            .filter(|node| node.a11y.component.as_deref() == Some("EmojiToneOption"))
            .filter_map(|node| node.area)
            .collect();
        assert_eq!(options.len(), 6, "six tones");
        let inside = (
            row.min_x() + 1.0,
            row.min_y() + 1.0,
            row.max_x() - 1.0,
            row.max_y() - 1.0,
        );
        let all = coloured(&mut shot, inside);
        let tones: usize = options
            .iter()
            .map(|area| {
                coloured(
                    &mut shot,
                    (area.min_x(), area.min_y(), area.max_x(), area.max_y()),
                )
            })
            .sum();
        assert_eq!(
            all - tones,
            0,
            "{} coloured pixels outside the six tones in the row's padding ({scale}x, flat {flat}): what is under shows through",
            all - tones
        );
    }
}

/// The row opens with the button and stays open while the button is pressed again, it closes with a press outside it, and a tone
/// closes it and shows on the button.
#[test]
fn the_tone_row_opens_stays_and_closes() {
    let mut shot = picker(1.0, Scheme::PreferDark, false);
    let rows = |shot: &mut Shot| {
        shot.tree()
            .nodes
            .iter()
            .filter(|node| node.a11y.component.as_deref() == Some("EmojiToneOption"))
            .count()
    };
    assert_eq!(rows(&mut shot), 0, "closed at first");
    press_tone_button(&mut shot);
    assert_eq!(rows(&mut shot), 6, "the button opens the row");
    press_tone_button(&mut shot);
    assert_eq!(rows(&mut shot), 6, "the button leaves it open");
    let grid = centre(grid_of(&mut shot));
    shot.shot.click(grid.0, grid.1);
    shot.shot.settle(Duration::from_millis(300));
    assert_eq!(rows(&mut shot), 0, "a press outside closes it");
    press_tone_button(&mut shot);
    let tone = area_of(&shot.tree(), Some("EmojiToneOption"), None);
    // The first of the six: the default tone, then the second.
    let second = shot
        .tree()
        .nodes
        .iter()
        .filter(|node| node.a11y.component.as_deref() == Some("EmojiToneOption"))
        .filter_map(|node| node.area)
        .nth(1)
        .unwrap();
    assert!(second.min_x() > tone.min_x(), "the tones go left to right");
    let at = centre(second);
    shot.shot.click(at.0, at.1);
    shot.shot.settle(Duration::from_millis(300));
    assert_eq!(rows(&mut shot), 0, "a tone closes the row");
}
