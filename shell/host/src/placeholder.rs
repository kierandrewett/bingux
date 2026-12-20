//! A content with no UI toolkit behind it: a fill and a few rectangles that react to the pointer.
//!
//! It stands in where a real component is not available yet, and is what the host's own tests and the `hello` plugin draw.
//! It is a content like any other: it paints only what changed (a hover repaints one rectangle, not the card) and wants no
//! frame while nothing happens.

use std::time::Instant;

use crate::content::{Button, Content, Cursor, Damage, Frame, Input};
use crate::look::Caps;
use crate::place::Rect;
use crate::stage::Rgba;

/// A rectangle that lights when the pointer is over it and presses when it is held.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Block {
    /// Where it is, in the content's logical pixels.
    pub rect: Rect,
    /// Its colour at rest.
    pub idle: Rgba,
    /// Its colour under the pointer.
    pub hover: Rgba,
    /// Its colour while a button is held on it.
    pub pressed: Rgba,
}

/// The state of the pointer on a block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Touch {
    Away,
    Over(usize),
    Held(usize),
}

/// A solid fill with blocks on it.
pub struct Placeholder {
    fill: Rgba,
    blocks: Vec<Block>,
    on_activate: Box<dyn FnMut(usize)>,
    on_key: Box<dyn FnMut(&str)>,
    label: String,
    touch: Touch,
    size: (f64, f64),
    scale: f64,
    /// Which rectangles to repaint: `None` is the whole picture.
    pending: Pending,
}

#[derive(Clone, Debug, PartialEq)]
enum Pending {
    Nothing,
    Blocks(Vec<usize>),
    Everything,
}

impl Placeholder {
    /// A fill of `fill` with `blocks` on it. `on_activate` hears the index of a block that was clicked (pressed and released on
    /// it), and `on_key` the name of each key that went down.
    pub fn new(
        fill: Rgba,
        blocks: Vec<Block>,
        label: &str,
        on_activate: impl FnMut(usize) + 'static,
        on_key: impl FnMut(&str) + 'static,
    ) -> Self {
        Self {
            fill,
            blocks,
            on_activate: Box::new(on_activate),
            on_key: Box::new(on_key),
            label: label.to_owned(),
            touch: Touch::Away,
            size: (0.0, 0.0),
            scale: 1.0,
            pending: Pending::Everything,
        }
    }

    fn block_at(&self, x: f64, y: f64) -> Option<usize> {
        self.blocks
            .iter()
            .position(|block| block.rect.contains(x, y))
    }

    fn touch_to(&mut self, touch: Touch) {
        if self.touch == touch {
            return;
        }
        let mut changed = Vec::new();
        for state in [self.touch, touch] {
            if let Touch::Over(index) | Touch::Held(index) = state {
                changed.push(index);
            }
        }
        self.touch = touch;
        match &mut self.pending {
            Pending::Everything => {}
            Pending::Nothing => self.pending = Pending::Blocks(changed),
            Pending::Blocks(blocks) => blocks.extend(changed),
        }
    }

    fn colour_of(&self, index: usize) -> Rgba {
        let block = &self.blocks[index];
        match self.touch {
            Touch::Held(held) if held == index => block.pressed,
            Touch::Over(over) | Touch::Held(over) if over == index => block.hover,
            _ => block.idle,
        }
    }
}

/// `colour` premultiplied, as the four bytes of a pixel.
fn premultiplied(colour: Rgba) -> [u8; 4] {
    let alpha = u32::from(colour.a);
    let scale = |channel: u8| ((u32::from(channel) * alpha + 127) / 255) as u8;
    [scale(colour.r), scale(colour.g), scale(colour.b), colour.a]
}

/// Fills `rect` (in logical pixels, at `scale`) of `frame` with `colour`; returns the pixels it covered.
fn fill(frame: &mut Frame, rect: Rect, scale: f64, colour: Rgba) -> [u32; 4] {
    let (width, height) = (frame.width(), frame.height());
    let left = ((rect.x * scale).round().max(0.0) as u32).min(width);
    let top = ((rect.y * scale).round().max(0.0) as u32).min(height);
    let right = ((rect.right() * scale).round().max(0.0) as u32).min(width);
    let bottom = ((rect.bottom() * scale).round().max(0.0) as u32).min(height);
    let pixel = premultiplied(colour);
    let stride = width as usize * 4;
    let rows = frame.rows_mut();
    for y in top..bottom {
        let start = y as usize * stride + left as usize * 4;
        let run = (right.saturating_sub(left)) as usize * 4;
        for pixel_slot in rows[start..start + run].as_chunks_mut::<4>().0 {
            *pixel_slot = pixel;
        }
    }
    [
        left,
        top,
        right.saturating_sub(left),
        bottom.saturating_sub(top),
    ]
}

impl Content for Placeholder {
    fn resize(&mut self, width: f64, height: f64, scale: f64, _caps: &Caps) {
        self.size = (width, height);
        self.scale = scale;
        self.pending = Pending::Everything;
    }

    fn input(&mut self, input: &Input) {
        match input {
            Input::PointerEnter { x, y } | Input::PointerMove { x, y } => {
                let next = match self.touch {
                    Touch::Held(held) => Touch::Held(held),
                    _ => self.block_at(*x, *y).map_or(Touch::Away, Touch::Over),
                };
                self.touch_to(next);
            }
            Input::PointerLeave => {
                if !matches!(self.touch, Touch::Held(_)) {
                    self.touch_to(Touch::Away);
                }
            }
            Input::PointerButton {
                x,
                y,
                button: Button::Left,
                pressed: true,
            } => {
                if let Some(index) = self.block_at(*x, *y) {
                    self.touch_to(Touch::Held(index));
                }
            }
            Input::PointerButton {
                x,
                y,
                button: Button::Left,
                pressed: false,
            } => {
                if let Touch::Held(index) = self.touch {
                    let still_over = self.block_at(*x, *y) == Some(index);
                    self.touch_to(if still_over {
                        Touch::Over(index)
                    } else {
                        Touch::Away
                    });
                    if still_over {
                        (self.on_activate)(index);
                    }
                }
            }
            Input::Key {
                key, pressed: true, ..
            } => (self.on_key)(key),
            _ => {}
        }
    }

    fn next_frame_due(&self) -> Option<Instant> {
        None
    }

    fn render(&mut self, frame: &mut Frame) -> Damage {
        let scale = self.scale;
        let pending = std::mem::replace(&mut self.pending, Pending::Nothing);
        match pending {
            Pending::Nothing => Damage::none(),
            Pending::Everything => {
                let whole = Rect::new(0.0, 0.0, self.size.0, self.size.1);
                fill(frame, whole, scale, self.fill);
                for index in 0..self.blocks.len() {
                    fill(frame, self.blocks[index].rect, scale, self.colour_of(index));
                }
                Damage::full(frame)
            }
            Pending::Blocks(mut blocks) => {
                blocks.sort_unstable();
                blocks.dedup();
                Damage(
                    blocks
                        .into_iter()
                        .map(|index| {
                            fill(frame, self.blocks[index].rect, scale, self.colour_of(index))
                        })
                        .collect(),
                )
            }
        }
    }

    fn cursor(&self) -> Cursor {
        match self.touch {
            Touch::Away => Cursor::Default,
            Touch::Over(_) | Touch::Held(_) => Cursor::Pointer,
        }
    }

    fn label(&self) -> String {
        self.label.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    const FILL: Rgba = Rgba::new(10, 20, 30, 255);
    const IDLE: Rgba = Rgba::new(100, 100, 100, 255);
    const HOVER: Rgba = Rgba::new(150, 150, 150, 255);
    const PRESSED: Rgba = Rgba::new(200, 200, 200, 255);

    fn make() -> (Placeholder, Rc<RefCell<Vec<usize>>>) {
        let clicks = Rc::new(RefCell::new(Vec::new()));
        let seen = Rc::clone(&clicks);
        let block = Block {
            rect: Rect::new(2.0, 2.0, 10.0, 6.0),
            idle: IDLE,
            hover: HOVER,
            pressed: PRESSED,
        };
        let mut placeholder = Placeholder::new(
            FILL,
            vec![block],
            "a block",
            move |index| seen.borrow_mut().push(index),
            |_| {},
        );
        placeholder.resize(20.0, 10.0, 2.0, &Caps::default());
        (placeholder, clicks)
    }

    fn pixel(frame: &Frame, x: u32, y: u32) -> [u8; 4] {
        let at = (y * frame.width() + x) as usize * 4;
        frame.rows()[at..at + 4].try_into().expect("four bytes")
    }

    #[test]
    fn the_first_frame_is_all_of_it_and_a_still_one_is_nothing() {
        let (mut content, _) = make();
        let mut frame = Frame::new(40, 20);
        assert_eq!(content.render(&mut frame), Damage::full(&frame));
        assert_eq!(pixel(&frame, 0, 0), [10, 20, 30, 255]);
        assert_eq!(
            pixel(&frame, 6, 6),
            [100, 100, 100, 255],
            "the block at 2x scale starts at pixel 4"
        );
        assert!(
            content.render(&mut frame).is_empty(),
            "nothing changed, so nothing is damaged"
        );
        assert_eq!(content.next_frame_due(), None);
    }

    #[test]
    fn hover_repaints_only_the_block() {
        let (mut content, _) = make();
        let mut frame = Frame::new(40, 20);
        content.render(&mut frame);
        content.input(&Input::PointerEnter { x: 5.0, y: 5.0 });
        assert_eq!(content.cursor(), Cursor::Pointer);
        assert_eq!(content.render(&mut frame), Damage(vec![[4, 4, 20, 12]]));
        assert_eq!(pixel(&frame, 6, 6), [150, 150, 150, 255]);
        content.input(&Input::PointerLeave);
        assert_eq!(content.render(&mut frame), Damage(vec![[4, 4, 20, 12]]));
        assert_eq!(content.cursor(), Cursor::Default);
    }

    #[test]
    fn a_click_is_a_press_and_a_release_on_the_same_block() {
        let (mut content, clicks) = make();
        let press = |pressed| Input::PointerButton {
            x: 5.0,
            y: 5.0,
            button: Button::Left,
            pressed,
        };
        content.input(&Input::PointerEnter { x: 5.0, y: 5.0 });
        content.input(&press(true));
        content.input(&press(false));
        assert_eq!(*clicks.borrow(), vec![0]);
        content.input(&press(true));
        content.input(&Input::PointerMove { x: 18.0, y: 9.0 });
        content.input(&Input::PointerButton {
            x: 18.0,
            y: 9.0,
            button: Button::Left,
            pressed: false,
        });
        assert_eq!(
            *clicks.borrow(),
            vec![0],
            "released away from the block: no click"
        );
    }
}
