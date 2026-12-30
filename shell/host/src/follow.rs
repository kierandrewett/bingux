//! A surface that follows the desktop's colour scheme and accent while it runs.
//!
//! A plugin makes its roots with the appearance the environment pins and the shell's defaults ([`Appearance::default`]): it
//! reads nothing from the system, which blocks. The desktop's settings can still change under it, and the surfaces must
//! follow: the colour scheme changes the shell's accent, and the accent is the person's choice in GNOME Settings.
//! [`start`] reads them once at start-up and then again whenever `gsettings monitor org.gnome.desktop.interface`, the portal
//! or `bingux.toml` says something changed. Nothing polls: the listeners sleep in the kernel, and the one reader thread sleeps
//! on a channel.
//!
//! **One follower per process.** Every plugin is a library with its own copy of this module, so a follower of its own in each would
//! be thirteen reader threads, thirteen `gsettings monitor` children, thirteen portal connections and thirteen watches of the
//! same folder, all reading the same two values. The plugins share one through the plugin exports and events that
//! `design/shell.md` names as the channel between plugins, as [`crate::sound`] shares the audio meter: the first plugin to start
//! asks for the export [`EXPORT`], gets no answer, and owns the follower; a plugin that is answered reads the owner's appearance and
//! hears [`CHANGED`]. The owner emits [`RELEASED`] when it goes, and a reader that hears it asks again and, finding no owner,
//! takes the follower over. Only the owner has threads.
//!
//! The reader settles the appearance the way every window of bingux-ui does ([`Appearance::session`]): a `BINGUX_*` pin in the
//! environment wins over every other source, so a test or a capture that pins the scheme or the accent keeps its pin. Only the
//! scheme and the accent are followed, which are the keys the shell reads. Reduced motion, the corner radius and the rest stay
//! as each root was made with them.
//!
//! The reader leaves each new appearance in a mailbox and wakes the shell ([`Waker`]). The shell's turn then asks every
//! content to paint, and each [`EmbedContent`](crate::embed::EmbedContent), the root of a surface or of a popup, finds the
//! new appearance in its tick and gives it to its root, and works the look of its node out again if it keeps one
//! ([`EmbedContent::follow_look`](crate::embed::EmbedContent::follow_look)). A content a plugin holds itself is ticked by the plugin, so it follows
//! too, and a root made after the change starts with the new appearance.

use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use bingux_ui::embed::{Appearance, AppearanceWatch, Scheme, watch_session_appearance};
use gnoblin::{Host, LogLevel, Subscription, Val};
use serde_json::{Value, json};

use crate::log::Say;
use crate::shell::Waker;

/// The export that answers the owner's appearance (a JSON text, `null` before the owner's first read).
pub const EXPORT: &str = "bingux.appearance";
/// The event the owner emits after each change of the appearance. A reader calls the export again.
pub const CHANGED: &str = "bingux.appearance.changed";
/// The event the owner emits after every notice of its listeners (`gsettings monitor`, the portal, the folder of `bingux.toml`), whether
/// the appearance changed or not: a plugin that reads `bingux.toml` for its own settings looks at the file when it hears this.
pub const TOUCHED: &str = "bingux.config.touched";
/// The event the owner emits when it lets go (its plugin was turned off or reloaded), so that a reader takes the follower over.
pub const RELEASED: &str = "bingux.appearance.released";

/// Where the reader leaves what it read, for the plugin thread to take.
#[derive(Default)]
struct Mailbox {
    /// How many appearances have been left; 0 before the first.
    generation: AtomicU64,
    latest: Mutex<Option<Appearance>>,
}

impl Mailbox {
    /// Leaves `next`. False when it is what is there already: nothing to tell the shell.
    fn publish(&self, next: Appearance) -> bool {
        let mut latest = self
            .latest
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if latest.as_ref() == Some(&next) {
            return false;
        }
        *latest = Some(next);
        self.generation.fetch_add(1, Ordering::Release);
        true
    }
}

thread_local! {
    /// The mailbox of the plugin thread's follower, which its contents read.
    static MAILBOX: RefCell<Option<Arc<Mailbox>>> = const { RefCell::new(None) };
    /// The follower [`start`] made, which lives as long as the plugin thread.
    static RUNNING: RefCell<Option<Shared>> = const { RefCell::new(None) };
}

/// What a listener calls when something may have changed, on any thread.
pub type Notify = Box<dyn Fn() + Send + Sync>;

/// Starts the listeners and returns their guard, which stops them when dropped.
pub type Listen = Box<dyn FnOnce(Notify) -> Option<AppearanceWatch>>;

/// What the follower reads and listens to. [`Source::session`] is the desktop's; a test gives its own.
pub struct Source {
    /// The appearance now. Runs on the reader thread and may block.
    pub read: Box<dyn Fn() -> Appearance + Send>,
    /// Starts the listeners, which call the function they are given when something may have changed.
    pub listen: Listen,
}

impl Source {
    /// The desktop's: every source bingux-ui reads, and the changes of `gsettings monitor`, the portal and `bingux.toml`.
    pub fn session() -> Self {
        Self {
            read: Box::new(Appearance::session),
            listen: Box::new(|changed| Some(watch_session_appearance(changed))),
        }
    }
}

/// The running follower. Dropping it stops the listeners and the reader.
pub struct Follow {
    asks: Sender<()>,
    _watch: Option<AppearanceWatch>,
}

impl Follow {
    /// Says that the appearance may have changed, so it is read again. The listeners call this; a plugin that learns of a
    /// change another way may too. Bursts are read once.
    pub fn changed(&self) {
        let _ = self.asks.send(());
    }
}

/// What the owner does after each read, on its reader thread: it is told whether the appearance changed.
type Announce = Box<dyn Fn(bool) + Send>;

/// Follows the desktop's appearance for the plugin thread, which must call this: the contents on it take what is read. The
/// first read is made at once, so a surface made with the shell's defaults takes the person's settings as soon as they are
/// read. The first plugin to call it owns the follower and the others read from it (see the module's note). The follower lives
/// as long as the thread; [`crate::start`] calls this.
pub fn start(waker: Waker, host: &Host) {
    let shared = Shared::start(waker, host, Source::session);
    RUNNING.with(|running| *running.borrow_mut() = Some(shared));
}

/// Ends the plugin thread's follower: its listeners and its reader thread go with it, and so does the ownership.
pub fn stop() {
    RUNNING.with(|running| running.borrow_mut().take());
    MAILBOX.with(|slot| slot.borrow_mut().take());
}

/// A follower that is its own owner and shares nothing: [`start`] over `source`, for the tests.
pub fn start_with(waker: Waker, source: Source) -> Follow {
    let mailbox = Arc::new(Mailbox::default());
    MAILBOX.with(|slot| *slot.borrow_mut() = Some(Arc::clone(&mailbox)));
    Follow::run(mailbox, waker, source, Box::new(|_| {}))
}

impl Follow {
    /// Starts the reader thread and the listeners of `source`, and the first read. Each appearance the reader leaves in `mailbox`
    /// wakes `waker` and runs `announce`.
    fn run(mailbox: Arc<Mailbox>, waker: Waker, source: Source, announce: Announce) -> Self {
        let (asks, heard) = channel();
        let Source { read, listen } = source;
        let spawned = std::thread::Builder::new()
            .name("bingux-follow".into())
            .spawn(move || read_when_asked(&heard, &read, &mailbox, &waker, &announce));
        let follow = Follow {
            asks: asks.clone(),
            _watch: spawned
                .is_ok()
                .then(|| {
                    listen(Box::new(move || {
                        let _ = asks.send(());
                    }))
                })
                .flatten(),
        };
        follow.changed();
        follow
    }
}

/// The reader's loop: one read per burst of asks, until the follower is dropped.
fn read_when_asked(
    heard: &Receiver<()>,
    read: &dyn Fn() -> Appearance,
    mailbox: &Mailbox,
    waker: &Waker,
    announce: &dyn Fn(bool),
) {
    while heard.recv().is_ok() {
        while heard.try_recv().is_ok() {}
        let changed = mailbox.publish(read());
        if changed {
            waker.wake();
        }
        announce(changed);
    }
}

/// How long a plugin that reads `bingux.toml` goes without a look when nothing touched the config: the folder may not have existed
/// when the owner made its watches, and then no signal comes.
pub const CONFIG_SLOW_MS: u32 = 15_000;

/// Calls `look` on the plugin thread when the config may have changed: after each [`TOUCHED`], and every [`CONFIG_SLOW_MS`]. A
/// plugin looked at its file once a second; a look is a `stat`, but a second timer in each of several plugins is a wake-up of the
/// plugin thread for each of them.
///
/// # Errors
///
/// The event or the timer was refused.
pub fn on_config_touched(host: &Host, look: impl Fn() + 'static) -> gnoblin::Result<()> {
    let look = Rc::new(look);
    let heard = Rc::clone(&look);
    on_touched(host, move || heard())?;
    host.every(CONFIG_SLOW_MS, move |_| look())?;
    Ok(())
}

/// Calls `heard` on the plugin thread after each [`TOUCHED`], and nothing else: for a plugin whose worker looks at the files itself
/// (it is nudged with [`Stop::nudge`](crate::Stop::nudge), and has a slow look of its own).
///
/// # Errors
///
/// The event was refused.
pub fn on_touched(host: &Host, heard: impl Fn() + 'static) -> gnoblin::Result<Subscription> {
    Ok(host.on_event(TOUCHED, move |_| {
        heard();
        Ok(())
    })?)
}

/// The text [`EXPORT`] answers for `appearance`.
fn encode(appearance: &Appearance) -> String {
    json!({
        "version": 1,
        "scheme": appearance.scheme.gsettings_value(),
        "accent": appearance.accent,
        "reduced_motion": appearance.reduced_motion,
        "corner_radius": appearance.corner_radius,
    })
    .to_string()
}

/// The appearance a text of [`EXPORT`] says, or `None` for `null` (the owner has not read yet) and for a stranger.
fn decode(text: &str) -> Option<Appearance> {
    let value: Value = serde_json::from_str(text).ok()?;
    Some(Appearance {
        accent: value["accent"].as_str()?.to_owned(),
        scheme: Scheme::from_gsettings(value["scheme"].as_str()?),
        reduced_motion: value["reduced_motion"].as_bool()?,
        corner_radius: value["corner_radius"].as_f64()? as f32,
    })
}

/// What a plugin's follower is: the owner of the process's reader and listeners, or a reader of the owner's appearance.
pub struct Shared {
    _inner: Rc<Inner>,
}

struct Inner {
    host: Host,
    waker: Waker,
    mailbox: Arc<Mailbox>,
    /// What the owner's listeners are made with: the desktop's, or a test's.
    source: Box<dyn Fn() -> Source>,
    role: RefCell<Role>,
    /// The two event subscriptions, ended with the follower.
    listening: RefCell<Vec<Subscription>>,
}

enum Role {
    /// Not decided yet.
    Idle,
    /// Another plugin owns the follower and tells this one.
    Reader,
    /// This plugin runs the reader and the listeners and answers the export.
    Owner(Owned),
}

/// What the owner holds. The follower ends first (its reader is the one that announces), then the export.
struct Owned {
    follow: Follow,
    export: Option<Subscription>,
}

impl Shared {
    /// Starts following: asks for the owner's appearance, and starts the follower when nobody answers. `source` makes what the owner
    /// reads and listens to.
    fn start(waker: Waker, host: &Host, source: impl Fn() -> Source + 'static) -> Self {
        let mailbox = Arc::new(Mailbox::default());
        MAILBOX.with(|slot| *slot.borrow_mut() = Some(Arc::clone(&mailbox)));
        let inner = Rc::new(Inner {
            host: host.clone(),
            waker,
            mailbox,
            source: Box::new(source),
            role: RefCell::new(Role::Idle),
            listening: RefCell::new(Vec::new()),
        });
        // Listen first, ask second: events are not replayed, so a plugin that asked before it listened could miss the one the owner
        // emits in between.
        for (event, act) in [
            (CHANGED, Inner::heard as fn(&Rc<Inner>)),
            (RELEASED, Inner::released),
        ] {
            let weak: Weak<Inner> = Rc::downgrade(&inner);
            match host.on_event(event, move |_| {
                if let Some(inner) = weak.upgrade() {
                    act(&inner);
                }
                Ok(())
            }) {
                Ok(subscription) => inner.listening.borrow_mut().push(subscription),
                Err(error) => host.say(
                    LogLevel::Warn,
                    &format!("shell: the event {event} cannot be heard: {error}"),
                ),
            }
        }
        inner.claim();
        Self { _inner: inner }
    }
}

impl Inner {
    /// Asks for the owner's appearance: a plugin that is answered reads from it, and one that is not owns the follower.
    fn claim(self: &Rc<Self>) {
        match self.host.call_export(EXPORT, &[]) {
            Ok(text) => {
                *self.role.borrow_mut() = Role::Reader;
                self.deliver(&text);
            }
            Err(error) => self.own(&error.to_string()),
        }
    }

    /// The owner's appearance changed.
    fn heard(self: &Rc<Self>) {
        if !matches!(*self.role.borrow(), Role::Reader) {
            return;
        }
        if let Ok(text) = self.host.call_export(EXPORT, &[]) {
            self.deliver(&text);
        }
    }

    /// The owner let go: a reader asks again, and takes the follower over when nobody answers.
    fn released(self: &Rc<Self>) {
        if matches!(*self.role.borrow(), Role::Reader) {
            self.claim();
        }
    }

    fn deliver(&self, text: &str) {
        if let Some(appearance) = decode(text)
            && self.mailbox.publish(appearance)
        {
            self.waker.wake();
        }
    }

    /// Starts the follower and exports what it reads. `why` is what the ask for the export answered.
    fn own(self: &Rc<Self>, why: &str) {
        let poster = self.host.poster();
        let announce: Announce = Box::new(move |changed| {
            let _ = poster.post(move |host| {
                if changed {
                    let _ = host.emit_event(CHANGED, &[]);
                }
                let _ = host.emit_event(TOUCHED, &[]);
            });
        });
        let follow = Follow::run(
            Arc::clone(&self.mailbox),
            self.waker.clone(),
            (self.source)(),
            announce,
        );
        let answers = Arc::clone(&self.mailbox);
        let export = match self.host.export(EXPORT, move |_| {
            let latest = answers
                .latest
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            Ok(Val::Text(
                latest.as_ref().map_or_else(|| "null".to_owned(), encode),
            ))
        }) {
            Ok(subscription) => Some(subscription),
            Err(error) => {
                // A core without exports cannot share the follower: this plugin follows by itself and nothing else can ask.
                self.host.say(
                    LogLevel::Info,
                    &format!("shell: the appearance is not shared ({why}; {error})"),
                );
                None
            }
        };
        *self.role.borrow_mut() = Role::Owner(Owned { follow, export });
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        for subscription in self.listening.take() {
            let _ = subscription.unsubscribe();
        }
        let role = std::mem::replace(&mut *self.role.borrow_mut(), Role::Idle);
        if let Role::Owner(Owned { follow, export }) = role {
            // The follower ends first, then the export goes, then the readers are told: one that takes over finds no owner.
            drop(follow);
            if let Some(export) = export {
                let _ = export.unsubscribe();
            }
            let _ = self.host.emit_event(RELEASED, &[]);
        }
    }
}

/// How many appearances the plugin thread's follower has left, 0 with none.
pub(crate) fn generation() -> u64 {
    MAILBOX.with(|slot| {
        slot.borrow()
            .as_ref()
            .map_or(0, |mailbox| mailbox.generation.load(Ordering::Acquire))
    })
}

/// What the follower has left since `seen` generations, and the generation it is: `None` when nothing new. A content that is not a
/// surface's (a plugin that draws pictures for nodes of its own) reads the desktop's scheme and accent here, on the plugin thread,
/// when the shell's turn for a [`Waker`] runs ([`crate::Shell::on_wake`]).
pub fn since(seen: u64) -> Option<(u64, Appearance)> {
    MAILBOX.with(|slot| {
        let slot = slot.borrow();
        let mailbox = slot.as_ref()?;
        let generation = mailbox.generation.load(Ordering::Acquire);
        if generation == seen {
            return None;
        }
        let latest = mailbox
            .latest
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone()?;
        Some((generation, latest))
    })
}

/// `appearance` with the scheme and accent the follower has read, as a root made now should have them.
pub fn overlay(mut appearance: Appearance) -> Appearance {
    if let Some((_, live)) = since(0) {
        take_followed(&mut appearance, &live);
    }
    appearance
}

/// The appearance a root made now has: the shell's defaults with what the follower has read. A look that is worked out outside a
/// root (a popup's, whose root reads its opener's) takes it.
pub(crate) fn current() -> Appearance {
    overlay(Appearance::default())
}

/// Copies the values a surface follows from `live` into `appearance`: the scheme and the accent.
pub(crate) fn take_followed(appearance: &mut Appearance, live: &Appearance) {
    appearance.scheme = live.scheme;
    appearance.accent.clone_from(&live.accent);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_export_text_round_trips_and_a_stranger_is_refused() {
        let appearance = Appearance {
            accent: "teal".to_owned(),
            scheme: Scheme::PreferLight,
            reduced_motion: true,
            corner_radius: 9.5,
        };
        assert_eq!(decode(&encode(&appearance)), Some(appearance));
        assert_eq!(
            decode("null"),
            None,
            "the owner has not read yet: nothing to take"
        );
        assert_eq!(decode("not json"), None);
        assert_eq!(decode(r#"{"accent":"blue"}"#), None);
    }
}
