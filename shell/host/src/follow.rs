//! A surface that follows the desktop's colour scheme and accent while it runs.
//!
//! A plugin makes its roots with the appearance the environment pins and the shell's defaults ([`Appearance::default`]): it
//! reads nothing from the system, which blocks. The desktop's settings can still change under it, and the surfaces must
//! follow: the colour scheme changes the shell's accent, and the accent is the person's choice in GNOME Settings.
//! [`start`] reads them once at start-up and then again whenever `gsettings monitor org.gnome.desktop.interface`, the portal
//! or `bingux.toml` says something changed. Nothing polls: the listeners sleep in the kernel, and the one reader thread sleeps
//! on a channel.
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
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use bingux_ui::embed::{Appearance, AppearanceWatch, watch_session_appearance};

use crate::shell::Waker;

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
    static RUNNING: RefCell<Option<Follow>> = const { RefCell::new(None) };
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

/// Follows the desktop's appearance for the plugin thread, which must call this: the contents on it take what is read. The
/// first read is made at once, so a surface made with the shell's defaults takes the person's settings as soon as they are
/// read. The follower lives as long as the thread; [`crate::start`] calls this.
pub fn start(waker: Waker) {
    let follow = start_with(waker, Source::session());
    RUNNING.with(|running| *running.borrow_mut() = Some(follow));
}

/// Ends the plugin thread's follower: its listeners and its reader thread go with it.
pub fn stop() {
    RUNNING.with(|running| running.borrow_mut().take());
    MAILBOX.with(|slot| slot.borrow_mut().take());
}

/// [`start`] over `source`.
pub fn start_with(waker: Waker, source: Source) -> Follow {
    let mailbox = Arc::new(Mailbox::default());
    MAILBOX.with(|slot| *slot.borrow_mut() = Some(Arc::clone(&mailbox)));
    let (asks, heard) = channel();
    let Source { read, listen } = source;
    let spawned = std::thread::Builder::new()
        .name("bingux-follow".into())
        .spawn(move || read_when_asked(&heard, &read, &mailbox, &waker));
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

/// The reader's loop: one read per burst of asks, until the follower is dropped.
fn read_when_asked(
    heard: &Receiver<()>,
    read: &dyn Fn() -> Appearance,
    mailbox: &Mailbox,
    waker: &Waker,
) {
    while heard.recv().is_ok() {
        while heard.try_recv().is_ok() {}
        if mailbox.publish(read()) {
            waker.wake();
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
