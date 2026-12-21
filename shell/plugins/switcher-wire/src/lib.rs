//! What the switcher's two plugins say to each other.
//!
//! The switcher is two Gnoblin plugins. A small native one (`shell/native/switcher-keys`) sits in the compositor's input path:
//! it owns the chords, hears the held modifier let go, and takes the keys that belong to the open switcher. The program
//! plugin (`shell/plugins/switcher`) draws the strip and focuses the window. They talk with plugin events (`emit_event`,
//! `on_event`), which arrive in the order they were sent.
//!
//! | Event                          | From    | Arguments                      | Meaning                                                     |
//! | ------------------------------ | ------- | ------------------------------ | ----------------------------------------------------------- |
//! | [`STEP`]                       | keys    | delta (int), first (bool)      | a chord went down, or Left or Right: move by `delta`        |
//! | [`COMMIT`]                     | keys    |                                | the held modifier was let go, or Return: use the choice     |
//! | [`CANCEL`]                     | keys    |                                | Escape: change nothing                                      |
//! | [`END`]                        | program |                                | the switcher is over: stop taking its keys                  |
//! | [`ENABLE`]                     | program | enabled (bool)                 | whether the chords are bound                                |
//! | [`KEYS_READY`]                 | keys    |                                | the key plugin started: say whether the chords are wanted   |

/// A chord went down (or repeated), or Left or Right was pressed: move the choice by `delta` (`1` or `-1`). `first` is true when
/// the key plugin saw no switcher open.
pub const STEP: &str = "bingux::switcher::step";
/// The modifier the chord holds was let go, or Return was pressed: focus the chosen window.
pub const COMMIT: &str = "bingux::switcher::commit";
/// Escape was pressed: close and change nothing.
pub const CANCEL: &str = "bingux::switcher::cancel";
/// The switcher ended (a click, an empty window list): the key plugin stops taking keys.
pub const END: &str = "bingux::switcher::end";
/// The program plugin says whether the chords are wanted (the `enabled` preference).
pub const ENABLE: &str = "bingux::switcher::enable";
/// The key plugin has started and binds nothing until it hears [`ENABLE`].
pub const KEYS_READY: &str = "bingux::switcher::keys-ready";

/// What a [`STEP`] says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Step {
    /// `1` forward, `-1` backward.
    pub delta: i32,
    /// No switcher was open when the key plugin heard it.
    pub first: bool,
}

impl Step {
    /// The arguments of the event: delta, then first.
    pub fn args(self) -> (i64, bool) {
        (i64::from(self.delta), self.first)
    }

    /// The step the arguments of an event say, or `None` for arguments that are not a step.
    pub fn from_args(delta: i64, first: bool) -> Option<Self> {
        let delta = match delta {
            1 => 1,
            -1 => -1,
            _ => return None,
        };
        Some(Self { delta, first })
    }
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

/// The modifier a chord holds: the switcher stays open while it is down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hold {
    Alt,
    Super,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_round_trips_through_its_arguments() {
        for step in [
            Step {
                delta: 1,
                first: true,
            },
            Step {
                delta: -1,
                first: false,
            },
        ] {
            let (delta, first) = step.args();
            assert_eq!(Step::from_args(delta, first), Some(step));
        }
        assert_eq!(Step::from_args(0, true), None);
        assert_eq!(Step::from_args(2, false), None);
    }
}
