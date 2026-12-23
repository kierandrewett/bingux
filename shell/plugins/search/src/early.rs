//! Keys typed before the card has the keyboard.
//!
//! A person taps Super and types at once ("fir" for Firefox). The card opens in the turn that reads the tap, but it takes the
//! keyboard by a write to the compositor that waits behind the transaction in flight (`Hooks::on_keyboard`), so the keys of that
//! gap would go to the window that still has the keyboard: the first letters are lost from the query and typed into the
//! application. The input filter that reads the tap holds them instead, in order with every other key: from the tap that
//! opens the card until the compositor has given the card the keyboard (or the card goes, or a second passes), a key the card
//! can type is dropped on the compositor's thread and queued here, and the card types the queue into its field, in order, when
//! it has the keyboard ([`crate::content::CardContent`]).
//!
//! What is held:
//!
//! - A key press the card can type, and its release: the release of a held key is held too, so no window hears half a key.
//!   The queue is the card's whole input of the gap, edge by edge, in the order the keys came.
//! - Not a modifier. Modifiers go on to the window as always, and are tracked here, so a chord (Ctrl, Alt, Super, Hyper or AltGr
//!   down) is the window's or the compositor's, as before.
//! - Not a key the compositor marks [`key_flags::SHORTCUTS_INHIBITED`]: a window that grabbed the session's shortcuts owns it.
//! - Not a key whose text this filter cannot know. Gnoblin's input events carry the key's keysym at the first level of the
//!   layout and nothing of the keyboard's state ([`InputEvent::keysym`]), so the text of a key is known exactly when it is the
//!   first level's (a letter, a digit, a space, a punctuation key) or a letter with Shift down. A shifted digit or punctuation
//!   key, an AltGr key and a dead key are not held: they go to the window as before. The state of Caps Lock is not in the event
//!   either: a letter typed in the gap with Caps Lock on is replayed as the unlocked letter.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use bingux_shell_host::{LateWaker, Modifiers};
use gnoblin::hooks::{InputEvent, InputKind, Verdict, key_flags};

/// The longest keys are held, in microseconds from the first key event after the tap: a compositor that never gives the keyboard
/// (the host asks again up to three times and then logs it) must not eat what the person types.
const LONGEST_US: u64 = 1_000_000;

const SHIFT: [u32; 2] = [0xffe1, 0xffe2];
/// Control, Alt, Meta, Super, Hyper and the keys that choose a third level: a key typed with one of these down is a chord, or a
/// character this filter cannot know.
const CHORD: [u32; 13] = [
    0xffe3, 0xffe4, 0xffe9, 0xffea, 0xffe7, 0xffe8, 0xffeb, 0xffec, 0xffed, 0xffee, 0xfe03, 0xff7e,
    0xfe11,
];

/// One edge of a held key, as the card hears it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edge {
    /// The keysym's name, as the compositor names it to a node (`f`, `space`, `Return`).
    pub key: String,
    /// What the key types: empty for a release and for a key that types nothing.
    pub text: String,
    /// Whether it went down.
    pub pressed: bool,
    /// Whether Shift was down.
    pub shift: bool,
}

impl Edge {
    /// The input the card's content is given for it.
    pub fn input(&self) -> bingux_shell_host::Input {
        bingux_shell_host::Input::Key {
            key: self.key.clone(),
            text: self.text.clone(),
            pressed: self.pressed,
            repeat: false,
            modifiers: Modifiers {
                shift: self.shift,
                ..Modifiers::default()
            },
        }
    }
}

/// The name and text of the key whose first-level keysym is `keysym`, with Shift down or not, when they are known exactly.
fn describe(keysym: u32, shift: bool) -> Option<(String, String)> {
    let named = match keysym {
        0xff0d => "Return",
        0xff8d => "KP_Enter",
        0xff1b => "Escape",
        0xff08 => "BackSpace",
        0xffff => "Delete",
        0xff09 => "Tab",
        0xff51 => "Left",
        0xff52 => "Up",
        0xff53 => "Right",
        0xff54 => "Down",
        0xff50 => "Home",
        0xff57 => "End",
        0xff55 => "Page_Up",
        0xff56 => "Page_Down",
        0xff67 => "Menu",
        _ => "",
    };
    if !named.is_empty() {
        return Some((named.to_owned(), String::new()));
    }
    let letter = char::from_u32(keysym).filter(char::is_ascii_lowercase);
    if let Some(letter) = letter {
        let typed = if shift {
            letter.to_ascii_uppercase()
        } else {
            letter
        };
        return Some((typed.to_string(), typed.to_string()));
    }
    // Space is the same with Shift; every other key that types is another character with it.
    if keysym == 0x20 {
        return Some(("space".to_owned(), " ".to_owned()));
    }
    if shift {
        return None;
    }
    let typed = match keysym {
        0x21..=0x7e | 0xa0..=0xff => char::from_u32(keysym),
        // A Unicode keysym is the code point plus 0x01000000.
        0x0100_0100..=0x0110_ffff => char::from_u32(keysym - 0x0100_0000),
        _ => None,
    }
    .filter(|typed| !typed.is_control())?;
    Some((typed.to_string(), typed.to_string()))
}

/// Where a card is between the moment it is asked for and the moment the compositor gives it the keyboard.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Phase {
    /// No card is open or opening: keys are nobody's, and a tap opens one.
    #[default]
    Idle,
    /// A card is opening and has not the keyboard: keys are held. `first_us` is the time of the first key event since, which
    /// the longest hold is counted from.
    Holding { first_us: Option<u64> },
    /// The card has the keyboard (or the hold ran out): keys go where the compositor sends them, and what is queued is typed.
    Given,
}

#[derive(Default)]
struct State {
    phase: Phase,
    /// Which opening the state is of, so the hooks of a card that is gone cannot end the next one's hold.
    generation: u64,
    /// What was held, in order, until the card takes it.
    queue: VecDeque<Edge>,
    /// The keys whose press was held and whose release has not come: their code and name.
    taken: Vec<(u32, String)>,
    /// The modifier keys that are down: their code and keysym.
    modifiers: Vec<(u32, u32)>,
}

impl State {
    fn shift(&self) -> bool {
        self.modifiers.iter().any(|(_, sym)| SHIFT.contains(sym))
    }

    fn chord(&self) -> bool {
        self.modifiers.iter().any(|(_, sym)| CHORD.contains(sym))
    }

    fn holding(&self) -> bool {
        matches!(self.phase, Phase::Holding { .. })
    }

    fn begin(&mut self) {
        self.phase = Phase::Holding { first_us: None };
        self.generation += 1;
        self.queue.clear();
    }

    /// Counts the hold from the first key event, and ends it when it has run out. Answers whether it ended.
    fn run_out(&mut self, now_us: u64) -> bool {
        let Phase::Holding { first_us } = &mut self.phase else {
            return false;
        };
        let first = *first_us.get_or_insert(now_us);
        if now_us.saturating_sub(first) > LONGEST_US {
            self.phase = Phase::Given;
            return true;
        }
        false
    }
}

/// The keys held for a card that has not the keyboard yet, shared by the compositor's input filter and the plugin's thread.
pub struct Early {
    state: Mutex<State>,
    late: LateWaker,
}

impl Early {
    pub fn new(late: LateWaker) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::default(),
            late,
        })
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Reads one event on the compositor's thread, in order with every other key, and says whether it goes on. `tapped` is
    /// whether this event ends a tap of Super: a tap that opens a card begins the hold at once, before the plugin's thread has
    /// heard of it.
    pub fn read(&self, event: &InputEvent<'_>, tapped: bool) -> Verdict {
        if event.kind != InputKind::Key {
            return Verdict::Pass;
        }
        let pressed = event.pressed();
        let (verdict, wake) = {
            let mut state = self.state();
            // The modifiers are tracked whatever happens to the event, by code so that a keymap that changes while a key is down
            // cannot leave it down.
            if pressed {
                if is_modifier(event.keysym)
                    && !state.modifiers.iter().any(|(code, _)| *code == event.code)
                {
                    state.modifiers.push((event.code, event.keysym));
                }
            } else {
                state.modifiers.retain(|(code, _)| *code != event.code);
            }
            if tapped && state.phase == Phase::Idle {
                state.begin();
            }
            let ran_out = state.run_out(event.time_us);
            let (verdict, queued_after_hold) = if pressed {
                (Self::press(&mut state, event), false)
            } else {
                Self::release(&mut state, event)
            };
            (verdict, ran_out || queued_after_hold)
        };
        if wake {
            self.late.wake();
        }
        verdict
    }

    /// A key went down: held when the card can type it.
    fn press(state: &mut State, event: &InputEvent<'_>) -> Verdict {
        if !state.holding()
            || is_modifier(event.keysym)
            || event.flags & key_flags::SHORTCUTS_INHIBITED != 0
            || state.chord()
        {
            return Verdict::Pass;
        }
        let shift = state.shift();
        let Some((key, text)) = describe(event.keysym, shift) else {
            return Verdict::Pass;
        };
        state.taken.push((event.code, key.clone()));
        state.queue.push_back(Edge {
            key,
            text,
            pressed: true,
            shift,
        });
        Verdict::Drop
    }

    /// A key went up: the release of a held key is held too. Answers whether the card has something to type now.
    fn release(state: &mut State, event: &InputEvent<'_>) -> (Verdict, bool) {
        let Some(at) = state.taken.iter().position(|(code, _)| *code == event.code) else {
            return (Verdict::Pass, false);
        };
        // The window never heard this key go down: it does not hear it go up. The card hears both.
        let (_, key) = state.taken.remove(at);
        if state.phase == Phase::Idle {
            return (Verdict::Drop, false);
        }
        let shift = state.shift();
        state.queue.push_back(Edge {
            key,
            text: String::new(),
            pressed: false,
            shift,
        });
        (Verdict::Drop, !state.holding())
    }

    /// A card is opening from the plugin's thread (not by a tap the filter read): keys are held from now. A hold that a tap began
    /// goes on, with what it holds. Answers which opening it is.
    pub fn begin(&self) -> u64 {
        let mut state = self.state();
        if !state.holding() {
            state.begin();
        }
        state.generation
    }

    /// Which opening is running now.
    pub fn generation(&self) -> u64 {
        self.state().generation
    }

    /// The compositor gave the card of opening `generation` the keyboard: what was held is the card's to type.
    pub fn keyboard_given(&self, generation: u64) {
        {
            let mut state = self.state();
            if state.generation != generation || state.phase == Phase::Idle {
                return;
            }
            state.phase = Phase::Given;
        }
        self.late.wake();
    }

    /// The card is gone, or never came: nothing is held and a tap opens one. The releases of keys that were held still do not
    /// reach the window.
    pub fn end(&self) {
        let mut state = self.state();
        state.phase = Phase::Idle;
        state.queue.clear();
    }

    /// As [`end`](Self::end), for the card of opening `generation` only.
    pub fn end_of(&self, generation: u64) {
        if self.generation() == generation {
            self.end();
        }
    }

    /// What was held, in order, once it is the card's to type; nothing while keys are still held back.
    pub fn take(&self) -> Vec<Edge> {
        let mut state = self.state();
        if state.holding() {
            return Vec::new();
        }
        state.queue.drain(..).collect()
    }

    /// Whether the card has something to type.
    pub fn pending(&self) -> bool {
        let state = self.state();
        !state.holding() && !state.queue.is_empty()
    }
}

fn is_modifier(keysym: u32) -> bool {
    SHIFT.contains(&keysym) || CHORD.contains(&keysym)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SUPER_L: u32 = 0xffeb;
    const SHIFT_L: u32 = 0xffe1;
    const CONTROL_L: u32 = 0xffe3;
    const ALT_L: u32 = 0xffe9;
    const LEVEL3: u32 = 0xfe03;
    const RETURN: u32 = 0xff0d;
    const F5: u32 = 0xffc2;
    const F: (u32, u32) = (33, 0x66);
    const I: (u32, u32) = (23, 0x69);
    const R: (u32, u32) = (19, 0x72);
    const ONE: (u32, u32) = (2, 0x31);
    const SEMICOLON: (u32, u32) = (39, 0x3b);

    fn key(code: u32, keysym: u32, pressed: bool, at_ms: u64) -> InputEvent<'static> {
        let mut event = InputEvent::key(code, pressed);
        event.keysym = keysym;
        event.time_us = at_ms * 1000;
        event
    }

    fn early() -> Arc<Early> {
        Early::new(LateWaker::new())
    }

    /// A tap of Super at `at_ms`: the release that ends it begins the hold.
    fn tap(early: &Early, at_ms: u64) {
        assert_eq!(
            early.read(&key(125, SUPER_L, true, at_ms), false),
            Verdict::Pass
        );
        assert_eq!(
            early.read(&key(125, SUPER_L, false, at_ms + 60), true),
            Verdict::Pass
        );
    }

    fn down(early: &Early, (code, sym): (u32, u32), at_ms: u64) -> Verdict {
        early.read(&key(code, sym, true, at_ms), false)
    }

    fn up(early: &Early, (code, sym): (u32, u32), at_ms: u64) -> Verdict {
        early.read(&key(code, sym, false, at_ms), false)
    }

    fn typed(edges: &[Edge]) -> Vec<(String, bool)> {
        edges
            .iter()
            .map(|edge| (edge.text.clone(), edge.pressed))
            .collect()
    }

    #[test]
    fn keys_after_a_tap_are_held_in_order_with_their_releases_until_the_keyboard_is_given() {
        let early = early();
        tap(&early, 0);
        let generation = early.begin();
        assert_eq!(down(&early, F, 100), Verdict::Drop);
        assert_eq!(down(&early, I, 110), Verdict::Drop);
        assert_eq!(up(&early, F, 120), Verdict::Drop);
        assert_eq!(down(&early, R, 130), Verdict::Drop);
        assert_eq!(up(&early, I, 140), Verdict::Drop);
        assert_eq!(up(&early, R, 150), Verdict::Drop);
        assert!(
            early.take().is_empty(),
            "nothing is typed while the keyboard is not the card's"
        );
        assert!(!early.pending());
        early.keyboard_given(generation);
        assert!(early.pending());
        let edges = early.take();
        assert_eq!(
            typed(&edges),
            [
                ("f", true),
                ("i", true),
                ("", false),
                ("r", true),
                ("", false),
                ("", false)
            ]
            .map(|(text, pressed)| (text.to_owned(), pressed)),
            "every edge once, in the order it came"
        );
        assert_eq!(
            edges
                .iter()
                .map(|edge| edge.key.as_str())
                .collect::<Vec<_>>(),
            ["f", "i", "f", "r", "i", "r"],
            "a release names the key its press had"
        );
        assert!(early.take().is_empty(), "and no edge twice");
        assert_eq!(
            down(&early, ONE, 200),
            Verdict::Pass,
            "keys after the keyboard go where the compositor sends them"
        );
    }

    #[test]
    fn the_release_of_a_held_key_that_comes_after_the_keyboard_is_the_cards_and_not_the_windows() {
        let early = early();
        tap(&early, 0);
        let generation = early.begin();
        assert_eq!(down(&early, F, 100), Verdict::Drop);
        early.keyboard_given(generation);
        assert_eq!(up(&early, F, 150), Verdict::Drop);
        assert_eq!(
            early
                .take()
                .iter()
                .map(|edge| (edge.key.clone(), edge.pressed))
                .collect::<Vec<_>>(),
            [("f".to_owned(), true), ("f".to_owned(), false)]
        );
        assert_eq!(
            up(&early, F, 160),
            Verdict::Pass,
            "a key that was never held is nobody's business here"
        );
    }

    #[test]
    fn a_release_of_a_key_that_went_down_before_the_tap_goes_to_the_window() {
        let early = early();
        assert_eq!(
            down(&early, F, 0),
            Verdict::Pass,
            "no card: nothing is held"
        );
        tap(&early, 10);
        assert_eq!(up(&early, F, 100), Verdict::Pass);
        assert!(early.take().is_empty());
    }

    #[test]
    fn a_chord_is_not_held() {
        let early = early();
        tap(&early, 0);
        for modifier in [(37, CONTROL_L), (64, ALT_L), (125, SUPER_L), (108, LEVEL3)] {
            assert_eq!(
                down(&early, modifier, 100),
                Verdict::Pass,
                "a modifier goes on"
            );
            assert_eq!(
                down(&early, F, 110),
                Verdict::Pass,
                "{modifier:?} and a key is a chord"
            );
            assert_eq!(up(&early, F, 120), Verdict::Pass);
            assert_eq!(up(&early, modifier, 130), Verdict::Pass);
        }
        assert!(early.take().is_empty());
        early.keyboard_given(early.generation());
        assert!(
            early.take().is_empty(),
            "nothing of a chord reaches the card's queue"
        );
        assert_eq!(down(&early, F, 200), Verdict::Pass);
    }

    #[test]
    fn shift_makes_a_letter_a_capital_and_keys_the_filter_cannot_name_are_not_held() {
        let early = early();
        tap(&early, 0);
        let shift = (50, SHIFT_L);
        assert_eq!(down(&early, shift, 100), Verdict::Pass);
        assert_eq!(down(&early, F, 110), Verdict::Drop);
        assert_eq!(
            down(&early, ONE, 120),
            Verdict::Pass,
            "the first level's `1` is not what Shift+1 types: the key is the window's"
        );
        assert_eq!(down(&early, SEMICOLON, 125), Verdict::Pass);
        assert_eq!(up(&early, ONE, 126), Verdict::Pass);
        assert_eq!(up(&early, SEMICOLON, 127), Verdict::Pass);
        assert_eq!(up(&early, F, 130), Verdict::Drop);
        assert_eq!(up(&early, shift, 140), Verdict::Pass);
        assert_eq!(
            down(&early, (68, F5), 150),
            Verdict::Pass,
            "a key with no text and no meaning to the card"
        );
        assert_eq!(
            down(&early, ONE, 160),
            Verdict::Drop,
            "without Shift it is the digit"
        );
        early.keyboard_given(early.generation());
        let edges = early.take();
        assert_eq!(edges[0].text, "F");
        assert!(edges[0].shift);
        assert_eq!(edges.iter().filter(|edge| edge.pressed).count(), 2);
        assert_eq!(edges.last().map(|edge| edge.text.as_str()), Some("1"));
    }

    #[test]
    fn a_key_a_window_with_inhibited_shortcuts_owns_is_not_held() {
        let early = early();
        tap(&early, 0);
        let mut event = key(F.0, F.1, true, 100);
        event.flags = key_flags::SHORTCUTS_INHIBITED;
        assert_eq!(early.read(&event, false), Verdict::Pass);
        assert!(early.take().is_empty());
    }

    #[test]
    fn keys_that_move_or_end_are_held_by_name() {
        let early = early();
        tap(&early, 0);
        assert_eq!(down(&early, (28, RETURN), 100), Verdict::Drop);
        assert_eq!(up(&early, (28, RETURN), 110), Verdict::Drop);
        early.keyboard_given(early.generation());
        let edges = early.take();
        assert_eq!(edges[0].key, "Return");
        assert!(edges[0].text.is_empty());
    }

    #[test]
    fn a_second_tap_closes_and_holds_nothing() {
        let early = early();
        tap(&early, 0);
        early.keyboard_given(early.generation());
        tap(&early, 500);
        assert_eq!(
            down(&early, F, 700),
            Verdict::Pass,
            "the card was open: the second tap begins no hold"
        );
    }

    #[test]
    fn keys_are_held_for_a_second_at_most() {
        let early = early();
        tap(&early, 0);
        assert_eq!(down(&early, F, 900), Verdict::Drop);
        assert_eq!(
            down(&early, I, 1100),
            Verdict::Pass,
            "a compositor that never gave the keyboard does not eat the typing"
        );
        assert!(early.pending(), "what was held is the card's to type");
        assert_eq!(early.take().len(), 1);
    }

    #[test]
    fn a_card_that_goes_ends_the_hold_and_what_it_held_and_a_late_hook_of_an_old_card_ends_nothing()
    {
        let early = early();
        tap(&early, 0);
        let old = early.generation();
        assert_eq!(down(&early, F, 100), Verdict::Drop);
        early.end();
        assert!(early.take().is_empty(), "the queue goes with the card");
        assert_eq!(
            up(&early, F, 120),
            Verdict::Drop,
            "the window never heard the press"
        );
        assert_eq!(down(&early, I, 130), Verdict::Pass);
        tap(&early, 200);
        assert_ne!(early.generation(), old);
        early.end_of(old);
        early.keyboard_given(old);
        assert_eq!(
            down(&early, R, 300),
            Verdict::Drop,
            "the hold of the new card goes on"
        );
    }

    #[test]
    fn a_card_that_opens_without_a_tap_holds_from_the_turn_it_opens() {
        let early = early();
        let generation = early.begin();
        assert_eq!(down(&early, F, 100), Verdict::Drop);
        assert_eq!(
            early.begin(),
            generation,
            "an opening that is held already is the same opening"
        );
        assert_eq!(early.take().len(), 0);
    }

    #[test]
    fn describe_gives_the_first_levels_text_and_capitals_only_for_letters() {
        assert_eq!(
            describe(0x66, false),
            Some(("f".to_owned(), "f".to_owned()))
        );
        assert_eq!(describe(0x66, true), Some(("F".to_owned(), "F".to_owned())));
        assert_eq!(
            describe(0x20, true),
            Some(("space".to_owned(), " ".to_owned()))
        );
        assert_eq!(
            describe(0x31, false),
            Some(("1".to_owned(), "1".to_owned()))
        );
        assert_eq!(describe(0x31, true), None);
        assert_eq!(
            describe(0xe9, false),
            Some(("é".to_owned(), "é".to_owned()))
        );
        assert_eq!(describe(0xe9, true), None);
        assert_eq!(
            describe(0x0100_0416, false),
            Some(("Ж".to_owned(), "Ж".to_owned()))
        );
        assert_eq!(describe(0xffc2, false), None);
        assert_eq!(describe(0xffe1, false), None);
    }
}
