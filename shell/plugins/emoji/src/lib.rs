//! `emoji`: the emoji picker of the Bingux shell, as a native Gnoblin plugin (`design/surfaces/emoji.md`).
//!
//! ```kdl
//! emoji {
//!     path "/path/to/libbingux_shell_emoji.so"
//!     prefix "/usr"
//! }
//! ```
//!
//! `path` loads the plugin; `prefix` says where the notification program is installed (below). `Super+period` opens the picker and
//! closes it again. It is a card of 440 by 408 logical pixels that takes the keyboard. It opens above the caret of the focused text
//! field when that field told the compositor where its caret is, else 32 % of the way down the primary output: type to search, the
//! arrow keys move the choice, Tab walks the field, the skin-tone button and the category strip, Return chooses, Escape closes.
//!
//! What it remembers is in `$XDG_STATE_HOME/bingux/emoji`: `recent.json` (the last 32 chosen, newest first) and `skin-tone.json`.
//!
//! | Name                          | Kind       | What                                                                             |
//! | ----------------------------- | ---------- | -------------------------------------------------------------------------------- |
//! | `emoji::open`                 | export     | opens the picker if it is closed; answers its status                              |
//! | `emoji::close`                | export     | closes it                                                                         |
//! | `emoji::status`               | export     | JSON: `visible`, `count`, `results`, `activations`, `query`, `selected`, `error`, `tone`, `category`, `x`, `y`, `width`, `height`, `caret` (the caret that placed the card, or null), `typing` (a choice waits for a text field) |
//! | `bingux.emoji.chosen`         | event out  | the emoji that was chosen (text)                                                  |
//! | `bingux.panel.opened/closed`  | event out  | `"emoji"` when the card came or went                                              |
//! | `bingux.panel.opened`         | event in   | another panel opened, so the picker closes                                        |
//!
//! # Inserting the choice
//!
//! A choice goes into the text field of the app that had the keyboard before the picker. The picker reads whether that window had an
//! enabled text field when the card opens; with none, a choice has nothing to type into and a notification says so
//! (`bingux-shell-client notify-message`, found by `BINGUX_SHELL_CLIENT`, else `<prefix>/libexec/bingux/bingux-shell-client` from the
//! block's `prefix`, else on `PATH`). With one, the picker closes, which gives the keyboard back; when the compositor says the window
//! has an enabled text field again (the seat's `text_input`), the picker asks it to type the emoji there (`Seat.commit_text`), at the
//! caret. No clock ends the wait: it ends when another window has the keyboard (the seat's `focus`), and the choice is dropped with
//! the same notification. `design/surfaces/emoji.md` says more.

pub mod catalogue;
pub mod insert;
pub mod model;
pub mod store;
pub mod surface;

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use bingux_shell_host::Say;
use bingux_shell_host::panels;
use bingux_shell_host::text_input::{self, Caret};
use bingux_shell_panes::ui::Tip;

use gnoblin::process::Stream;
use gnoblin::{Gnoblin, LogLevel, Val};

use crate::catalogue::Catalogue;
use crate::model::Picker;
use crate::store::Store;
use crate::surface::{Core, Outside, TipChange};

/// The chord that opens the picker and closes it again (`<Super>period`).
const KEY: &str = "Super+period";

/// What the picker tells the rest of the shell and the log, and what it asks of the compositor.
struct Events {
    host: gnoblin::Host,
    /// The program that tells the person a choice was not typed.
    client: String,
    /// The card of the tooltips the tone button and the categories ask for, over the picker and outside its surface.
    tooltips: bingux_shell_panes::tooltip::Tooltips<String>,
}

impl Outside for Events {
    fn chosen(&self, emoji: &str) {
        if let Err(error) = self
            .host
            .emit_event("bingux.emoji.chosen", &[Val::Text(emoji.to_owned())])
        {
            self.warn(&format!(
                "emoji: the choice could not be announced: {error}"
            ));
        }
    }

    fn caret(&self) -> Option<Caret> {
        text_input::caret(&self.host)
    }

    fn text_field(&self) -> bool {
        text_input::text_field(&self.host)
    }

    fn commit(&self, text: &str, done: Box<dyn FnOnce(Result<(), String>)>) -> Result<(), String> {
        text_input::commit_text(&self.host, text, done).map_err(|error| error.to_string())
    }

    fn focused_window(&self) -> Option<u64> {
        text_input::focused_window(&self.host)
    }

    fn failed(&self, reason: &str) {
        self.warn(&format!("emoji: a choice was not typed: {reason}"));
        if let Err(error) = self
            .host
            .command(&self.client)
            .args(["notify-message", "Could not insert emoji", reason])
            .stdout(Stream::Discard)
            .stderr(Stream::Inherit)
            .spawn()
        {
            self.warn(&format!(
                "emoji: the notification could not be shown ({error})"
            ));
        }
    }

    fn panel(&self, open: bool) {
        if open {
            panels::opened(&self.host, "emoji");
        } else {
            panels::closed(&self.host, "emoji");
        }
    }

    fn warn(&self, text: &str) {
        self.host.say(LogLevel::Warn, text);
    }

    fn tip(&self, change: TipChange) {
        match change {
            TipChange::Ask {
                key,
                text,
                anchor,
                place,
            } => {
                self.tooltips.place(place);
                self.tooltips.request(
                    key,
                    anchor,
                    Tip::new(text)
                        .above()
                        .timeout(Some(std::time::Duration::from_secs(8))),
                );
            }
            TipChange::Release(key) => self.tooltips.release(key),
            TipChange::Clear => self.tooltips.clear(),
        }
    }
}

/// The status the export answers, as the QML's `emoji status` did.
fn status(core: &Core) -> String {
    let picker = core.picker();
    let rect = core.rect();
    let caret = core.caret();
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
        "caret": caret.map(|c| serde_json::json!({"x": c.x, "y": c.y, "width": c.width, "height": c.height})),
        "typing": core.is_typing(),
    })
    .to_string()
}

thread_local! {
    /// The picker the catalogue's thread answers to, and that thread. Every native plugin shares one thread, but each library has its
    /// own thread-locals, so what a post reaches is looked up here; both go when the generation retires.
    static LOADING: RefCell<Option<(Weak<Core>, bingux_shell_host::Worker)>> = const { RefCell::new(None) };
}

/// Parses the bundled catalogue (526 KB of JSON, folded and lower-cased) on a thread of its own, and gives it to `core` on the plugin
/// thread when it is done: the plugin's start and the first opening never wait for it.
fn load_catalogue(host: &gnoblin::Host, core: &Rc<Core>) {
    let poster = host.poster();
    let spawned = bingux_shell_host::Worker::spawn(
        "emoji-catalogue",
        || {},
        move |_| {
            let catalogue = Catalogue::bundled();
            let _ = poster.post(move |g| {
                bingux_shell_host::watch(g, "emoji-catalogue", || {
                    let core = LOADING.with(|loading| {
                        loading
                            .borrow()
                            .as_ref()
                            .and_then(|(core, _)| core.upgrade())
                    });
                    if let Some(core) = core {
                        core.catalogue_ready(catalogue);
                    }
                });
            });
        },
    );
    match spawned {
        Ok(worker) => {
            LOADING.with(|loading| *loading.borrow_mut() = Some((Rc::downgrade(core), worker)));
            bingux_shell_host::on_shutdown(|| LOADING.with(|loading| *loading.borrow_mut() = None));
        }
        Err(error) => {
            // No thread: read it here, once.
            host.say(
                LogLevel::Warn,
                &format!("emoji: the catalogue is read on the plugin thread, no thread could be started: {error}"),
            );
            core.catalogue_ready(Catalogue::bundled());
        }
    }
}

/// The plugin: installs the chord and the exports, and runs the shell until the compositor stops the plugin.
///
/// # Errors
///
/// A subscription to the compositor was refused.
pub fn run(g: &Gnoblin) -> gnoblin::Result<()> {
    let setup = g.clone();
    let g = g.clone();
    bingux_shell_host::start(&setup, move |shell| {
        let host = g.host().clone();
        let store = Store::from_env();
        let (recent, tone) = store.as_ref().map_or((Vec::new(), 0), |store| {
            (store.load_recent(), store.load_tone())
        });
        let handle = shell.handle();
        let caps_handle = handle.clone();
        let core = Core::new(
            handle,
            Picker::loading(recent, tone),
            store,
            bingux_shell_host::Chores::start(&host, "emoji-chores"),
            Box::new({
                let host = host.clone();
                move || bingux_shell_host::outputs(&host)
            }),
            Box::new(move || caps_handle.caps()),
            Rc::new(Events {
                host: host.clone(),
                tooltips: bingux_shell_panes::tooltip::Tooltips::new(host.clone(), "emoji"),
                client: bingux_shell_host::install::libexec_program(
                    "BINGUX_SHELL_CLIENT",
                    "bingux-shell-client",
                ),
            }),
        );
        load_catalogue(&host, &core);
        if let Err(error) = listen(&g, &core) {
            host.say(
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
    {
        let core = Rc::clone(core);
        let changed: Rc<dyn Fn()> = Rc::new(move || core.outputs_changed());
        bingux_shell_host::on_outputs_change(host, &changed)?;
    }
    {
        let core = Rc::clone(core);
        let changed: Rc<dyn Fn()> = Rc::new(move || core.text_field_changed());
        text_input::on_text_field_change(host, &changed)?;
    }
    {
        let core = Rc::clone(core);
        let changed: Rc<dyn Fn()> = Rc::new(move || core.focus_changed());
        text_input::on_focus_change(host, &changed)?;
    }
    Ok(())
}

/// The entry point Gnoblin calls when it loads the plugin: a native plugin, a library in the compositor's process.
#[gnoblin::main]
fn entry(g: &gnoblin::Gnoblin) -> gnoblin::Result<()> {
    run(g)
}
