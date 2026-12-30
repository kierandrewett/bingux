//! The picker's card: a popup of the host with the keyboard, a bingux-ui root inside, and the model behind it.
//!
//! [`Core`] is the one place the model, the card and the files meet. A key reaches [`Core::key`] before the tree does (the field
//! would move its caret on Left and Right and the picker moves the selection), a pointer action reaches the method of its name, and
//! each of them ends in [`Core::publish`], which hands the model's view to the root. Opening and closing play `ShellPopup.qml`'s
//! motion on the card's node: the card fades in over 160 ms while it grows from 0.9, and fades out over 120 ms without scaling.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Instant;

use bingux_shell_host::embed::{EmbedContent, menu_look};
use bingux_shell_host::text_input::Caret;
use bingux_shell_host::{
    Attach, Caps, Chores, Content, Curve, Damage, Frame, Handle, Input, OutputCache, OutputInfo,
    PopupId, PopupMotion, PopupSpec, Rect, Waker, Zoom,
};
use bingux_shell_panes::tooltip::Place;
use bingux_ui::desktop::{
    AnchorRect, ChromeDraw, EMOJI_CARD_HEIGHT, EMOJI_CARD_WIDTH, EmojiActions, EmojiTip, EmojiView,
    desktop_scope, emoji_picker, flat_desktop_scope, popup_card,
};
use bingux_ui::embed::view::{EventHandler, IntoElement};
use bingux_ui::embed::{Appearance, Shared};
use bingux_ui::style::{Desk, DeskMotion};

use crate::catalogue::Catalogue;
use crate::insert::{Insertion, Origin};
use crate::model::{Held, Picker, Verdict};
use crate::store::Store;

/// The gap an output's edge keeps from the card (`ShellPopup.qml:243`).
const MARGIN: f64 = 8.0;
/// The room the bar takes at the top of the output: `barHeight + gap` (`popupSafeTop`).
const SAFE_TOP: f64 = 40.0;
/// The room the dock takes at the bottom of the output: its clearance and a gap (`popupDockSafeBottom`, `H - 104 - 8`).
const SAFE_BOTTOM: f64 = 112.0;
/// Where the card's top sits when the output is tall enough: a third of the room under the card (`(height - popupHeight) * 0.32`).
const REST: f64 = 0.32;

/// How far the card keeps from the caret's line (`EmojiPicker.qml`: `PopupPlacement.place(.., Theme.gap, 12)`).
const CARET_GAP: f64 = 12.0;
/// How far left of the caret the card's edge starts, so the caret is not at its corner (`PopupPlacement.js`).
const CARET_LEAD: f64 = 24.0;

/// Whether a caret is one the picker places the card by: a line that is neither empty nor taller than a page of text
/// (`EmojiPicker.qml:151`, which rejected the geometry an app got wrong).
fn usable(caret: Caret) -> bool {
    caret.x.is_finite()
        && caret.y.is_finite()
        && caret.height.is_finite()
        && caret.height > 0.0
        && caret.height < 200.0
}

/// `max(lo, min(value, max(lo, hi)))`: `value` kept in `lo..=hi`, and `lo` when the range is empty (`PopupPlacement.js`).
fn clamp(value: f64, lo: f64, hi: f64) -> f64 {
    lo.max(value.min(lo.max(hi)))
}

/// Where the card's corner goes for a caret on `output`: above the caret's line when there is room, else below it, else beside it
/// (`PopupPlacement.place`), for a card of `width` by `height`. In pixels of `output`.
fn at_caret(output: &OutputInfo, caret: Caret, width: f64, height: f64) -> (f64, f64) {
    let (left, top) = (MARGIN, MARGIN);
    let (right, bottom) = (output.width - MARGIN, output.height - MARGIN);
    let (x, y) = (caret.x - output.x, caret.y - output.y);
    let line_bottom = y + caret.height.max(1.0);
    let mut px = clamp(x - CARET_LEAD, left, right - width);
    let py = if y - CARET_GAP - height >= top {
        y - CARET_GAP - height
    } else if line_bottom + CARET_GAP + height <= bottom {
        line_bottom + CARET_GAP
    } else {
        // A short output may have no room above or below: the card goes beside the caret.
        if x + CARET_GAP + width <= right {
            px = x + CARET_GAP;
        } else if x - CARET_GAP - width >= left {
            px = x - CARET_GAP - width;
        }
        clamp(y - height / 2.0, top, bottom - height)
    };
    (px, py)
}

/// Where the card goes on `output`, in global logical pixels (`ShellPopup.qml:52-56,243-246`, `EmojiPicker.qml:15-18`): at `caret`
/// (`at_caret`) when the focused text field said where it is, else centred along the output and 32 % of the free height down. Kept
/// 8 px inside the sides and between the bar and the dock either way.
pub fn place(output: &OutputInfo, caret: Option<Caret>) -> Rect {
    let (width, height) = (output.width, output.height);
    let card_width = f64::from(EMOJI_CARD_WIDTH).min(width - 2.0 * MARGIN);
    let tallest = (height * 0.8).min(height - SAFE_BOTTOM - SAFE_TOP);
    let card_height = f64::from(EMOJI_CARD_HEIGHT)
        .min(tallest)
        .min(height - 2.0 * MARGIN);
    // The preferred spot is of the card's nominal size, as the QML's is; the clamps use its real one.
    let (nominal_width, nominal_height) =
        (f64::from(EMOJI_CARD_WIDTH), f64::from(EMOJI_CARD_HEIGHT));
    let (preferred_x, preferred_y) = match caret.filter(|caret| usable(*caret)) {
        Some(caret) => at_caret(output, caret, nominal_width, nominal_height),
        None => (
            (width - nominal_width) / 2.0,
            (height - nominal_height) * REST,
        ),
    };
    let x = preferred_x.min(width - card_width - MARGIN).max(MARGIN);
    let y = preferred_y
        .min(height - SAFE_BOTTOM - card_height)
        .max(SAFE_TOP);
    Rect::new(
        output.x + x.round(),
        output.y + y.round(),
        card_width.round(),
        card_height.round(),
    )
}

/// What the plugin outside the card does with the tooltip the picker's controls ask for.
pub enum TipChange {
    /// Show `text` over the control `key` at `anchor`, in the pixels of the output `place` names.
    Ask {
        key: String,
        text: String,
        anchor: AnchorRect,
        place: Place,
    },
    /// The pointer left the control `key`.
    Release(String),
    /// The card closed or the tone row opened: no tooltip stays.
    Clear,
}

/// What placed the card that is up: the caret it opened at, if there was a usable one. The card's rectangle is worked out from this
/// and the outputs at each look, so a change of outputs moves it.
#[derive(Clone, Copy)]
struct Placed {
    caret: Option<Caret>,
}

/// What the plugin outside the card is told, and what it asks of the compositor.
pub trait Outside {
    /// An emoji was chosen: it is announced. It is typed by [`Outside::commit`] once a text field has the keyboard.
    fn chosen(&self, emoji: &str);
    /// Where the focused text field's caret is, in global logical pixels, when there is a field and it said.
    fn caret(&self) -> Option<Caret>;
    /// Whether the window that has the keyboard has a text field that can be typed into now.
    fn text_field(&self) -> bool;
    /// The window that has the keyboard, by its node's id: none while no window has it (the card has it while it is up).
    fn focused_window(&self) -> Option<u64>;
    /// Types `text` into that text field and calls `done` with the compositor's answer. The error is why the call could not be
    /// made.
    ///
    /// # Errors
    ///
    /// The compositor cannot take the call.
    fn commit(&self, text: &str, done: Box<dyn FnOnce(Result<(), String>)>) -> Result<(), String>;
    /// A choice could not be typed: the reason is said to the person.
    fn failed(&self, reason: &str);
    /// The card opened (`true`) or went (`false`).
    fn panel(&self, open: bool);
    /// A problem worth a log line.
    fn warn(&self, text: &str);
    /// A tooltip is asked for, withdrawn or cleared (`EmojiPicker.qml:566-570,677-681`: the tips are popups outside the card).
    fn tip(&self, _change: TipChange) {}
}

/// The picker: model, card and files.
pub struct Core {
    handle: Handle,
    picker: RefCell<Picker>,
    face: Shared<EmojiView>,
    store: Option<Store>,
    /// The thread that writes the recents and the skin tone.
    chores: Chores,
    /// The outputs, read when the card opens and again after the compositor says they changed.
    outputs: OutputCache,
    caps: Box<dyn Fn() -> Caps>,
    outside: Rc<dyn Outside>,
    /// The choice that waits for a text field to have the keyboard.
    insertion: Insertion,
    /// What the keyboard had when the card that is up (or was last up) opened.
    origin: Cell<Origin>,
    /// Where the card that is up was put, and by which caret.
    placed: Cell<Option<Placed>>,
    /// The card that is up, if there is one.
    current: Cell<Option<PopupId>>,
    waker: RefCell<Option<Waker>>,
    /// How many times the picker was asked to open, for the status.
    activations: Cell<u64>,
    /// The control whose tooltip was asked for last and not withdrawn.
    tip_key: RefCell<Option<String>>,
}

impl Core {
    /// A picker over `picker`, drawn on a card of `handle`'s shell.
    pub fn new(
        handle: Handle,
        picker: Picker,
        store: Option<Store>,
        chores: Chores,
        outputs: Box<dyn Fn() -> Vec<OutputInfo>>,
        caps: Box<dyn Fn() -> Caps>,
        outside: Rc<dyn Outside>,
    ) -> Rc<Self> {
        let face = Shared::new(picker.view());
        Rc::new(Self {
            handle,
            picker: RefCell::new(picker),
            face,
            store,
            chores,
            outputs: OutputCache::new(outputs),
            caps,
            insertion: Insertion::new(Rc::clone(&outside)),
            origin: Cell::new(Origin {
                field: false,
                window: None,
            }),
            outside,
            placed: Cell::new(None),
            current: Cell::new(None),
            waker: RefCell::new(None),
            activations: Cell::new(0),
            tip_key: RefCell::default(),
        })
    }

    /// Whether the card is up.
    pub fn is_open(&self) -> bool {
        self.current.get().is_some()
    }

    /// The model, for the status.
    pub fn picker(&self) -> std::cell::Ref<'_, Picker> {
        self.picker.borrow()
    }

    /// How many times it was asked to open.
    pub fn activations(&self) -> u64 {
        self.activations.get()
    }

    /// The card's rectangle now, in global logical pixels.
    pub fn rect(&self) -> Option<Rect> {
        let placed = self.placement()?;
        self.target(placed.caret)
            .map(|output| place(&output, placed.caret))
    }

    /// The caret the card that is up was placed by: none when the card went to its resting place.
    pub fn caret(&self) -> Option<Caret> {
        self.placement().and_then(|placed| placed.caret)
    }

    fn placement(&self) -> Option<Placed> {
        self.current.get().and(self.placed.get())
    }

    /// The output the card opens on: the one the caret is on, else the primary one, else the first.
    fn target(&self, caret: Option<Caret>) -> Option<OutputInfo> {
        let outputs = self.outputs.get();
        let mut enabled = outputs.iter().filter(|output| output.enabled);
        if let Some(caret) = caret {
            let holds = |output: &&OutputInfo| {
                caret.x >= output.x
                    && caret.x < output.x + output.width
                    && caret.y >= output.y
                    && caret.y < output.y + output.height
            };
            if let Some(output) = enabled.clone().find(holds) {
                return Some(output.clone());
            }
        }
        let first = enabled.clone().next();
        enabled.find(|output| output.primary).or(first).cloned()
    }

    /// Whether a choice waits for a text field to have the keyboard, for the status.
    pub fn is_typing(&self) -> bool {
        self.insertion.is_waiting()
    }

    /// The compositor says the focused window's text field changed: a choice that waits for one is typed when there is one now.
    pub fn text_field_changed(&self) {
        self.insertion.field_changed();
    }

    /// The compositor says the keyboard moved: a choice that waits for its window is dropped when another window has it.
    pub fn focus_changed(&self) {
        self.insertion.focus_changed();
    }

    /// Says the compositor's outputs changed: the next look at them reads the compositor again.
    pub fn outputs_changed(&self) {
        self.outputs.stale();
    }

    fn publish(&self) {
        let view = self.picker.borrow().view();
        if self.face.set(view)
            && let Some(waker) = self.waker.borrow().as_ref()
        {
            waker.wake();
        }
    }

    /// The shortcut, or the `open` of the export: a card that is up goes, one that is not comes (`open`).
    pub fn toggle(self: &Rc<Self>) {
        if self.is_open() {
            self.close();
        } else {
            self.open();
        }
    }

    /// Opens the card on an output with an empty query. Nothing happens when it is up.
    pub fn open(self: &Rc<Self>) {
        if self.is_open() {
            return;
        }
        // The outputs are read once now, and the card works from them until the compositor says they changed.
        self.outputs.stale();
        // The caret and the field are read now, before the card takes the keyboard from whoever has them. A choice that still waits
        // for an earlier card's field is dropped: this card is the person's last word. A field that is not in a window (a popup's
        // is not) cannot be given back: the popup goes when the card takes the keyboard, so there is nothing to type into after.
        self.insertion.stop();
        let caret = self.outside.caret();
        let window = self.outside.focused_window();
        self.origin.set(Origin {
            field: window.is_some() && self.outside.text_field(),
            window,
        });
        let Some(output) = self.target(caret) else {
            self.outside
                .warn("emoji: there is no output to open the picker on");
            return;
        };
        self.activations.set(self.activations.get() + 1);
        self.picker.borrow_mut().open();
        self.face.set(self.picker.borrow().view());
        let caps = (self.caps)();
        // No renderer programs means no blur: the flat palette and no motion, as the QML does under software rendering.
        let flat = !caps.program;
        let mut appearance = Appearance::default();
        appearance.reduced_motion |= caps.reduced_motion || flat;
        let rect = place(&output, caret);
        self.placed.set(Some(Placed {
            caret: caret.filter(|caret| usable(*caret)),
        }));
        let reduced = appearance.reduced_motion;
        let mut spec = PopupSpec::new("bingux-emoji-card", rect, (rect.width, rect.height));
        spec.rect = Some(rect);
        // Escape is the picker's own (the tone row's Escape closes the row and not the card), and the shortcut that opened the
        // card must reach the compositor again to close it: so no grab.
        spec.close_on_escape = false;
        spec.grab = false;
        if !reduced {
            spec.motion = Some(PopupMotion {
                seconds: DeskMotion::PopupOpen.ms() as f64 / 1000.0,
                curve: Curve::OutCubic,
                slide: 0.0,
                close: Some((DeskMotion::PopupClose.ms() as f64 / 1000.0, Curve::OutCubic)),
            });
        }
        let id = Rc::new(Cell::new(None::<PopupId>));
        spec.hooks.on_close = Some(Rc::new({
            let (core, id) = (Rc::clone(self), Rc::clone(&id));
            move || {
                if let Some(id) = id.get() {
                    core.gone(id);
                }
            }
        }));
        let reader = self.face.clone();
        let core = Rc::clone(self);
        let (width, height) = (rect.width as f32, rect.height as f32);
        let mut root = EmbedContent::new(
            move || {
                let view = reader.use_value();
                let card = popup_card(emoji_picker(view, core.actions()).into_element())
                    .draw(ChromeDraw::Host)
                    .width_px(width)
                    .height_px(height);
                if flat {
                    flat_desktop_scope(card).into_element()
                } else {
                    desktop_scope(card).into_element()
                }
            },
            (width, height),
            output.scale,
            appearance,
        );
        // The card's corners, outlines and blur follow the desktop's scheme and accent while it is up.
        root.follow_look(menu_look);
        spec.look = root.look(&caps);
        let content = CardContent {
            inner: root,
            core: Rc::clone(self),
        };
        let opened = self.handle.open_popup(spec, Box::new(content));
        id.set(Some(opened));
        self.current.set(Some(opened));
        if !reduced {
            self.handle.zoom_popup(
                opened,
                Zoom {
                    from: f64::from(Desk::POPUP_INITIAL_SCALE),
                    to: 1.0,
                    seconds: DeskMotion::PopupOpen.ms() as f64 / 1000.0,
                    delay: 0.0,
                    curve: Curve::OutCubic,
                },
            );
        }
        self.outside.panel(true);
    }

    /// Closes the card: it fades out over 120 ms.
    pub fn close(&self) {
        if let Some(id) = self.current.take() {
            self.handle.close_popup(id);
            self.picker.borrow_mut().closed();
            self.clear_tip();
            self.outside.panel(false);
        }
    }

    /// The card with this id is gone, however it ended.
    fn gone(&self, id: PopupId) {
        if self.current.get() == Some(id) {
            self.current.set(None);
            self.picker.borrow_mut().closed();
            self.clear_tip();
            self.outside.panel(false);
        }
    }

    /// The pointer came to a control that has a tooltip, or left it. The control is in the card's pixels; the tooltip is placed in
    /// the output's.
    fn tip_changed(&self, tip: Option<EmojiTip>) {
        let Some(tip) = tip else {
            if let Some(key) = self.tip_key.take() {
                self.outside.tip(TipChange::Release(key));
            }
            return;
        };
        let caret = self.caret();
        let Some(output) = self.target(caret) else {
            return;
        };
        let card = place(&output, caret);
        let anchor = AnchorRect {
            x: tip.anchor.x + (card.x - output.x) as f32,
            y: tip.anchor.y + (card.y - output.y) as f32,
            ..tip.anchor
        };
        let place = Place {
            handle: self.handle.clone(),
            connector: output.connector.clone(),
            output: Rect::new(output.x, output.y, output.width, output.height),
        };
        *self.tip_key.borrow_mut() = Some(tip.key.clone());
        self.outside.tip(TipChange::Ask {
            key: tip.key,
            text: tip.text,
            anchor,
            place,
        });
    }

    /// No tooltip stays: the card closed or the tone row opened.
    fn clear_tip(&self) {
        if self.tip_key.take().is_some() {
            self.outside.tip(TipChange::Clear);
        }
    }

    /// What the root's pointer does, as the callbacks of its tree.
    fn actions(self: &Rc<Self>) -> EmojiActions {
        let core = Rc::clone(self);
        let query = move |text: String| {
            core.picker.borrow_mut().set_query(text);
            core.publish();
        };
        let hover = Rc::clone(self);
        let press = Rc::clone(self);
        let category = Rc::clone(self);
        let tone_button = Rc::clone(self);
        let tone = Rc::clone(self);
        let outside = Rc::clone(self);
        let tip = Rc::clone(self);
        EmojiActions {
            on_query: EventHandler::new(query),
            on_hover: EventHandler::new(move |index: usize| {
                hover.picker.borrow_mut().hover(index);
                hover.publish();
            }),
            on_choose: EventHandler::new(move |index: usize| {
                let verdict = press.picker.borrow_mut().press(index);
                press.settle(verdict);
            }),
            on_category: EventHandler::new(move |id: String| {
                category.picker.borrow_mut().pick_category(&id);
                category.publish();
            }),
            on_tone_button: EventHandler::new(move |()| {
                tone_button.picker.borrow_mut().open_tones();
                tone_button.clear_tip();
                tone_button.publish();
            }),
            on_tone: EventHandler::new(move |index: usize| {
                let changed = tone.picker.borrow_mut().pick_tone(index);
                if changed {
                    tone.save_tone();
                }
                tone.publish();
            }),
            on_outside: EventHandler::new(move |()| {
                outside.picker.borrow_mut().close_tones();
                outside.publish();
            }),
            on_tip: EventHandler::new(move |change: Option<EmojiTip>| tip.tip_changed(change)),
        }
    }

    /// A key went down in the card: what the picker takes it does, and what it leaves ([`Verdict::Pass`]) the root types.
    pub fn key(&self, key: &str, shift: bool) -> Verdict {
        let tone = self.picker.borrow().tone();
        let verdict = self.picker.borrow_mut().key(key, Held { shift });
        // A tone chosen with the keys is kept as one chosen with the pointer is.
        if self.picker.borrow().tone() != tone {
            self.save_tone();
        }
        if verdict != Verdict::Pass {
            self.settle(verdict.clone());
        }
        verdict
    }

    /// What a verdict asks: the card closes for a close; a choice is kept and announced, the card closes with it, and the choice is
    /// typed once the app that had the keyboard has it back and a text field of it is enabled.
    fn settle(&self, verdict: Verdict) {
        match verdict {
            Verdict::Pass => {}
            Verdict::Taken => self.publish(),
            Verdict::Close => self.close(),
            Verdict::Chose(emoji) => {
                self.save_recent();
                self.outside.chosen(&emoji);
                // The keyboard goes back to the app first: the card is gone before the text is typed.
                self.close();
                self.insertion.begin(emoji, self.origin.get());
            }
        }
    }

    /// Keeps the recents: the file is written on the chores' thread, from a copy of the list.
    fn save_recent(&self) {
        let Some(store) = self.store.clone() else {
            return;
        };
        let recent = self.picker.borrow().recent().to_vec();
        self.chores.run(move || {
            store.save_recent(&recent).map_err(|error| {
                format!(
                    "emoji: the recents could not be saved in {}: {error}",
                    store.dir().display()
                )
            })
        });
    }

    /// Keeps the skin tone, as the recents are.
    fn save_tone(&self) {
        let Some(store) = self.store.clone() else {
            return;
        };
        let tone = self.picker.borrow().tone();
        self.chores.run(move || {
            store.save_tone(tone).map_err(|error| {
                format!(
                    "emoji: the skin tone could not be saved in {}: {error}",
                    store.dir().display()
                )
            })
        });
    }

    /// The catalogue was parsed on its own thread: the picker has it, and shows what it finds.
    pub fn catalogue_ready(&self, catalogue: Result<Catalogue, String>) {
        match catalogue {
            Ok(catalogue) => self
                .picker
                .borrow_mut()
                .set_catalogue(Some(Rc::new(catalogue))),
            Err(error) => {
                self.outside
                    .warn(&format!("emoji: the catalogue could not be read: {error}"));
                self.picker.borrow_mut().set_catalogue(None);
            }
        }
        self.publish();
    }
}

/// The content of the card: the root, with the keys the picker takes read first.
struct CardContent {
    inner: EmbedContent,
    core: Rc<Core>,
}

impl Content for CardContent {
    fn resize(&mut self, width: f64, height: f64, scale: f64, caps: &Caps) {
        self.inner.resize(width, height, scale, caps);
    }

    fn input(&mut self, input: &Input) {
        if let Input::Key {
            key,
            pressed: true,
            modifiers,
            ..
        } = input
            && !modifiers.ctrl
            && !modifiers.alt
            && !modifiers.logo
            && self.core.key(key, modifiers.shift) != Verdict::Pass
        {
            return;
        }
        self.inner.input(input);
    }

    fn tick(&mut self, now: Instant) {
        self.inner.tick(now);
    }

    fn next_frame_due(&self) -> Option<Instant> {
        self.inner.next_frame_due()
    }

    fn render(&mut self, frame: &mut Frame) -> Damage {
        self.inner.render(frame)
    }

    fn cursor(&self) -> bingux_shell_host::Cursor {
        self.inner.cursor()
    }

    fn label(&self) -> String {
        "Emoji picker".to_owned()
    }

    fn motion_ended(&mut self, property: &str, completed: bool) {
        self.inner.motion_ended(property, completed);
    }

    fn attached(&mut self, attach: &Attach) {
        self.inner.attached(attach);
    }

    fn set_waker(&mut self, waker: Waker) {
        *self.core.waker.borrow_mut() = Some(waker.clone());
        self.inner.set_waker(waker);
    }

    fn wants_keyboard(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bingux_shell_host::Nid;

    fn output(width: f64, height: f64) -> OutputInfo {
        OutputInfo {
            id: Nid(1),
            connector: "DP-1".to_owned(),
            x: 0.0,
            y: 0.0,
            width,
            height,
            scale: 1.0,
            enabled: true,
            primary: true,
        }
    }

    fn caret(x: f64, y: f64, height: f64) -> Option<Caret> {
        Some(Caret {
            x,
            y,
            width: 2.0,
            height,
        })
    }

    #[test]
    fn on_1080p_the_card_is_at_740_215_and_440_by_408() {
        let at = place(&output(1920.0, 1080.0), None);
        assert_eq!(
            (at.x, at.y, at.width, at.height),
            (740.0, 215.0, 440.0, 408.0)
        );
    }

    #[test]
    fn a_second_output_places_the_card_in_global_pixels() {
        let mut second = output(1280.0, 720.0);
        second.x = 1920.0;
        let at = place(&second, None);
        assert_eq!(at.x, 1920.0 + 420.0);
        assert_eq!(at.y, ((720.0_f64 - 408.0) * 0.32).round());
    }

    #[test]
    fn a_short_output_shrinks_the_card_to_what_fits_between_the_bar_and_the_dock() {
        let at = place(&output(1920.0, 600.0), None);
        // `maximumPopupHeight` is min(0.8 H, H - 112 - 40) = 448 on 600; the card is 408, but it must keep to the dock:
        assert_eq!(at.height, 408.0);
        assert!(at.y + at.height <= 600.0 - 112.0);
        assert!(at.y >= 40.0);
        let tiny = place(&output(1920.0, 400.0), None);
        assert_eq!(tiny.height, (400.0_f64 - 112.0 - 40.0).min(320.0));
    }

    #[test]
    fn a_narrow_output_shrinks_the_card_to_its_width_less_16() {
        let at = place(&output(300.0, 1080.0), None);
        assert_eq!(at.width, 284.0);
        assert_eq!(at.x, 8.0);
    }

    #[test]
    fn a_card_opens_above_the_caret_with_its_edge_24_left_of_it_and_12_clear_of_its_line() {
        let at = place(&output(1920.0, 1080.0), caret(900.0, 600.0, 18.0));
        assert_eq!((at.x, at.y), (876.0, 600.0 - 12.0 - 408.0));
    }

    #[test]
    fn a_card_opens_below_a_caret_that_has_no_room_above_it() {
        let at = place(&output(1920.0, 1080.0), caret(900.0, 100.0, 18.0));
        assert_eq!(at.y, 100.0 + 18.0 + 12.0, "12 px under the caret's line");
    }

    #[test]
    fn a_card_at_a_caret_near_an_edge_keeps_8_px_inside_it() {
        let left = place(&output(1920.0, 1080.0), caret(10.0, 600.0, 18.0));
        assert_eq!(left.x, 8.0);
        let right = place(&output(1920.0, 1080.0), caret(1900.0, 600.0, 18.0));
        assert_eq!(right.x, 1920.0 - 8.0 - 440.0);
    }

    #[test]
    fn a_card_at_a_caret_by_the_dock_stays_above_the_dock() {
        let at = place(&output(1920.0, 1080.0), caret(900.0, 1070.0, 18.0));
        assert_eq!(at.y, 1080.0 - 112.0 - 408.0);
    }

    #[test]
    fn a_card_goes_beside_the_caret_on_an_output_too_short_for_above_or_below() {
        let at = place(&output(1920.0, 500.0), caret(900.0, 250.0, 18.0));
        assert_eq!(at.x, 900.0 + 12.0, "12 px right of the caret");
    }

    #[test]
    fn a_caret_on_a_second_output_places_the_card_in_global_pixels() {
        let mut second = output(1920.0, 1080.0);
        second.x = 1920.0;
        let at = place(&second, caret(1920.0 + 900.0, 600.0, 18.0));
        assert_eq!((at.x, at.y), (1920.0 + 876.0, 180.0));
    }

    #[test]
    fn a_caret_that_is_empty_or_taller_than_a_page_or_not_a_number_is_not_used() {
        let resting = place(&output(1920.0, 1080.0), None);
        for bad in [
            caret(900.0, 600.0, 0.0),
            caret(900.0, 600.0, 300.0),
            caret(f64::NAN, 600.0, 18.0),
            caret(900.0, f64::INFINITY, 18.0),
        ] {
            let at = place(&output(1920.0, 1080.0), bad);
            assert_eq!((at.x, at.y), (resting.x, resting.y), "{bad:?}");
        }
    }
}
