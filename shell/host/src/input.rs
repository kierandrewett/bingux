//! Compositor input events as a content hears them.
//!
//! The compositor sends a node a press, a release, motion, a wheel turn, enter, leave, a key edge and (to a node that holds a
//! touch grab) touch points. It sends no auto-repeat and no modifier state, so [`InputState`] keeps both: it tracks the
//! modifier keys from their own events, and repeats a held key itself on a schedule the host drives.

use std::time::{Duration, Instant};

use crate::content::{Button, Input, Modifiers, TouchPhase};
use crate::stage::{Nid, NodeEvent};

/// How long a key is held before it repeats.
pub const REPEAT_DELAY: Duration = Duration::from_millis(500);

/// How long between repeats once it has started (about 33 a second).
pub const REPEAT_INTERVAL: Duration = Duration::from_millis(30);

/// The most repeats one call makes up for when the host was late; a host that slept for seconds does not type a page.
const MOST_CATCH_UP: u32 = 8;

/// A key being held down.
#[derive(Clone, Debug)]
struct Held {
    node: Nid,
    key: String,
    text: String,
    next: Instant,
}

/// The modifiers and the held key of one seat.
#[derive(Debug, Default)]
pub struct InputState {
    modifiers: Modifiers,
    held: Option<Held>,
}

/// Whether a key repeats: the ones that type, and the ones that move or delete.
fn repeats(key: &str, text: &str) -> bool {
    !text.is_empty()
        || matches!(
            key,
            "BackSpace"
                | "Delete"
                | "Left"
                | "Right"
                | "Up"
                | "Down"
                | "Home"
                | "End"
                | "Page_Up"
                | "Page_Down"
        )
}

/// Which modifier a key is, and whether it is the left or right one does not matter.
fn modifier_of(key: &str) -> Option<fn(&mut Modifiers) -> &mut bool> {
    match key {
        "Shift_L" | "Shift_R" => Some(|m| &mut m.shift),
        "Control_L" | "Control_R" => Some(|m| &mut m.ctrl),
        "Alt_L" | "Alt_R" | "Meta_L" | "Meta_R" => Some(|m| &mut m.alt),
        "Super_L" | "Super_R" => Some(|m| &mut m.logo),
        _ => None,
    }
}

impl InputState {
    /// The modifiers held now.
    pub fn modifiers(&self) -> Modifiers {
        self.modifiers
    }

    /// Reads one event. Returns what the content should hear, or `None` for an event kind it has no use for.
    pub fn map(&mut self, event: &NodeEvent, now: Instant) -> Option<Input> {
        let (x, y) = (event.x, event.y);
        match event.kind.as_str() {
            "enter" => Some(Input::PointerEnter { x, y }),
            "leave" => Some(Input::PointerLeave),
            "motion" => Some(Input::PointerMove { x, y }),
            "press" | "release" => Some(Input::PointerButton {
                x,
                y,
                button: Button::from_code(event.button),
                pressed: event.kind == "press",
            }),
            "scroll" => Some(Input::Scroll {
                x,
                y,
                dx: event.dx,
                dy: event.dy,
            }),
            "touch_down" => Some(touch(TouchPhase::Down, event)),
            "touch_motion" => Some(touch(TouchPhase::Move, event)),
            "touch_up" => Some(touch(TouchPhase::Up, event)),
            "touch_cancel" => Some(touch(TouchPhase::Cancel, event)),
            "key" => Some(self.key(event, now)),
            _ => None,
        }
    }

    fn key(&mut self, event: &NodeEvent, now: Instant) -> Input {
        if let Some(field) = modifier_of(&event.key) {
            *field(&mut self.modifiers) = event.pressed;
        }
        if event.pressed {
            if repeats(&event.key, &event.text) {
                self.held = Some(Held {
                    node: event.node,
                    key: event.key.clone(),
                    text: event.text.clone(),
                    next: now + REPEAT_DELAY,
                });
            }
        } else if self.held.as_ref().is_some_and(|held| held.key == event.key) {
            self.held = None;
        }
        Input::Key {
            key: event.key.clone(),
            text: event.text.clone(),
            pressed: event.pressed,
            repeat: false,
            modifiers: self.modifiers,
        }
    }

    /// When the held key next repeats, if one is held.
    pub fn next_repeat(&self) -> Option<Instant> {
        self.held.as_ref().map(|held| held.next)
    }

    /// The repeats due at `now`, with the node that has the key: one per interval since the last, at most a few.
    pub fn due_repeats(&mut self, now: Instant) -> Vec<(Nid, Input)> {
        let modifiers = self.modifiers;
        let Some(held) = self.held.as_mut() else {
            return Vec::new();
        };
        let mut due = Vec::new();
        while held.next <= now && due.len() < MOST_CATCH_UP as usize {
            due.push((
                held.node,
                Input::Key {
                    key: held.key.clone(),
                    text: held.text.clone(),
                    pressed: true,
                    repeat: true,
                    modifiers,
                },
            ));
            held.next += REPEAT_INTERVAL;
        }
        if held.next <= now {
            held.next = now + REPEAT_INTERVAL;
        }
        due
    }

    /// The keyboard went to another node, or the node closed: a key that was down will never report its release here, so
    /// neither the repeat nor the modifiers may go on.
    pub fn release_keyboard(&mut self) {
        self.held = None;
        self.modifiers = Modifiers::default();
    }

    /// Stops the repeat of keys held on `node`.
    pub fn forget_node(&mut self, node: Nid) {
        if self.held.as_ref().is_some_and(|held| held.node == node) {
            self.held = None;
        }
    }
}

fn touch(phase: TouchPhase, event: &NodeEvent) -> Input {
    Input::Touch {
        phase,
        id: event.button,
        x: event.x,
        y: event.y,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(kind: &str) -> NodeEvent {
        NodeEvent {
            node: Nid(7),
            kind: kind.to_owned(),
            x: 0.0,
            y: 0.0,
            button: 0,
            key: String::new(),
            text: String::new(),
            dx: 0.0,
            dy: 0.0,
            pressed: false,
        }
    }

    fn key(name: &str, text: &str, pressed: bool) -> NodeEvent {
        NodeEvent {
            key: name.to_owned(),
            text: text.to_owned(),
            pressed,
            ..event("key")
        }
    }

    #[test]
    fn pointer_kinds_map_with_their_positions_and_buttons() {
        let mut state = InputState::default();
        let now = Instant::now();
        let press = NodeEvent {
            x: 3.0,
            y: 4.0,
            button: 0x111,
            ..event("press")
        };
        assert_eq!(
            state.map(&press, now),
            Some(Input::PointerButton {
                x: 3.0,
                y: 4.0,
                button: Button::Right,
                pressed: true
            })
        );
        let release = NodeEvent {
            button: 0x110,
            ..event("release")
        };
        assert!(matches!(
            state.map(&release, now),
            Some(Input::PointerButton {
                button: Button::Left,
                pressed: false,
                ..
            })
        ));
        let scroll = NodeEvent {
            dx: 0.0,
            dy: -15.0,
            ..event("scroll")
        };
        assert!(matches!(state.map(&scroll, now), Some(Input::Scroll { dy, .. }) if dy == -15.0));
        assert_eq!(
            state.map(&event("enter"), now),
            Some(Input::PointerEnter { x: 0.0, y: 0.0 })
        );
        assert_eq!(state.map(&event("leave"), now), Some(Input::PointerLeave));
        assert_eq!(
            state.map(&event("request"), now),
            None,
            "a window request is no business of a surface"
        );
    }

    #[test]
    fn touch_points_carry_their_slot() {
        let mut state = InputState::default();
        let down = NodeEvent {
            button: 2,
            x: 9.0,
            y: 1.0,
            ..event("touch_down")
        };
        assert_eq!(
            state.map(&down, Instant::now()),
            Some(Input::Touch {
                phase: TouchPhase::Down,
                id: 2,
                x: 9.0,
                y: 1.0
            })
        );
    }

    #[test]
    fn modifier_keys_are_tracked_and_reported_with_the_next_key() {
        let mut state = InputState::default();
        let now = Instant::now();
        state.map(&key("Control_L", "", true), now);
        let Some(Input::Key { modifiers, .. }) = state.map(&key("a", "a", true), now) else {
            panic!("a key");
        };
        assert!(modifiers.ctrl && !modifiers.shift);
        state.map(&key("Control_L", "", false), now);
        assert_eq!(state.modifiers(), Modifiers::default());
    }

    #[test]
    fn a_held_key_repeats_after_the_delay_at_the_interval() {
        let mut state = InputState::default();
        let t0 = Instant::now();
        state.map(&key("a", "a", true), t0);
        assert_eq!(state.next_repeat(), Some(t0 + REPEAT_DELAY));
        assert!(
            state
                .due_repeats(t0 + REPEAT_DELAY - Duration::from_millis(1))
                .is_empty()
        );
        let due = state.due_repeats(t0 + REPEAT_DELAY);
        assert_eq!(due.len(), 1);
        assert!(
            matches!(&due[0].1, Input::Key { repeat: true, pressed: true, text, .. } if text == "a")
        );
        assert_eq!(due[0].0, Nid(7));
        let due = state.due_repeats(t0 + REPEAT_DELAY + REPEAT_INTERVAL * 3);
        assert_eq!(due.len(), 3, "one per interval since the last");
        state.map(&key("a", "a", false), t0 + Duration::from_secs(2));
        assert_eq!(
            state.next_repeat(),
            None,
            "releasing the key ends the repeat"
        );
    }

    #[test]
    fn a_late_host_makes_up_only_a_few_repeats() {
        let mut state = InputState::default();
        let t0 = Instant::now();
        state.map(&key("BackSpace", "", true), t0);
        let due = state.due_repeats(t0 + Duration::from_secs(30));
        assert_eq!(due.len(), MOST_CATCH_UP as usize);
        assert!(
            state
                .next_repeat()
                .is_some_and(|next| next > t0 + Duration::from_secs(30))
        );
    }

    #[test]
    fn modifier_and_function_keys_do_not_repeat() {
        let mut state = InputState::default();
        let now = Instant::now();
        state.map(&key("Shift_L", "", true), now);
        state.map(&key("Escape", "", true), now);
        state.map(&key("F5", "", true), now);
        assert_eq!(state.next_repeat(), None);
        state.map(&key("Left", "", true), now);
        assert!(
            state.next_repeat().is_some(),
            "arrows repeat though they type nothing"
        );
    }

    #[test]
    fn losing_the_keyboard_ends_the_repeat_and_the_modifiers() {
        let mut state = InputState::default();
        let now = Instant::now();
        state.map(&key("Control_L", "", true), now);
        state.map(&key("a", "a", true), now);
        state.release_keyboard();
        assert_eq!(state.next_repeat(), None);
        assert_eq!(state.modifiers(), Modifiers::default());
    }
}
