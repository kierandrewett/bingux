//! A bingux-ui root on every output of an `ext-session-lock-v1` lock: the client path for a program that locks the screen.
//!
//! The compositor owns the lock (it covers the outputs, stops other input, refuses capture and stays locked if the client
//! dies). The client owns what is shown and how the person proves who they are. [`run`] takes the lock, makes one lock
//! surface per output, draws a root into each with the same renderer a Gnoblin plugin uses ([`EmbedRoot`](crate::embed::EmbedRoot)), and hands the
//! app what it needs:
//!
//! - a root for each output, made by [`LockApp::root`], redrawn at the output's scale and size as they change, and for an
//!   output that appears while the lock is held;
//! - the keyboard, first to the app ([`LockApp::key`], which may keep a key, as a password field does) and then to the root
//!   that has the keyboard focus; the pointer to the root it is over, with the cursor the root asks for;
//! - messages from other threads ([`Poster`]) and timers ([`Control::after`]), so a conversation that runs on a thread of its
//!   own can report;
//! - the unlock, [`Control::unlock`]: `unlock_and_destroy` and then a `wl_display.sync`, whose answer ends the lock
//!   ([`LockApp::unlock_confirmed`]) or says it could not be proved ([`LockApp::sync_failed`]).
//!
//! The scale is the compositor's preferred fractional scale for the surface when it offers `wp_fractional_scale_v1` and
//! `wp_viewporter` (the buffer is then made for that scale and the viewport maps it to the surface's logical size), and the
//! output's integer scale otherwise. A client that exits while the lock is held leaves the session locked: nothing here
//! unlocks except [`Control::unlock`].

use std::marker::PhantomData;

use freya::prelude::Element;
use sctk::delegate_session_lock;
use sctk::reexports::client::globals::GlobalList;
use sctk::reexports::client::protocol::{wl_callback, wl_output, wl_surface};
use sctk::reexports::client::{Connection, Dispatch, QueueHandle};
use sctk::session_lock::{
    SessionLock, SessionLockHandler, SessionLockState, SessionLockSurface,
    SessionLockSurfaceConfigure,
};

use crate::embed::{Appearance, KeyEvent};
pub use crate::output_client::look::LookSource;
pub use crate::output_client::{Control, Error, Output, Poster};
use crate::output_client::{Core, Role, run_role};

/// The program behind a lock: what it shows and how it reacts.
pub trait LockApp: Sized + 'static {
    /// What other threads and timers send to [`LockApp::message`].
    type Message: Send + 'static;

    /// The tree of one output's lock surface, called when the surface is first configured. It runs on every render of the
    /// root, like a component.
    fn root(&mut self, output: &Output, poster: &Poster<Self::Message>)
    -> Box<dyn Fn() -> Element>;

    /// The program started and has asked for the lock: read what the screen shows, and start what needs a thread.
    fn start(&mut self, control: &mut Control<Self::Message>);

    /// The compositor covers every output. From now on a credential may be accepted.
    fn locked(&mut self, control: &mut Control<Self::Message>);

    /// The compositor refused the lock or ended it. The program should end.
    fn finished(&mut self, control: &mut Control<Self::Message>);

    /// A key went down or up. Returns whether the app kept it: a kept key reaches no root, and neither does its release.
    fn key(&mut self, key: &KeyEvent<'_>, control: &mut Control<Self::Message>) -> bool;

    /// The keyboard moved to the lock surface of `output`, or to none.
    fn keyboard_focus(&mut self, output: Option<&str>, control: &mut Control<Self::Message>);

    /// A message arrived from a [`Poster`] or a timer.
    fn message(&mut self, message: Self::Message, control: &mut Control<Self::Message>);

    /// The compositor processed the unlock the app asked for.
    fn unlock_confirmed(&mut self, control: &mut Control<Self::Message>);

    /// The `wl_display.sync` after the unlock failed: the program cannot tell that the compositor processed it.
    fn sync_failed(&mut self, control: &mut Control<Self::Message>);
}

/// What the lock path keeps besides the surfaces.
pub(crate) struct LockState {
    lock_state: SessionLockState,
    lock: Option<SessionLock>,
}

/// The lock path's [`Role`]: every surface is a lock surface of one `ext-session-lock-v1` lock.
pub(crate) struct LockRole<A>(PhantomData<A>);

impl<A: LockApp> Role for LockRole<A> {
    type App = A;
    type Message = A::Message;
    type Surface = SessionLockSurface;
    type State = LockState;
    type Config = ();

    fn bind(
        globals: &GlobalList,
        qh: &QueueHandle<Core<Self>>,
        (): (),
    ) -> Result<LockState, Error> {
        Ok(LockState {
            lock_state: SessionLockState::new(globals, qh),
            lock: None,
        })
    }

    fn begin(core: &mut Core<Self>, qh: &QueueHandle<Core<Self>>) -> Result<(), Error> {
        let lock =
            core.role.lock_state.lock(qh).map_err(|_| {
                Error::new("the compositor does not offer the session lock protocol")
            })?;
        core.role.lock = Some(lock);
        Ok(())
    }

    fn create(
        state: &mut LockState,
        surface: wl_surface::WlSurface,
        output: &wl_output::WlOutput,
        qh: &QueueHandle<Core<Self>>,
    ) -> Option<SessionLockSurface> {
        let lock = state.lock.as_ref()?;
        Some(lock.create_lock_surface(surface, output, qh))
    }

    fn wl_surface(surface: &SessionLockSurface) -> &wl_surface::WlSurface {
        surface.wl_surface()
    }

    fn arrange(_: &mut LockState, _: &[&SessionLockSurface]) {}

    fn outputs_changed(_: &mut A, _: &[String], _: &mut Control<A::Message>) {}

    /// `unlock_and_destroy`, then a sync on a queue of its own whose answer proves the request was processed.
    fn unlock(core: &mut Core<Self>) {
        let Some(lock) = core.role.lock.take() else {
            return;
        };
        lock.unlock();
        let mut sync = Sync { done: false };
        let mut queue = core.conn.new_event_queue::<Sync>();
        let qh = queue.handle();
        let _callback = core.conn.display().sync(&qh, ());
        let proved = queue.roundtrip(&mut sync).is_ok() && sync.done;
        let mut control = core.control();
        if proved {
            core.app.unlock_confirmed(&mut control);
        } else {
            core.app.sync_failed(&mut control);
        }
        core.settle(control);
    }

    fn root(app: &mut A, output: &Output, poster: &Poster<A::Message>) -> Box<dyn Fn() -> Element> {
        app.root(output, poster)
    }

    fn start(app: &mut A, control: &mut Control<A::Message>) {
        app.start(control);
    }

    fn key(app: &mut A, key: &KeyEvent<'_>, control: &mut Control<A::Message>) -> bool {
        app.key(key, control)
    }

    fn keyboard_focus(app: &mut A, output: Option<&str>, control: &mut Control<A::Message>) {
        app.keyboard_focus(output, control);
    }

    fn message(app: &mut A, message: A::Message, control: &mut Control<A::Message>) {
        app.message(message, control);
    }
}

/// The sync that proves the compositor processed the unlock.
struct Sync {
    done: bool,
}

impl Dispatch<wl_callback::WlCallback, ()> for Sync {
    fn event(
        state: &mut Self,
        _: &wl_callback::WlCallback,
        _: wl_callback::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        state.done = true;
    }
}

/// Takes the lock, covers every output and runs `app` until it quits.
///
/// # Errors
///
/// The Wayland connection, the registry or the lock protocol could not be used.
pub fn run<A: LockApp>(app: A, appearance: Appearance) -> Result<(), Error> {
    run_with(app, appearance, None)
}

/// [`run`], writing the pixels of every buffer a lock surface attaches into `frames` (a directory) when it is given.
///
/// This is the observation channel of the session tests: the compositor refuses every capture while the session is locked, so
/// no screenshot of the lock screen exists. A file `OUTPUT-SEQUENCE.ppm` is written for each commit of an output's surface and
/// the file of the commit before is removed, so the newest frame of an output is the highest sequence number in its name. The
/// program people run never calls this with a directory: `bingux-lock` reads one from the environment only in a build with
/// `test-pam-dir`.
///
/// # Errors
///
/// As [`run`].
pub fn run_with<A: LockApp>(
    app: A,
    appearance: Appearance,
    frames: Option<std::path::PathBuf>,
) -> Result<(), Error> {
    run_role::<LockRole<A>>(app, appearance, (), None, frames)
}

/// [`run_with`] for a screen that follows the desktop's look: the colour scheme and the accent `look` reads, once the lock is held
/// and again whenever they change, even while the screen is up. `appearance` is what the first frames are made with, and what the
/// rest of the look (reduced motion, the corner) is kept from.
///
/// # Errors
///
/// As [`run`].
pub fn run_following<A: LockApp>(
    app: A,
    appearance: Appearance,
    look: LookSource,
    frames: Option<std::path::PathBuf>,
) -> Result<(), Error> {
    run_role::<LockRole<A>>(app, appearance, (), Some(look), frames)
}

impl<A: LockApp> SessionLockHandler for Core<LockRole<A>> {
    fn locked(&mut self, _: &Connection, _: &QueueHandle<Self>, _: SessionLock) {
        let mut control = self.control();
        self.app.locked(&mut control);
        self.settle(control);
        self.draw_all();
    }

    fn finished(&mut self, _: &Connection, _: &QueueHandle<Self>, _: SessionLock) {
        let mut control = self.control();
        self.app.finished(&mut control);
        self.settle(control);
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: SessionLockSurface,
        configure: SessionLockSurfaceConfigure,
        _: u32,
    ) {
        let Some(index) = self.face_of(surface.wl_surface()) else {
            return;
        };
        self.configured(index, configure.new_size);
    }
}

delegate_session_lock!(@<A: LockApp> Core<LockRole<A>>);
