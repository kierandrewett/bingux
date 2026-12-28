//! `emoji`: the emoji picker of the Bingux shell, as a native Gnoblin plugin (`design/surfaces/emoji.md`).
//!
//! ```kdl
//! emoji {
//!     path "/path/to/libbingux_shell_emoji.so"
//!     prefix "/usr"
//! }
//! ```
//!
//! `path` loads the plugin; `prefix` says where the typing program is installed (below). `Super+period` opens the picker and closes
//! it again. It is a card of 440 by 408 logical pixels, 32 %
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
//! A choice closes the card and is kept; a notice asks for `Super+period` again (`EmojiPicker.qml:225-231`). That press does not open
//! the card: it starts `bingux-shell-client insert-text EMOJI`, which puts the text into the text field of the app that has the
//! keyboard. The program is an input method (`zwp_input_method_v2`) for as long as it takes: when the app's text field is enabled
//! (`zwp_text_input_v3`), the compositor activates it and it commits the text. A plugin cannot be a Wayland client of its own
//! compositor, which is why it is a program. When no text field takes the text, or another input method (IBus, fcitx) is running,
//! the program says so in a notification and the choice stays for another press. The program is found by `BINGUX_SHELL_CLIENT`, else
//! `<prefix>/libexec/bingux/bingux-shell-client` (the block's `prefix`), else on `PATH`. `design/surfaces/emoji.md` says why.

pub mod catalogue;
pub mod model;
pub mod store;
pub mod surface;

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use bingux_shell_host::Say;
use bingux_shell_host::panels;
use bingux_shell_panes::ui::Tip;

use gnoblin::process::Stream;
use gnoblin::{Gnoblin, LogLevel, Val};

use crate::catalogue::Catalogue;
use crate::model::Picker;
use crate::store::Store;
use crate::surface::{Core, Outside, TipChange};

/// The chord that opens the picker and closes it again (`<Super>period`).
const KEY: &str = "Super+period";

/// What the picker tells the rest of the shell and the log, and how it types a choice.
struct Events {
    host: gnoblin::Host,
    /// The program that types into the focused app.
    client: String,
    /// The card of the tooltips the tone button and the categories ask for, over the picker and outside its surface.
    tooltips: bingux_shell_panes::tooltip::Tooltips<String>,
}

/// What a notice says: the summary, then the body, as the QML's `ShellNotifications.send` sends it (`shell_notify.py`): the error
/// icon, the `device.error` category and the body escaped as HTML.
pub fn notice(summary: &str, body: &str) -> bingux_ui::platform::notify::Notification {
    let escaped = body
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#x27;");
    bingux_ui::platform::notify::Notification::new(summary)
        .body(escaped)
        .app_name("Bingux")
        .icon("dialog-error-symbolic")
        .category("device.error")
}

impl Events {
    /// Posts `notice` on the bus from a thread of its own: a call to the bus waits for the answer, and the plugin thread never
    /// waits.
    fn tell(&self, summary: &str, body: &str) {
        send_notice(self.host.poster(), notice(summary, body));
    }
}

/// Sends a notice from a thread of its own, logging what goes wrong through `poster`.
fn send_notice(poster: gnoblin::Poster, notice: bingux_ui::platform::notify::Notification) {
    let for_thread = poster;
    let spawned = std::thread::Builder::new()
        .name("emoji-notice".to_owned())
        .spawn(move || {
            if let Err(error) = bingux_ui::platform::notify::send(&notice) {
                for_thread.log_at(
                    LogLevel::Warn,
                    &format!("emoji: a notice was not delivered: {error}"),
                );
            }
        });
    if let Err(error) = spawned {
        poster.log_at(
            LogLevel::Warn,
            &format!("emoji: a notice could not be sent: {error}"),
        );
    }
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
        // The card goes and the shortcut inserts: the QML staged the choice and asked for the chord again
        // (`EmojiPicker.qml:225-231`), so the app has the keyboard back when the text is typed.
        self.tell(
            "Emoji selected",
            "Press Super+. again to insert it into the focused text field.",
        );
    }

    fn type_text(&self, emoji: &str, done: Box<dyn FnOnce(bool)>) {
        // Called by the exit of the program, or by the failure to start it, whichever comes: once.
        let done = Rc::new(RefCell::new(Some(done)));
        let on_exit = Rc::clone(&done);
        let started = self
            .host
            .command(&self.client)
            .args(["insert-text", emoji])
            .stdout(Stream::Discard)
            .stderr(Stream::Inherit)
            .on_exit(move |_, exit| {
                // The program says why it could not type, in a notice of its own.
                if let Some(done) = on_exit.borrow_mut().take() {
                    done(exit.code == Some(0));
                }
            })
            .spawn();
        if let Err(error) = started {
            self.tell(
                "Could not insert emoji",
                &format!("The typing program did not start ({error})."),
            );
            if let Some(done) = done.borrow_mut().take() {
                done(false);
            }
        }
    }

    fn inserted(&self) {
        self.tell("Emoji inserted", "");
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
            Box::new(Events {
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
    Ok(())
}

/// The entry point Gnoblin calls when it loads the plugin: a native plugin, a library in the compositor's process.
#[gnoblin::main]
fn entry(g: &gnoblin::Gnoblin) -> gnoblin::Result<()> {
    run(g)
}
