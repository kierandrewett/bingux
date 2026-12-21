//! `switcher-keys`: the window switcher's chords, held-modifier session and keys, as a native Gnoblin plugin.
//!
//! A held-modifier session needs a hook in the compositor's input path (`input_filter`), which a program plugin cannot have, so
//! the switcher is two plugins (`design/shell.md`, "Decisions"). This one binds `Alt+Tab`, `Alt+Shift+Tab`, `Super+Tab` and
//! `Super+Shift+Tab`, watches the modifier keys, takes the keys of an open switcher and tells the program plugin
//! (`shell/plugins/switcher`) what happened with plugin events ([`bingux_switcher_wire`]). It draws nothing and decides nothing
//! about windows.
//!
//! ```kdl
//! switcher-keys {
//!     path "/path/to/libbingux_switcher_keys.so"
//! }
//! ```
//!
//! The chords are not bound until the program plugin says they are wanted (its `enabled` preference), and they are unbound
//! again when it says they are not. Turn Gnoblin's bundled `window-switcher` off (`window-switcher false`), or both claim
//! `Alt+Tab`.

mod keys;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use bingux_switcher_wire as wire;
use gnoblin::hooks::InputKind;
use gnoblin::{Binding, Gnoblin, LogLevel, Val};

use keys::{Action, Key, Keys, Verdict};

/// Sends an event to the program plugin, and says so in the log when it cannot.
fn send(g: &Gnoblin, name: &str, args: &[Val]) {
    if let Err(error) = g.emit_event(name, args) {
        g.host().log_at(
            LogLevel::Warn,
            &format!("switcher-keys: `{name}` was not sent: {error}"),
        );
    }
}

/// What a key action says to the program plugin.
fn tell(g: &Gnoblin, action: Action) {
    match action {
        Action::Commit => send(g, wire::COMMIT, &[]),
        Action::Cancel => send(g, wire::CANCEL, &[]),
        Action::Step(delta) => send(
            g,
            wire::STEP,
            &[Val::Int(i64::from(delta)), Val::Bool(false)],
        ),
    }
}

thread_local! {
    /// The plugin's root, for what the input filter posts to the plugin thread: the filter runs on the compositor's thread, which
    /// cannot hold it.
    static ROOT: RefCell<Option<Gnoblin>> = const { RefCell::new(None) };
}

#[gnoblin::main]
fn main(g: &Gnoblin) -> gnoblin::Result<()> {
    let host = g.host();
    let keys = Arc::new(Keys::new());

    let filter = Arc::clone(&keys);
    let poster = host.poster();
    ROOT.with(|root| *root.borrow_mut() = Some(g.clone()));
    host.input_filter(0, move |event, _| {
        if event.kind != InputKind::Key {
            return gnoblin::hooks::Verdict::Pass;
        }
        let (verdict, action) = filter.filter(Key {
            pressed: event.pressed(),
            keysym: event.keysym,
            code: event.code,
        });
        if let Some(action) = action {
            // Dropped unrun when the generation retires first, which ends the switcher anyway.
            let _ = poster.post(move |_| {
                ROOT.with(|root| {
                    if let Some(g) = root.borrow().as_ref() {
                        tell(g, action);
                    }
                });
            });
        }
        match verdict {
            Verdict::Pass => gnoblin::hooks::Verdict::Pass,
            Verdict::Drop => gnoblin::hooks::Verdict::Drop,
        }
    })?;

    let seat = g.input()?.primary()?;
    let mut bindings: Vec<Binding> = Vec::new();
    for (chord, hold, delta) in wire::CHORDS {
        let keys = Arc::clone(&keys);
        let bound = seat.bind_with(
            chord,
            Some(move |g: &Gnoblin, _event| {
                let (held, was_open) = keys.open(hold);
                send(
                    g,
                    wire::STEP,
                    &[Val::Int(i64::from(delta)), Val::Bool(!was_open)],
                );
                if !held {
                    // The modifier went up before the plugin heard the chord: use the choice at once.
                    keys.close();
                    send(g, wire::COMMIT, &[]);
                }
                Ok(true)
            }),
            None,
        );
        match bound {
            Ok(binding) => {
                // Not claimed until the program plugin wants the chords.
                let _ = binding.set_enabled(false);
                bindings.push(binding);
            }
            Err(error) => host.log_at(
                LogLevel::Warn,
                &format!("switcher-keys: `{chord}` cannot be bound: {error}"),
            ),
        }
    }
    let bindings = Rc::new(bindings);

    {
        let bindings = Rc::clone(&bindings);
        let keys = Arc::clone(&keys);
        let _ = g.on_event(wire::ENABLE, move |_, args| {
            let wanted = matches!(args.first(), Some(Val::Bool(true)));
            for binding in bindings.iter() {
                binding.set_enabled(wanted)?;
            }
            if !wanted {
                keys.close();
            }
            Ok(())
        })?;
    }
    {
        let keys = Arc::clone(&keys);
        let _ = g.on_event(wire::END, move |_, _| {
            keys.close();
            Ok(())
        })?;
    }
    send(g, wire::KEYS_READY, &[]);
    g.log("switcher-keys: Alt+Tab and Super+Tab wait for the switcher");
    Ok(())
}
