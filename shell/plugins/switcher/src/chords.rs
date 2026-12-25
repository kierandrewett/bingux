//! The switcher's chords and the keys of an open switcher, on the compositor's input path.
//!
//! A held-modifier session needs a hook in the compositor's input path (`input_filter`): a chord is a claim the plugin hears a
//! turn after the compositor routed it, and the release of its modifier goes to the client that had the keyboard. A native
//! plugin has that hook, so the same plugin that draws the strip owns the chords. This module binds `Alt+Tab`,
//! `Alt+Shift+Tab`, `Super+Tab` and `Super+Shift+Tab`, watches the modifier keys ([`crate::keys`]), takes the keys of an open
//! switcher, and calls the [`Switcher`] on the plugin thread.
//!
//! The chords are bound only while the `enabled` preference is on ([`Chords::set_enabled`]). The filter itself runs on the
//! compositor's thread for every key, so it only reads a few atomics and a mutex and posts to the plugin thread
//! ([`gnoblin::Poster`]); it never touches the switcher.

use std::rc::Rc;
use std::sync::Arc;

use bingux_shell_host::Say;
use gnoblin::hooks::{InputKind, Verdict as Route};
use gnoblin::{Binding, Gnoblin, LogLevel};

use crate::keys::{Action, CHORDS, Key, Keys, Verdict};
use crate::switcher::Switcher;

/// The chords, the filter and the record they share.
pub struct Chords {
    keys: Arc<Keys>,
    bindings: Vec<Binding>,
}

/// What a key action does to the switcher.
fn apply(switcher: &Rc<Switcher>, action: Action) {
    match action {
        Action::Commit => switcher.commit(),
        Action::Cancel => switcher.cancel(),
        Action::Step(delta) => switcher.step(delta < 0),
    }
}

impl Chords {
    /// Installs the input filter and binds the chords, all off until [`set_enabled`](Self::set_enabled). `lookup` finds the
    /// switcher on the plugin thread: the filter's posts run there, and the switcher is a thread-local of the plugin.
    ///
    /// # Errors
    ///
    /// The compositor refused the input filter or the seat.
    pub fn install(
        g: &Gnoblin,
        switcher: &Rc<Switcher>,
        lookup: fn() -> Option<Rc<Switcher>>,
    ) -> gnoblin::Result<Self> {
        let host = g.host();
        let keys = Arc::new(Keys::new());

        let filter = Arc::clone(&keys);
        let poster = host.poster();
        host.input_filter(0, move |event, _| {
            if event.kind != InputKind::Key {
                return Route::Pass;
            }
            let (verdict, action) = filter.filter(Key {
                pressed: event.pressed(),
                keysym: event.keysym,
                code: event.code,
            });
            if let Some(action) = action {
                // Dropped unrun when the generation retires first, which ends the switcher anyway.
                let _ = poster.post(move |_| {
                    if let Some(switcher) = lookup() {
                        apply(&switcher, action);
                    }
                });
            }
            match verdict {
                Verdict::Pass => Route::Pass,
                Verdict::Drop => Route::Drop,
            }
        })?;

        let seat = g.input()?.primary()?;
        let mut bindings = Vec::new();
        for (chord, hold, delta) in CHORDS {
            let keys = Arc::clone(&keys);
            let switcher = Rc::downgrade(switcher);
            let bound = seat.bind_with(
                chord,
                Some(move |_: &Gnoblin, _event| {
                    let (held, _was_open) = keys.open(hold);
                    if let Some(switcher) = switcher.upgrade() {
                        switcher.step(delta < 0);
                        if !held {
                            // The modifier went up before the plugin heard the chord: use the choice at once.
                            keys.close();
                            switcher.commit();
                        }
                    }
                    Ok(true)
                }),
                None,
            );
            match bound {
                Ok(binding) => {
                    // Not claimed until the preference says the chords are wanted.
                    let _ = binding.set_enabled(false);
                    bindings.push(binding);
                }
                Err(error) => host.say(
                    LogLevel::Warn,
                    &format!("switcher: `{chord}` cannot be bound: {error}"),
                ),
            }
        }
        Ok(Self { keys, bindings })
    }

    /// Claims the chords or gives them back. Giving them back also ends a switch in progress for the keys' purposes.
    pub fn set_enabled(&self, wanted: bool) {
        for binding in &self.bindings {
            let _ = binding.set_enabled(wanted);
        }
        if !wanted {
            self.keys.close();
        }
    }

    /// The switcher is over (a click, an empty window list): the filter stops taking keys.
    pub fn end(&self) {
        self.keys.close();
    }
}
