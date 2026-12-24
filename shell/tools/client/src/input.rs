//! Typing text into the focused app: the emoji picker's choice (`design/surfaces/emoji.md`, "Insertion").
//!
//! The worker is an input method (`zwp_input_method_v2`) for as long as it takes. When the app that has the keyboard has a text
//! field enabled (`zwp_text_input_v3`), the compositor activates the input method, and `commit_string` puts the text in the field
//! as if an input method had composed it: no key is synthesised and no keymap is uploaded. The picker closes first, so the keyboard
//! is back in the app by the time the worker is bound: the compositor replays what the field enabled to an input method that binds
//! late (`crates/protocols/zwp-text-input-v3/src/lib.rs`, failure mode 3).

use std::time::{Duration, Instant};

use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_registry::WlRegistry;
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::{Connection, Dispatch, QueueHandle, delegate_noop};
use wayland_protocols_misc::zwp_input_method_v2::client::zwp_input_method_manager_v2::ZwpInputMethodManagerV2;
use wayland_protocols_misc::zwp_input_method_v2::client::zwp_input_method_v2::{
    self, ZwpInputMethodV2,
};

use crate::wire;

/// What the input method has been told.
#[derive(Default)]
struct State {
    /// Whether the next `done` leaves a text field active.
    pending: bool,
    /// Whether a text field is active: what the last `done` said.
    active: bool,
    /// How many `done` events there have been: the serial `commit` must name.
    serial: u32,
    unavailable: bool,
}

/// Why the text was not typed.
pub fn refusal(reason: &str) -> String {
    format!("Could not insert emoji: {reason}")
}

/// Puts `text` into the focused app's text field, waiting up to `wait` for the field to be there.
pub fn insert(text: &str, wait: Duration) -> Result<(), String> {
    let conn = Connection::connect_to_env()
        .map_err(|error| refusal(&format!("no connection to the compositor ({error})")))?;
    let (globals, mut queue) = registry_queue_init::<State>(&conn).map_err(|error| {
        refusal(&format!(
            "the compositor's globals could not be read ({error})"
        ))
    })?;
    let qh = queue.handle();
    let manager = globals
        .bind::<ZwpInputMethodManagerV2, _, _>(&qh, 1..=1, ())
        .map_err(|_| refusal("the compositor does not offer an input method"))?;
    let seat = globals
        .bind::<WlSeat, _, _>(&qh, 1..=1, ())
        .map_err(|_| refusal("the compositor has no seat"))?;
    let method = manager.get_input_method(&seat, &qh, ());
    let mut state = State::default();
    let until = Instant::now() + wait;
    loop {
        if state.unavailable {
            return Err(refusal("another input method is already running"));
        }
        if state.active {
            method.commit_string(text.to_owned());
            method.commit(state.serial);
            // The round trip is what makes the compositor read the two requests before this process ends.
            queue
                .roundtrip(&mut state)
                .map_err(|error| refusal(&format!("the connection failed ({error})")))?;
            method.destroy();
            conn.flush()
                .map_err(|error| refusal(&format!("the connection failed ({error})")))?;
            return Ok(());
        }
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(refusal("focus a text field in an app and try again"));
        }
        wire::pump(
            &conn,
            &mut queue,
            &mut state,
            left.min(Duration::from_millis(100)),
        )?;
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: <WlRegistry as wayland_client::Proxy>::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwpInputMethodV2, ()> for State {
    fn event(
        state: &mut Self,
        _: &ZwpInputMethodV2,
        event: zwp_input_method_v2::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwp_input_method_v2::Event::Activate => state.pending = true,
            zwp_input_method_v2::Event::Deactivate => state.pending = false,
            zwp_input_method_v2::Event::Done => {
                state.serial = state.serial.wrapping_add(1);
                state.active = state.pending;
            }
            zwp_input_method_v2::Event::Unavailable => state.unavailable = true,
            _ => {}
        }
    }
}

delegate_noop!(State: ZwpInputMethodManagerV2);
delegate_noop!(State: ignore WlSeat);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusal_says_what_the_user_can_do() {
        assert_eq!(
            refusal("focus a text field in an app and try again"),
            "Could not insert emoji: focus a text field in an app and try again"
        );
    }
}
