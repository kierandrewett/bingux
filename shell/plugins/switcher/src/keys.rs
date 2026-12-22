//! The keys of an open switcher, decided on the compositor's thread.
//!
//! A chord is a claim the plugin hears on its own thread a turn after the compositor routed it. Letting go of the held
//! modifier ends the switch, and that release is no part of the claim: it goes to the client that had the keyboard. So the
//! filter watches the modifier keys of every keyboard, in order with the chord, and says when the chord's modifier is let go.
//!
//! A key is known by its keysym, what the keymap makes it, and not by its code: a layout that moves Alt or Super to another
//! key and a virtual keyboard with a keymap of its own hold the chord with the keys they name.
//!
//! While a switcher is open the filter takes Escape (cancel), Return (use the choice), Left and Right (move), lets Tab and the
//! modifiers through (the chord's claim moves the choice on Tab), and takes every other key, as a modal session does. The
//! release of a key whose press it took is taken too, so no client hears half a key.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// The modifier a chord holds: the switcher stays open while it is down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hold {
    Alt,
    Super,
}

/// The chords, each with the modifier it holds and the direction it goes: `Alt+Tab` and `Super+Tab` forward, the same with
/// Shift backward (`WindowSwitcher.qml:380-405`). A chord is matched by the keysym the keymap gives the key with the modifiers
/// down, so a layout whose Shift+Tab is `ISO_Left_Tab` (the US layout) needs that spelling, and one whose Shift+Tab is still
/// `Tab` needs the plain one; the two are never both true of one keyboard.
pub const CHORDS: [(&str, Hold, i32); 6] = [
    ("Alt+Tab", Hold::Alt, 1),
    ("Alt+Shift+Tab", Hold::Alt, -1),
    ("Alt+Shift+ISO_Left_Tab", Hold::Alt, -1),
    ("Super+Tab", Hold::Super, 1),
    ("Super+Shift+Tab", Hold::Super, -1),
    ("Super+Shift+ISO_Left_Tab", Hold::Super, -1),
];

const ESCAPE: u32 = 0xff1b;
const RETURN: u32 = 0xff0d;
const KEYPAD_ENTER: u32 = 0xff8d;
const LEFT: u32 = 0xff51;
const RIGHT: u32 = 0xff53;
const TAB: u32 = 0xff09;
const ISO_LEFT_TAB: u32 = 0xfe20;

/// The modifier keysyms: Alt and Meta, Super, Shift, Control, Hyper and the lock keys never end a switch.
const ALT: [u32; 2] = [0xffe9, 0xffea];
const SUPER: [u32; 2] = [0xffeb, 0xffec];
const OTHER_MODIFIERS: [u32; 8] = [
    0xffe1, 0xffe2, 0xffe3, 0xffe4, 0xffe7, 0xffe8, 0xffed, 0xffee,
];

/// What a key does to the switcher.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Use the choice and close.
    Commit,
    /// Close and change nothing.
    Cancel,
    /// Move the choice.
    Step(i32),
}

/// What the filter does with the key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Pass,
    Drop,
}

/// One key event as the filter reads it.
#[derive(Clone, Copy, Debug)]
pub struct Key {
    pub pressed: bool,
    pub keysym: u32,
    pub code: u32,
}

fn hold_of(keysym: u32) -> Option<Hold> {
    if ALT.contains(&keysym) {
        Some(Hold::Alt)
    } else if SUPER.contains(&keysym) {
        Some(Hold::Super)
    } else {
        None
    }
}

fn is_modifier(keysym: u32) -> bool {
    hold_of(keysym).is_some() || OTHER_MODIFIERS.contains(&keysym)
}

#[derive(Default)]
struct Held {
    /// Alt and Super keys that are down, by code, each with the modifier its keysym named when it went down.
    holds: Vec<(u32, Hold)>,
    /// Keys the filter took the press of, by code.
    taken: Vec<u32>,
}

/// The record the filter and the plugin thread share.
#[derive(Default)]
pub struct Keys {
    held: Mutex<Held>,
    alt: AtomicBool,
    sup: AtomicBool,
}

impl Keys {
    pub fn new() -> Self {
        Self::default()
    }

    fn held(&self) -> MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn flag(&self, hold: Hold) -> &AtomicBool {
        match hold {
            Hold::Alt => &self.alt,
            Hold::Super => &self.sup,
        }
    }

    fn is_open(&self) -> bool {
        self.alt.load(Ordering::SeqCst) || self.sup.load(Ordering::SeqCst)
    }

    fn down(held: &Held, hold: Hold) -> bool {
        held.holds.iter().any(|(_, down)| *down == hold)
    }

    /// Marks a switcher open on `hold`, and answers whether that modifier is still down and whether one was open before. When it
    /// is not down the user let go before the plugin heard the chord: the caller commits at once. The filter lets go of a key
    /// under the lock and then reads the flag, and this sets the flag and then reads the keys under the lock, so they cannot
    /// both miss the release.
    pub fn open(&self, hold: Hold) -> (bool, bool) {
        let was_open = self.is_open();
        self.flag(hold).store(true, Ordering::SeqCst);
        let held = Self::down(&self.held(), hold);
        (held, was_open)
    }

    /// Marks every switcher closed.
    pub fn close(&self) {
        self.alt.store(false, Ordering::SeqCst);
        self.sup.store(false, Ordering::SeqCst);
    }

    /// The filter: what to do with `key`, and what to ask of the plugin thread.
    pub fn filter(&self, key: Key) -> (Verdict, Option<Action>) {
        let mut held = self.held();
        if key.pressed {
            if let Some(hold) = hold_of(key.keysym) {
                if !held.holds.iter().any(|(code, _)| *code == key.code) {
                    held.holds.push((key.code, hold));
                }
                return (Verdict::Pass, None);
            }
            if is_modifier(key.keysym) || !self.is_open() {
                return (Verdict::Pass, None);
            }
            let action = match key.keysym {
                TAB | ISO_LEFT_TAB => return (Verdict::Pass, None),
                ESCAPE => Some(Action::Cancel),
                RETURN | KEYPAD_ENTER => Some(Action::Commit),
                LEFT => Some(Action::Step(-1)),
                RIGHT => Some(Action::Step(1)),
                _ => None,
            };
            if !held.taken.contains(&key.code) {
                held.taken.push(key.code);
            }
            if matches!(action, Some(Action::Cancel | Action::Commit)) {
                self.close();
            }
            return (Verdict::Drop, action);
        }
        if let Some(at) = held.holds.iter().position(|(code, _)| *code == key.code) {
            let (_, hold) = held.holds.remove(at);
            let ends = !Self::down(&held, hold) && self.flag(hold).swap(false, Ordering::SeqCst);
            if ends {
                self.close();
                return (Verdict::Pass, Some(Action::Commit));
            }
            return (Verdict::Pass, None);
        }
        if let Some(at) = held.taken.iter().position(|code| *code == key.code) {
            held.taken.remove(at);
            return (Verdict::Drop, None);
        }
        (Verdict::Pass, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALT_L: Key = Key {
        pressed: true,
        keysym: 0xffe9,
        code: 56,
    };
    const TAB_KEY: Key = Key {
        pressed: true,
        keysym: TAB,
        code: 15,
    };

    fn up(key: Key) -> Key {
        Key {
            pressed: false,
            ..key
        }
    }

    fn pressed(keysym: u32, code: u32) -> Key {
        Key {
            pressed: true,
            keysym,
            code,
        }
    }

    #[test]
    fn letting_go_of_alt_commits_a_switcher_that_alt_opened() {
        let keys = Keys::new();
        assert_eq!(keys.filter(ALT_L), (Verdict::Pass, None));
        assert_eq!(keys.open(Hold::Alt), (true, false));
        assert_eq!(keys.filter(TAB_KEY), (Verdict::Pass, None));
        assert_eq!(keys.filter(up(TAB_KEY)), (Verdict::Pass, None));
        assert_eq!(
            keys.filter(up(ALT_L)),
            (Verdict::Pass, Some(Action::Commit))
        );
        assert!(!keys.is_open());
    }

    #[test]
    fn a_release_with_no_switcher_open_is_nobodys() {
        let keys = Keys::new();
        keys.filter(ALT_L);
        assert_eq!(keys.filter(up(ALT_L)), (Verdict::Pass, None));
    }

    #[test]
    fn a_chord_whose_alt_went_up_first_is_told_so() {
        let keys = Keys::new();
        assert_eq!(keys.open(Hold::Alt), (false, false));
    }

    #[test]
    fn a_second_chord_finds_the_switcher_open() {
        let keys = Keys::new();
        keys.filter(ALT_L);
        keys.open(Hold::Alt);
        assert_eq!(keys.open(Hold::Alt), (true, true));
    }

    #[test]
    fn the_other_alt_key_keeps_the_chord_held() {
        let keys = Keys::new();
        let right = pressed(0xffea, 100);
        keys.filter(ALT_L);
        keys.filter(right);
        keys.open(Hold::Alt);
        assert_eq!(keys.filter(up(ALT_L)), (Verdict::Pass, None));
        assert_eq!(
            keys.filter(up(right)),
            (Verdict::Pass, Some(Action::Commit))
        );
    }

    #[test]
    fn super_ends_a_super_switcher_and_alt_does_not() {
        let keys = Keys::new();
        let super_l = pressed(0xffeb, 125);
        keys.filter(ALT_L);
        keys.filter(super_l);
        keys.open(Hold::Super);
        assert_eq!(keys.filter(up(ALT_L)), (Verdict::Pass, None));
        assert_eq!(
            keys.filter(up(super_l)),
            (Verdict::Pass, Some(Action::Commit))
        );
    }

    #[test]
    fn escape_return_and_the_arrows_are_taken_while_open() {
        let keys = Keys::new();
        keys.filter(ALT_L);
        keys.open(Hold::Alt);
        let right = pressed(RIGHT, 106);
        assert_eq!(keys.filter(right), (Verdict::Drop, Some(Action::Step(1))));
        assert_eq!(keys.filter(up(right)), (Verdict::Drop, None));
        assert_eq!(
            keys.filter(pressed(LEFT, 105)),
            (Verdict::Drop, Some(Action::Step(-1)))
        );
        assert_eq!(
            keys.filter(pressed(RETURN, 28)),
            (Verdict::Drop, Some(Action::Commit))
        );
        assert!(!keys.is_open());
    }

    #[test]
    fn escape_cancels_and_closes() {
        let keys = Keys::new();
        keys.filter(ALT_L);
        keys.open(Hold::Alt);
        assert_eq!(
            keys.filter(pressed(ESCAPE, 1)),
            (Verdict::Drop, Some(Action::Cancel))
        );
        assert!(!keys.is_open());
        assert_eq!(keys.filter(up(ALT_L)), (Verdict::Pass, None));
    }

    #[test]
    fn other_keys_are_taken_and_their_releases_too_but_only_theirs() {
        let keys = Keys::new();
        let before = pressed(0x61, 30);
        assert_eq!(keys.filter(before), (Verdict::Pass, None));
        keys.filter(ALT_L);
        keys.open(Hold::Alt);
        let up_key = pressed(0xff52, 103);
        assert_eq!(keys.filter(up_key), (Verdict::Drop, None));
        assert_eq!(keys.filter(up(up_key)), (Verdict::Drop, None));
        // A key that went down before the switcher is let go of as usual.
        assert_eq!(keys.filter(up(before)), (Verdict::Pass, None));
    }

    #[test]
    fn nothing_is_taken_while_closed() {
        let keys = Keys::new();
        assert_eq!(keys.filter(pressed(RETURN, 28)), (Verdict::Pass, None));
        assert_eq!(keys.filter(pressed(LEFT, 105)), (Verdict::Pass, None));
    }
}
