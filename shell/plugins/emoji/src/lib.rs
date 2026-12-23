//! `emoji`: the emoji picker of the Bingux shell, as a native Gnoblin plugin (`design/surfaces/emoji.md`).
//!
//! ```kdl
//! emoji {
//!     path "/path/to/libbingux_shell_emoji.so"
//! }
//! ```
//!
//! The block takes no key. `Super+period` opens the picker and closes it again. It is a card of 440 by 408 logical pixels, 32 %
//! of the way down the primary output, that takes the keyboard: type to search, the arrow keys move the choice, Tab walks the
//! field, the skin-tone button and the category strip, Return chooses, Escape closes.
//!
//! What it remembers is in `$XDG_STATE_HOME/bingux/emoji`: `recent.json` (the last 32 chosen, newest first) and `skin-tone.json`.
//!
//! | Name                          | Kind       | What                                                                             |
//! | ----------------------------- | ---------- | -------------------------------------------------------------------------------- |
//! | `emoji::open`                 | export     | opens the picker if it is closed; answers its status                              |
//! | `emoji::close`                | export     | closes it                                                                         |
//! | `emoji::status`               | export     | JSON: `visible`, `count`, `results`, `activations`, `query`, `selected`, `error`, `tone`, `category`, `x`, `y`, `width`, `height` |
//! | `bingux.emoji.chosen`         | event out  | the emoji that was chosen (text)                                                  |
//! | `bingux.panel.opened/closed`  | event out  | `"emoji"` when the card came or went                                              |
//! | `bingux.panel.opened`         | event in   | another panel opened, so the picker closes                                        |
//!
//! # Inserting the choice
//!
//! A choice goes into the text field of the app that had the keyboard before the picker: the picker starts
//! `bingux-shell-client insert-text EMOJI` and closes. The program is an input method (`zwp_input_method_v2`) for as long as it takes:
//! when the app's text field is enabled again (`zwp_text_input_v3`), the compositor activates it and it commits the text. A plugin
//! cannot be a Wayland client of its own compositor, which is why it is a program. When no text field takes the text, or another
//! input method (IBus, fcitx) is running, the program says so in a notification. The program is found by `BINGUX_SHELL_CLIENT`,
//! else `<prefix>/libexec/bingux/bingux-shell-client` (the block's `prefix`), else on `PATH`. `design/surfaces/emoji.md` says why.

pub mod catalogue;
pub mod model;
pub mod store;
pub mod surface;

use std::cell::RefCell;
use std::rc::Rc;

use bingux_shell_host::panels;
use bingux_shell_host::{Anchor, Band, Outputs, Size, SurfaceSpec};
use gnoblin::process::Stream;
use gnoblin::{Gnoblin, LogLevel, Val};

use crate::catalogue::Catalogue;
use crate::model::Picker;
use crate::store::Store;
use crate::surface::{Carrier, Core, Outside};

/// The chord that opens the picker and closes it again (`<Super>period`).
const KEY: &str = "Super+period";

/// The size of the carrier surface: it draws nothing and takes nothing, so it is as small as a surface can be.
const CARRIER: u32 = 8;

/// What the picker tells the rest of the shell and the log, and how it types a choice.
struct Events {
    host: gnoblin::Host,
    /// The program that types into the focused app.
    client: String,
}

impl Outside for Events {
    fn chosen(&self, emoji: &str) -> Result<(), String> {
        if let Err(error) = self
            .host
            .emit_event("bingux.emoji.chosen", &[Val::Text(emoji.to_owned())])
        {
            self.warn(&format!(
                "emoji: the choice could not be announced: {error}"
            ));
        }
        self.host
            .command(&self.client)
            .args(["insert-text", emoji])
            .stdout(Stream::Discard)
            .stderr(Stream::Inherit)
            .spawn()
            .map(|_| ())
            .map_err(|error| {
                format!("Could not insert: the typing program did not start ({error}).")
            })
    }

    fn panel(&self, open: bool) {
        if open {
            panels::opened(&self.host, "emoji");
        } else {
            panels::closed(&self.host, "emoji");
        }
    }

    fn warn(&self, text: &str) {
        self.host.log_at(LogLevel::Warn, text);
    }
}

/// The status the export answers, as the QML's `emoji status` did.
fn status(core: &Core) -> String {
    let picker = core.picker();
    let rect = core.rect();
    serde_json::json!({
        "visible": core.is_open(),
        "count": picker.catalogue_len(),
        "results": picker.count(),
        "activations": core.activations(),
        "query": picker.query(),
        "selected": picker.selected_emoji().unwrap_or(""),
        "error": picker.error(),
        "tone": picker.tone(),
        "category": picker.category(),
        "x": rect.map_or(0.0, |r| r.x),
        "y": rect.map_or(0.0, |r| r.y),
        "width": rect.map_or(0.0, |r| r.width),
        "height": rect.map_or(0.0, |r| r.height),
    })
    .to_string()
}

/// The plugin: installs the carrier, the chord and the exports, and runs the shell until the compositor stops the plugin.
///
/// # Errors
///
/// A subscription to the compositor was refused.
pub fn run(g: &Gnoblin) -> gnoblin::Result<()> {
    let setup = g.clone();
    let g = g.clone();
    bingux_shell_host::start(&setup, move |shell| {
        let host = g.host().clone();
        let outputs = Rc::new(RefCell::new(Vec::new()));
        let mut spec = SurfaceSpec::new(
            "bingux-emoji",
            Band::Overlay,
            Anchor {
                top: true,
                left: true,
                ..Anchor::default()
            },
            Size {
                width: CARRIER,
                height: CARRIER,
            },
        );
        spec.input = false;
        spec.draws = false;
        spec.outputs = Outputs::Primary;
        let known = Rc::clone(&outputs);
        shell.add_surface(
            spec,
            Box::new(move |attach| Box::new(Carrier::new(&known, attach))),
        );

        let catalogue = match Catalogue::bundled() {
            Ok(catalogue) => Some(Rc::new(catalogue)),
            Err(error) => {
                host.log_at(
                    LogLevel::Warn,
                    &format!("emoji: the catalogue could not be read: {error}"),
                );
                None
            }
        };
        let store = Store::from_env();
        let (recent, tone) = store.as_ref().map_or((Vec::new(), 0), |store| {
            (store.load_recent(), store.load_tone())
        });
        let handle = shell.handle();
        let caps_handle = handle.clone();
        let core = Core::new(
            handle,
            Picker::new(catalogue, recent, tone),
            store,
            outputs,
            Box::new(move || caps_handle.caps()),
            Box::new(Events {
                host: host.clone(),
                client: bingux_shell_host::install::libexec_program(
                    "BINGUX_SHELL_CLIENT",
                    "bingux-shell-client",
                ),
            }),
        );
        if let Err(error) = listen(&g, &core) {
            host.log_at(
                LogLevel::Warn,
                &format!("emoji: it could not listen to the compositor: {error}"),
            );
        }
    })
}

/// The chord, the exports and the panel events.
fn listen(g: &Gnoblin, core: &Rc<Core>) -> gnoblin::Result<()> {
    let host = g.host();
    let seat = g.input()?.primary()?;
    {
        let core = Rc::clone(core);
        seat.bind_with(
            KEY,
            Some(move |_: &Gnoblin, _event| {
                core.toggle();
                Ok(true)
            }),
            None,
        )?;
    }
    {
        let core = Rc::clone(core);
        host.export("emoji::open", move |_| {
            core.open();
            Ok(Val::Text(status(&core)))
        })?;
    }
    {
        let core = Rc::clone(core);
        host.export("emoji::close", move |_| {
            core.close();
            Ok(Val::Text(status(&core)))
        })?;
    }
    {
        let core = Rc::clone(core);
        host.export("emoji::status", move |_| Ok(Val::Text(status(&core))))?;
    }
    {
        let core = Rc::clone(core);
        panels::listen(
            host,
            "emoji",
            |panel| panel == "emoji",
            move |_| core.close(),
        );
    }
    Ok(())
}

/// The entry point Gnoblin calls when it loads the plugin: a native plugin, a library in the compositor's process.
#[gnoblin::main]
fn entry(g: &gnoblin::Gnoblin) -> gnoblin::Result<()> {
    run(g)
}
