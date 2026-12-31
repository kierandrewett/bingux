//! The card of one output: a tight buffer node that fades and scales on the compositor, drawing an [`OsdCard`].
//!
//! The whole card moves as one node, so its motion is the compositor's: opacity 0 to 1 and scale 0.9 to 1 over 160 ms when
//! a card appears from nothing, opacity alone when a card that is fading out is asked for again, and opacity to 0 over
//! 180 ms when its record expires, all along out cubic and all instant under reduced motion. What is repainted is what
//! changes inside the card: the bar's fill and the rolling percentage.
//!
//! [`Presence`] is the card's life, in one place: hidden, on show, or fading out.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use bingux_shell_host::embed::EmbedContent;
use bingux_shell_host::{
    Attach, Border, Caps, Content, Curve, Damage, Frame, Handle, Input, Look, Motion, Nid, Rgba,
    Waker, Zoom,
};
use bingux_ui::desktop::{
    ChromeDraw, OsdReading, PopupChrome, desktop_scope, flat_desktop_scope, osd_card, osd_idle,
};
use bingux_ui::embed::view::IntoElement;
use bingux_ui::embed::{Appearance, Shared};
use bingux_ui::style::Desk;
use bingux_ui::theme::Tokens;

use crate::state::State;

/// The fade and the scale in (`Theme.popupOpenMotion`).
pub const OPEN: Duration = Duration::from_millis(160);
/// The fade out (`Theme.osdCloseMotion`).
pub const CLOSE: Duration = Duration::from_millis(180);
/// How long past the fade a closing card waits for its node to finish before it is hidden.
const SLACK: Duration = Duration::from_millis(20);

/// Where a card is in its life.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Presence {
    /// Not on screen: the node is fully transparent.
    Hidden,
    /// A record is showing.
    Shown,
    /// Its record expired and the card fades out until `until`.
    Fading {
        /// When the fade is over.
        until: Instant,
    },
}

/// What the compositor is told to do with the node. The tests read these; the surface plays them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Play {
    /// Opacity and scale, from `Desk::POPUP_INITIAL_SCALE` and 0, to 1, along out cubic.
    Enter {
        /// Seconds; 0 under reduced motion.
        seconds: f64,
    },
    /// Opacity alone, back to 1 from wherever the fade got to.
    Return {
        /// Seconds; 0 under reduced motion.
        seconds: f64,
    },
    /// Opacity to 0.
    Leave {
        /// Seconds; 0 under reduced motion.
        seconds: f64,
    },
}

/// The card's life: what to play and what to draw when the record for its output changes.
#[derive(Debug)]
pub struct Life {
    presence: Presence,
    reduced: bool,
}

/// What one step of the life asks of the surface.
#[derive(Debug, Default, PartialEq)]
pub struct Step {
    /// Motion to play on the node.
    pub play: Option<Play>,
    /// Whether the bar's fill slides to the new level: only while the card is on show.
    pub slide: bool,
}

impl Life {
    /// A card that is hidden.
    pub fn new(reduced: bool) -> Self {
        Self {
            presence: Presence::Hidden,
            reduced,
        }
    }

    /// Where it is.
    pub fn presence(&self) -> Presence {
        self.presence
    }

    /// Motion is skipped (the compositor asked for it, or the renderer is the flat one).
    pub fn set_reduced(&mut self, reduced: bool) {
        self.reduced = reduced;
    }

    fn seconds(&self, length: Duration) -> f64 {
        if self.reduced {
            0.0
        } else {
            length.as_secs_f64()
        }
    }

    /// A record is on show for this output (`shown`) or none is, at `now`.
    pub fn step(&mut self, shown: bool, now: Instant) -> Step {
        if let Presence::Fading { until } = self.presence
            && now >= until
        {
            self.presence = Presence::Hidden;
        }
        match (self.presence, shown) {
            (Presence::Hidden, true) => {
                self.presence = Presence::Shown;
                Step {
                    play: Some(Play::Enter {
                        seconds: self.seconds(OPEN),
                    }),
                    // The bar of a card that appears is set, not slid.
                    slide: false,
                }
            }
            (Presence::Fading { .. }, true) => {
                self.presence = Presence::Shown;
                Step {
                    play: Some(Play::Return {
                        seconds: self.seconds(OPEN),
                    }),
                    slide: true,
                }
            }
            (Presence::Shown, true) => Step {
                play: None,
                slide: true,
            },
            (Presence::Shown, false) => {
                self.presence = Presence::Fading {
                    until: now + CLOSE + SLACK,
                };
                Step {
                    play: Some(Play::Leave {
                        seconds: self.seconds(CLOSE),
                    }),
                    slide: false,
                }
            }
            (Presence::Hidden | Presence::Fading { .. }, false) => Step::default(),
        }
    }

    /// When the life next needs a turn of its own: the end of a fade.
    pub fn due(&self) -> Option<Instant> {
        match self.presence {
            Presence::Fading { until } => Some(until),
            Presence::Hidden | Presence::Shown => None,
        }
    }
}

/// What the tree draws: the card on show, or nothing before the first.
#[derive(Clone, Debug, PartialEq)]
pub struct Face {
    /// The reading; `None` until a first record was shown.
    pub reading: Option<OsdReading>,
    /// Whether the fill slides.
    pub slide: bool,
    /// The flat palette: the renderer has no programs.
    pub flat: bool,
    /// The width the narrowest output leaves a card inside its padding (`availableWidth - osdPadding * 2`), `None` while no
    /// output is known.
    pub free: Option<f32>,
}

/// What every output's card shares.
pub struct Hub {
    /// The records on show.
    pub state: RefCell<State>,
    waker: RefCell<Option<Waker>>,
    /// The width of each output a card is on, by the output's node (a connector can be empty, and two outputs may share none).
    widths: RefCell<std::collections::BTreeMap<Nid, f64>>,
    /// Sizes the surface again to the card last shown: asked when an output's width changes or an output goes.
    refit: RefCell<Option<Box<dyn Fn()>>>,
}

impl Hub {
    /// A hub with nothing to show.
    pub fn new() -> Rc<Self> {
        Rc::new(Self {
            state: RefCell::new(State::new()),
            waker: RefCell::new(None),
            widths: RefCell::new(std::collections::BTreeMap::new()),
            refit: RefCell::new(None),
        })
    }

    /// Sets what sizes the surface again when the outputs' widths change.
    pub fn set_refit(&self, refit: Box<dyn Fn()>) {
        *self.refit.borrow_mut() = Some(refit);
    }

    /// Notes the width of the output `output`; the cards follow it (a mode change is a change of width) in the turn this wakes.
    pub fn output_width(&self, output: Nid, width: f64) {
        let changed = self.widths.borrow_mut().insert(output, width) != Some(width);
        if changed {
            self.outputs_changed();
        }
    }

    /// Forgets an output that went: the narrowest of the outputs that are left sets the card's width.
    pub fn forget_output(&self, output: Nid) {
        if self.widths.borrow_mut().remove(&output).is_some() {
            self.outputs_changed();
        }
    }

    fn outputs_changed(&self) {
        if let Some(refit) = self.refit.borrow().as_ref() {
            refit();
        }
        self.wake();
    }

    /// The room the narrowest output leaves a card: its width less one padding unit (16) at each side (`OsdCard.qml:66`).
    pub fn free_width(&self) -> Option<f32> {
        self.widths
            .borrow()
            .values()
            .copied()
            .reduce(f64::min)
            .map(|width| (width - 2.0 * 16.0).max(0.0) as f32)
    }

    /// Asks the shell for a turn, so every card sees what changed.
    pub fn wake(&self) {
        if let Some(waker) = self.waker.borrow().as_ref() {
            waker.wake();
        }
    }
}

/// The corner radius and the two outlines of the card as node effects, in the scheme and accent of `appearance` and the palette the
/// renderer allows. The content keeps the node in it as the appearance changes ([`EmbedContent::follow_look`]).
pub fn look(appearance: &Appearance, caps: &Caps) -> Look {
    let accent = bingux_ui::theme::accent_named(&appearance.accent).unwrap_or("blue");
    let tokens = Tokens::new(accent, appearance.scheme, appearance.reduced_motion);
    let tokens = if caps.program {
        tokens
    } else {
        tokens.flat_desktop()
    };
    let chrome = PopupChrome::of(&tokens);
    let colour = |bytes: [u8; 4]| Rgba::new(bytes[0], bytes[1], bytes[2], bytes[3]);
    Look {
        radius: f64::from(Desk::SHELL_RADIUS),
        background: None,
        shadows: Vec::new(),
        borders: vec![
            Border {
                width: 1.0,
                offset: 0.0,
                colour: colour(chrome.outline),
                inset: true,
            },
            Border {
                width: 1.0,
                offset: 0.0,
                colour: colour(chrome.outer_outline),
                inset: false,
            },
        ],
        blur: None,
    }
}

/// The content of one output's card.
pub struct OsdContent {
    hub: Rc<Hub>,
    connector: String,
    /// The output's screen node: what the hub keys the output's width by.
    output: Nid,
    node: Nid,
    handle: Handle,
    inner: EmbedContent,
    face: Shared<Face>,
    life: Life,
    /// Whether the user or the environment asked for reduced motion (a flat renderer reduces it too).
    asked_reduced: bool,
    /// Whether the renderer is the flat one, known at the first size.
    flat: Option<bool>,
    seen: u64,
    /// The entrance of a card that appeared, held until the card's pictures are in its frame: the node stays transparent
    /// meanwhile, so a card is whole when it first shows (the QML's icon is there with the card).
    held: Option<Play>,
}

impl OsdContent {
    /// The card of the output `attach` describes.
    pub fn new(hub: Rc<Hub>, attach: &Attach) -> Self {
        let face = Shared::new(Face {
            reading: None,
            slide: false,
            flat: false,
            free: None,
        });
        let reader = face.clone();
        let mut inner = EmbedContent::new(
            move || {
                let face = reader.use_value();
                match face.reading {
                    // No card yet: nothing is drawn, and the icons of the card are rasterised ahead.
                    None if face.flat => flat_desktop_scope(osd_idle()).into_element(),
                    None => desktop_scope(osd_idle()).into_element(),
                    Some(reading) => {
                        let card = osd_card(reading)
                            .draw(ChromeDraw::Host)
                            .animate_level(face.slide);
                        let card = match face.free {
                            Some(free) => card.width(free),
                            None => card,
                        };
                        if face.flat {
                            flat_desktop_scope(card).into_element()
                        } else {
                            desktop_scope(card).into_element()
                        }
                    }
                }
            },
            (
                f64::from(bingux_ui::style::Dim::DeskOsd.px()) as f32,
                Desk::OSD_HEIGHT,
            ),
            attach.output.scale,
            Appearance::default(),
        );
        hub.output_width(attach.output.id, attach.output.width);
        let reduced = inner
            .appearance()
            .is_some_and(|appearance| appearance.reduced_motion);
        inner.follow_look(look);
        // Fully transparent until a record shows.
        attach.handle.set_number(attach.node, "opacity", 0.0);
        Self {
            hub,
            connector: attach.output.connector.clone(),
            output: attach.output.id,
            node: attach.node,
            handle: attach.handle.clone(),
            inner,
            face,
            life: Life::new(reduced),
            asked_reduced: reduced,
            flat: None,
            seen: 0,
            held: None,
        }
    }

    fn play(&self, play: Play) {
        let to = |value: f64, seconds: f64| Motion {
            property: "opacity",
            to: value,
            seconds,
            delay: 0.0,
            curve: Curve::OutCubic,
        };
        // A motion of no length is a plain write: a timed write of 0 seconds is not played.
        let fade = |value: f64, seconds: f64| {
            if seconds == 0.0 {
                self.handle.set_number(self.node, "opacity", value);
            } else {
                self.handle.animate(self.node, to(value, seconds));
            }
        };
        match play {
            Play::Enter { seconds: 0.0 } => {
                self.handle.set_scale(self.node, 1.0);
                fade(1.0, 0.0);
            }
            Play::Enter { seconds } => {
                self.handle.set_number(self.node, "opacity", 0.0);
                self.handle.zoom(
                    self.node,
                    Zoom {
                        from: f64::from(Desk::POPUP_INITIAL_SCALE),
                        to: 1.0,
                        seconds,
                        delay: 0.0,
                        curve: Curve::OutCubic,
                    },
                );
                fade(1.0, seconds);
            }
            Play::Return { seconds } => fade(1.0, seconds),
            Play::Leave { seconds } => fade(0.0, seconds),
        }
    }
}

impl Drop for OsdContent {
    fn drop(&mut self) {
        self.hub.forget_output(self.output);
    }
}

impl Content for OsdContent {
    fn resize(&mut self, width: f64, height: f64, scale: f64, caps: &Caps) {
        let flat = !caps.program;
        let reduced = self.asked_reduced || caps.reduced_motion || flat;
        self.life.set_reduced(reduced);
        if self.flat != Some(flat) {
            self.flat = Some(flat);
            let mut face = self.face.get();
            face.flat = flat;
            self.face.set(face);
        }
        // The root keeps the scheme and accent it follows; only its motion changes.
        self.inner.set_reduced_motion(reduced);
        self.inner.resize(width, height, scale, caps);
    }

    fn input(&mut self, _input: &Input) {}

    fn tick(&mut self, now: Instant) {
        // A card that cannot be drawn yet (its fonts are being made, its icon is being rasterised) is not on show: its record keeps
        // its time, which counts from the moment the card can be seen.
        if self.held.is_some() || self.inner.root_mut().waits_for_fonts() {
            self.hub.state.borrow_mut().postpone(&self.connector, now);
        }
        let free = self.hub.free_width();
        if self.face.get().free != free {
            let mut face = self.face.get();
            face.free = free;
            self.face.set(face);
        }
        let request = {
            let state = self.hub.state.borrow();
            state
                .request_for(&self.connector, now)
                .map(|request| (request.record.reading.clone(), state.serial()))
        };
        let step = self.life.step(request.is_some(), now);
        if let Some((reading, serial)) = request {
            let mut face = self.face.get();
            if face.reading.as_ref() != Some(&reading)
                || serial != self.seen
                || face.slide != step.slide
            {
                face.reading = Some(reading);
                face.slide = step.slide;
                self.face.set(face);
            }
            self.seen = serial;
        }
        match step.play {
            // The card appears from nothing: it is drawn first, and shown once its icon is.
            Some(play @ Play::Enter { .. }) => self.held = Some(play),
            Some(play) => {
                self.held = None;
                self.play(play);
            }
            None => {}
        }
        self.hub.state.borrow_mut().sweep(now);
        self.inner.tick(now);
        if self.held.is_some()
            && self.inner.root_mut().is_whole()
            && let Some(play) = self.held.take()
        {
            self.play(play);
        }
    }

    fn next_frame_due(&self) -> Option<Instant> {
        let expiry = if self.life.presence() == Presence::Shown {
            self.hub.state.borrow().next_expiry()
        } else {
            None
        };
        [self.inner.next_frame_due(), self.life.due(), expiry]
            .into_iter()
            .flatten()
            .min()
    }

    fn render(&mut self, frame: &mut Frame) -> Damage {
        self.inner.render(frame)
    }

    fn label(&self) -> String {
        // What the card says, once it shows: its words are the interface language's, which the process's warm-up has built by then
        // (the card waits for it as it waits for its fonts), so the plugin thread never builds them.
        match self.face.get().reading {
            Some(reading) if self.life.presence() != Presence::Hidden && self.held.is_none() => {
                reading.spoken()
            }
            _ => String::new(),
        }
    }

    fn motion_ended(&mut self, property: &str, completed: bool) {
        self.inner.motion_ended(property, completed);
    }

    fn output_changed(&mut self, output: &bingux_shell_host::stage::OutputInfo) {
        self.hub.output_width(output.id, output.width);
    }

    fn attached(&mut self, attach: &Attach) {
        self.inner.attached(attach);
    }

    fn set_waker(&mut self, waker: Waker) {
        *self.hub.waker.borrow_mut() = Some(waker.clone());
        self.inner.set_waker(waker);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GPU: Caps = Caps {
        shadow: true,
        inset_shadow: true,
        border: true,
        background: true,
        program: true,
        reduced_motion: false,
    };

    #[test]
    fn the_look_is_the_two_outlines_in_the_palette_the_renderer_allows() {
        let appearance = Appearance::default();
        let gpu = look(&appearance, &GPU);
        let software = look(
            &appearance,
            &Caps {
                program: false,
                ..GPU
            },
        );
        assert_eq!(gpu.radius, f64::from(Desk::SHELL_RADIUS));
        assert_eq!(gpu.borders.len(), 2);
        assert!(
            gpu.shadows.is_empty() && gpu.blur.is_none(),
            "the card has neither"
        );
        assert_ne!(
            gpu.borders, software.borders,
            "the flat outer stroke is opaque"
        );
    }

    #[test]
    fn a_card_that_appears_fades_and_scales_in_and_sets_its_bar() {
        let mut life = Life::new(false);
        let now = Instant::now();
        let step = life.step(true, now);
        assert_eq!(step.play, Some(Play::Enter { seconds: 0.16 }));
        assert!(!step.slide);
        assert_eq!(life.presence(), Presence::Shown);
    }

    #[test]
    fn a_new_record_on_a_shown_card_plays_nothing_and_slides_the_bar() {
        let mut life = Life::new(false);
        let now = Instant::now();
        life.step(true, now);
        let step = life.step(true, now + Duration::from_millis(300));
        assert_eq!(step.play, None);
        assert!(step.slide);
    }

    #[test]
    fn an_expired_record_fades_out_over_180_ms_without_scale() {
        let mut life = Life::new(false);
        let now = Instant::now();
        life.step(true, now);
        let at = now + Duration::from_millis(1500);
        let step = life.step(false, at);
        assert_eq!(step.play, Some(Play::Leave { seconds: 0.18 }));
        assert!(matches!(life.presence(), Presence::Fading { .. }));
        assert_eq!(life.due(), Some(at + CLOSE + SLACK));
        // The fade ends; the card is hidden and a quiet step plays nothing.
        let step = life.step(false, at + Duration::from_millis(250));
        assert_eq!(step, Step::default());
        assert_eq!(life.presence(), Presence::Hidden);
    }

    #[test]
    fn a_record_during_the_fade_brings_it_back_without_an_entrance() {
        let mut life = Life::new(false);
        let now = Instant::now();
        life.step(true, now);
        let at = now + Duration::from_millis(1500);
        life.step(false, at);
        let step = life.step(true, at + Duration::from_millis(60));
        assert_eq!(step.play, Some(Play::Return { seconds: 0.16 }));
        assert!(
            step.slide,
            "the QML slides the bar of a card that is still visible"
        );
        assert_eq!(life.presence(), Presence::Shown);
    }

    #[test]
    fn reduced_motion_plays_everything_in_no_time() {
        let mut life = Life::new(true);
        let now = Instant::now();
        assert_eq!(
            life.step(true, now).play,
            Some(Play::Enter { seconds: 0.0 })
        );
        assert_eq!(
            life.step(false, now).play,
            Some(Play::Leave { seconds: 0.0 })
        );
    }
}
