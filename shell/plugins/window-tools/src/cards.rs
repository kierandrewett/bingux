//! Cards of the plugin that are not menus: a dialog, a label, a hint. Each is one popup of the host that floats over the shell
//! (a free card: nothing catches a click beside it), drawn by a bingux-ui root, and placed in the middle of an output by the
//! size its layout gives it.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Instant;

use bingux_shell_host::embed::{EmbedContent, chrome_look};
use bingux_shell_host::{
    Attach, Caps, Content, Curve, Damage, Frame, Handle, Input, OutputInfo, PopupId, PopupMotion,
    PopupSpec, Rect, Waker,
};
use bingux_ui::desktop::{PopupChrome, desktop_scope, flat_desktop_scope};
use bingux_ui::embed::Appearance;
use bingux_ui::embed::view::{Element, IntoElement};

use crate::style::card_tokens;

/// The room a card of a guessed size takes until its layout says how big it is.
const GUESS: (f64, f64) = (420.0, 160.0);

/// What a card is for, which decides its chrome and its motion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A dialog (`ShellDialogCard.qml`): no motion, takes the keyboard.
    Dialog,
    /// What the move and resize hint is: the dialog's card, but it never takes the keyboard, which the compositor's keyboard mode
    /// holds until Return or Escape ends it.
    Hint,
    /// A display label (`IdentifySurface.qml`): fades in over 160 ms and out over 180 ms.
    Label,
    /// The workspace change label (`WorkspaceChangeSurface.qml`): fades in over 160 ms and out over 180 ms like a display label, but
    /// the pointer goes through it to what is beneath and it never takes the keyboard.
    Change,
}

/// Where a card goes on its output.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    /// In the middle.
    Middle,
    /// With its top left corner this far from the output's, in logical pixels.
    Corner(f64, f64),
    /// Centred along the bottom of the output, `bottom` logical pixels up from its edge, `width` wide.
    Bottom { bottom: f64, width: f64 },
}

/// The height a workspace change card has before its layout says (it is the same after): two text lines of whole pixels, 15 and 20
/// (`WorkspaceChangeSurface.qml`'s `Text` heights for 12 and 16 px), the 4 px between them and 16 px of padding each side.
const CHANGE_GUESS_HEIGHT: f64 = 71.0;

impl Place {
    /// The size a card is given until its layout says how big it is.
    fn guess(self) -> (f64, f64) {
        match self {
            Self::Bottom { width, .. } => (width, CHANGE_GUESS_HEIGHT),
            Self::Middle | Self::Corner(..) => GUESS,
        }
    }

    fn rect(self, output: &OutputInfo, size: (f64, f64)) -> Rect {
        let (x, y) = match self {
            Self::Bottom { bottom, .. } => (
                output.x + ((output.width - size.0) / 2.0).max(0.0),
                output.y + output.height - size.1 - bottom,
            ),
            Self::Middle => (
                output.x + ((output.width - size.0) / 2.0).max(0.0),
                output.y + ((output.height - size.1) / 2.0).max(0.0),
            ),
            Self::Corner(dx, dy) => (output.x + dx, output.y + dy),
        };
        Rect::new(x.round(), y.round(), size.0.round(), size.1.round())
    }
}

/// Which card to open: what it is for, where it goes and the name its popup node has.
#[derive(Clone, Copy, Debug)]
pub struct Card<'a> {
    /// What the card is for.
    pub kind: Kind,
    /// Where it goes on its output.
    pub place: Place,
    /// The name of its popup node.
    pub name: &'a str,
}

/// What the host did with a card's request to take the size its layout gave it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Asked {
    /// The card's popup is not made yet: ask again on the next turn.
    NotYet,
    /// The popup already has that size, so the host sends no resize and nothing waits for one.
    Same,
    /// The popup was asked to resize and its content is told when it has.
    Resized,
}

/// Where a card is between the size its layout gave it and its picture at that size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fit {
    /// Nothing waits: the card draws what changed.
    Free,
    /// The popup was asked to take the layout's size and has not been resized yet: a picture now would be of the wrong size.
    Asked,
    /// The popup has the size. Its picture is drawn in a turn of its own, after this one, which has spent its time on the popup.
    Resized,
    /// The picture is due in the next turn.
    Owed,
}

/// A root that tells what size its layout gave it, once and whenever it changes, and draws nothing until the card has that size.
///
/// A card opens at a guessed size and is laid out when its root is ticked, so its size is known before its first picture. A picture
/// of the guessed size is thrown away as soon as the card is resized, and it costs what a picture of the right size costs: drawn
/// in the same turn as the right one, the two are over the turn's budget. The picture of the right size is a turn of its own too:
/// a card of nine rows of text takes most of the budget to draw, and the turn that opened its popup has taken some already.
struct Measured {
    inner: EmbedContent,
    size: Rc<Cell<(f32, f32)>>,
    reported: (f32, f32),
    /// Asks the card to take a size and says what came of it.
    on_size: Box<dyn Fn((f32, f32)) -> Asked>,
    fit: Fit,
}

impl Measured {
    fn check(&mut self) {
        let size = self.size.get();
        if size == self.reported || size.0 <= 0.0 || size.1 <= 0.0 {
            return;
        }
        match (self.on_size)(size) {
            Asked::NotYet => {}
            // The host answers a resize to the size the popup has with nothing, so a card that waited for it would wait for good.
            Asked::Same => self.reported = size,
            Asked::Resized => {
                self.reported = size;
                self.fit = Fit::Asked;
            }
        }
    }
}

impl Content for Measured {
    fn resize(&mut self, width: f64, height: f64, scale: f64, caps: &Caps) {
        self.inner.resize(width, height, scale, caps);
        if self.fit == Fit::Asked {
            self.fit = Fit::Resized;
        }
    }

    fn input(&mut self, input: &Input) {
        self.inner.input(input);
    }

    fn tick(&mut self, now: Instant) {
        self.inner.tick(now);
        self.check();
    }

    /// While the card waits to be resized there is nothing to draw: the resize is a request the host answers at once, and its
    /// answer is the frame. The picture that is owed is due now, in the turn after this one.
    fn next_frame_due(&self) -> Option<Instant> {
        match self.fit {
            Fit::Asked => None,
            Fit::Resized | Fit::Owed => Some(Instant::now()),
            Fit::Free => self.inner.next_frame_due(),
        }
    }

    fn render(&mut self, frame: &mut Frame) -> Damage {
        match self.fit {
            Fit::Asked => return Damage::none(),
            Fit::Resized => {
                self.fit = Fit::Owed;
                return Damage::none();
            }
            Fit::Owed => self.fit = Fit::Free,
            Fit::Free => {}
        }
        let damage = self.inner.render(frame);
        self.check();
        damage
    }

    fn attached(&mut self, attach: &Attach) {
        self.inner.attached(attach);
    }

    fn set_waker(&mut self, waker: Waker) {
        self.inner.set_waker(waker);
    }

    fn label(&self) -> String {
        self.inner.label()
    }

    fn wants_keyboard(&self) -> bool {
        self.inner.wants_keyboard()
    }
}

/// Opens `card` on `output`. `build` makes the root's element and is given the function the card's layout reports its size
/// to. `gone` is told when the card is gone, however it ended (the plugin closed it, or the compositor took its node away).
pub fn open(
    handle: &Handle,
    caps: &Caps,
    output: &OutputInfo,
    card: Card<'_>,
    gone: Rc<dyn Fn(PopupId)>,
    build: impl Fn(Rc<dyn Fn((f32, f32))>) -> Element + 'static,
) -> PopupId {
    let Card { kind, place, name } = card;
    let flat = !caps.program;
    let reduced = flat || caps.reduced_motion;
    let mut appearance = Appearance::default();
    appearance.reduced_motion |= reduced;
    let guess = Place::rect(place, output, place.guess());
    let mut spec = PopupSpec::new(name, guess, (guess.width, guess.height));
    spec.rect = Some(guess);
    spec.free = true;
    spec.keyboard = kind == Kind::Dialog;
    spec.input = kind != Kind::Change;
    spec.close_on_escape = false;
    if matches!(kind, Kind::Label | Kind::Change) && !reduced {
        spec.motion = Some(PopupMotion {
            seconds: 0.16,
            curve: Curve::OutCubic,
            slide: 0.0,
            close: Some((0.18, Curve::OutCubic)),
        });
    }
    let size = Rc::new(Cell::new((0.0_f32, 0.0_f32)));
    let id = Rc::new(Cell::new(None::<PopupId>));
    spec.hooks.on_close = Some(Rc::new({
        let id = Rc::clone(&id);
        move || {
            if let Some(id) = id.get() {
                gone(id);
            }
        }
    }));
    let report: Rc<dyn Fn((f32, f32))> = {
        let size = Rc::clone(&size);
        Rc::new(move |measured| size.set(measured))
    };
    let mut root = EmbedContent::new(
        move || {
            let card = build(Rc::clone(&report));
            if flat {
                flat_desktop_scope(card).into_element()
            } else {
                desktop_scope(card).into_element()
            }
        },
        (guess.width as f32, guess.height as f32),
        1.0,
        appearance,
    );
    // The chrome follows the desktop's scheme and accent while the card is up.
    root.follow_look(move |appearance, caps| {
        let tokens = card_tokens(appearance, caps);
        chrome_look(&match kind {
            Kind::Dialog | Kind::Hint => PopupChrome::dialog(&tokens),
            Kind::Label => PopupChrome::display_label(&tokens),
            Kind::Change => PopupChrome::workspace_change(&tokens),
        })
    });
    spec.look = root.look(caps);
    let content = Measured {
        inner: root,
        size: Rc::clone(&size),
        reported: (0.0, 0.0),
        on_size: {
            let (handle, output, id) = (handle.clone(), output.clone(), Rc::clone(&id));
            let current = Cell::new((guess.width, guess.height));
            Box::new(move |measured| {
                let Some(id) = id.get() else {
                    return Asked::NotYet;
                };
                let size = (f64::from(measured.0), f64::from(measured.1));
                let rect = place.rect(&output, size);
                handle.set_popup_number(id, "x", rect.x);
                handle.set_popup_number(id, "y", rect.y);
                if current.get() == (rect.width, rect.height) {
                    return Asked::Same;
                }
                current.set((rect.width, rect.height));
                handle.resize_popup(id, (rect.width, rect.height));
                Asked::Resized
            })
        },
        fit: Fit::Free,
    };
    let opened = handle.open_popup(spec, Box::new(content));
    id.set(Some(opened));
    opened
}

#[cfg(test)]
mod tests {
    use super::*;
    use bingux_ui::desktop::desk_dialog;

    /// A dialog 480 px wide in a root of the guessed size, with a count of the times the card was asked to take a size.
    fn dialog_root() -> (Measured, Rc<Cell<u32>>) {
        let size = Rc::new(Cell::new((0.0_f32, 0.0_f32)));
        let asked = Rc::new(Cell::new(0_u32));
        let report = {
            let size = Rc::clone(&size);
            move |measured: (f32, f32)| size.set(measured)
        };
        let root = EmbedContent::new(
            move || {
                let report = report.clone();
                desktop_scope(
                    desk_dialog("Welcome", "A line of words under the title.")
                        .width(480.0)
                        .on_size(move |measured: (f32, f32)| report(measured)),
                )
                .into_element()
            },
            (GUESS.0 as f32, GUESS.1 as f32),
            1.0,
            Appearance::default(),
        );
        let counted = Rc::clone(&asked);
        let card = Measured {
            inner: root,
            size,
            reported: (0.0, 0.0),
            on_size: Box::new(move |_| {
                counted.set(counted.get() + 1);
                Asked::Resized
            }),
            fit: Fit::Free,
        };
        (card, asked)
    }

    #[test]
    fn a_card_draws_nothing_at_the_guessed_size_once_its_layout_has_a_size() {
        let (mut card, asked) = dialog_root();
        card.tick(Instant::now());
        assert_eq!(
            asked.get(),
            1,
            "the layout's size is asked for in the turn that laid it out, before a picture"
        );
        let mut guessed = Frame::new(GUESS.0 as u32, GUESS.1 as u32);
        assert!(
            card.render(&mut guessed).is_empty(),
            "no picture of the guessed size is drawn while the card waits to be resized"
        );
        assert_eq!(
            card.next_frame_due(),
            None,
            "and the host does not come back for one: the resize wakes it"
        );

        let (width, height) = card.size.get();
        assert_eq!(width, 480.0, "the card is as wide as the dialog says");
        card.resize(
            f64::from(width),
            f64::from(height),
            1.0,
            &bingux_shell_host::Caps::default(),
        );
        let mut fitted = Frame::new(width as u32, height as u32);
        assert!(
            card.render(&mut fitted).is_empty(),
            "the picture at the size the card has is not drawn in the turn that resized it"
        );
        assert!(
            card.next_frame_due().is_some(),
            "it is due at once, and the host comes back for it"
        );
        assert!(
            !card.render(&mut fitted).is_empty(),
            "the next turn draws the card's first picture, at the size it has"
        );
        card.tick(Instant::now());
        assert_eq!(
            asked.get(),
            1,
            "a size that has not changed is not asked for again"
        );
    }

    /// The host sends no resize to a popup that already has the size, so a card whose layout gives the size it was opened at must not
    /// wait for one: the workspace change card opens at its real height, and waiting left it without a picture.
    #[test]
    fn a_card_whose_layout_gives_the_size_it_has_draws_without_a_resize() {
        let (mut card, _) = dialog_root();
        card.on_size = Box::new(|_| Asked::Same);
        card.tick(Instant::now());
        let (width, height) = card.size.get();
        let mut frame = Frame::new(width as u32, height as u32);
        assert!(
            !card.render(&mut frame).is_empty(),
            "the card draws in the turn that laid it out, with no resize to wait for"
        );
    }
}
