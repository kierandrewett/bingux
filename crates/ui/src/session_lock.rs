//! A bingux-ui root on every output of an `ext-session-lock-v1` lock: the client path for a program that locks the screen.
//!
//! The compositor owns the lock (it covers the outputs, stops other input, refuses capture and stays locked if the client
//! dies). The client owns what is shown and how the person proves who they are. [`run`] takes the lock, makes one lock
//! surface per output, draws a root into each with the same renderer a Gnoblin plugin uses ([`EmbedRoot`]), and hands the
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

use std::collections::HashSet;
use std::time::{Duration, Instant};

use freya::prelude::Element;
use sctk::compositor::{CompositorHandler, CompositorState};
use sctk::output::{OutputHandler, OutputState};
use sctk::reexports::calloop::channel::{self, Channel, Sender};
use sctk::reexports::calloop::ping::{self, Ping};
use sctk::reexports::calloop::timer::{TimeoutAction, Timer};
use sctk::reexports::calloop::{EventLoop, LoopHandle};
use sctk::reexports::calloop_wayland_source::WaylandSource;
use sctk::reexports::client::globals::registry_queue_init;
use sctk::reexports::client::protocol::{
    wl_callback, wl_keyboard, wl_output, wl_pointer, wl_seat, wl_shm, wl_surface,
};
use sctk::reexports::client::{Connection, Dispatch, QueueHandle, delegate_noop};
use sctk::reexports::protocols::wp::fractional_scale::v1::client::wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1;
use sctk::reexports::protocols::wp::fractional_scale::v1::client::wp_fractional_scale_v1::{
    self, WpFractionalScaleV1,
};
use sctk::reexports::protocols::wp::viewporter::client::wp_viewport::WpViewport;
use sctk::reexports::protocols::wp::viewporter::client::wp_viewporter::WpViewporter;
use sctk::registry::{ProvidesRegistryState, RegistryState};
use sctk::seat::keyboard::{
    KeyEvent as WlKeyEvent, KeyboardHandler, Keysym, Modifiers as WlModifiers, RawModifiers,
};
use sctk::seat::pointer::{
    CursorIcon, PointerEvent, PointerEventKind, PointerHandler, ThemeSpec, ThemedPointer,
};
use sctk::seat::{Capability, SeatHandler, SeatState};
use sctk::session_lock::{
    SessionLock, SessionLockHandler, SessionLockState, SessionLockSurface,
    SessionLockSurfaceConfigure,
};
use sctk::shm::slot::SlotPool;
use sctk::shm::{Shm, ShmHandler};
use sctk::{
    delegate_compositor, delegate_keyboard, delegate_output, delegate_pointer, delegate_registry,
    delegate_seat, delegate_session_lock, delegate_shm, registry_handlers,
};

use crate::embed::{Appearance, EmbedRoot, KeyEvent, Modifiers, PointerButton};

mod look;

pub use look::LookSource;

/// An output the lock covers.
#[derive(Clone, Debug, PartialEq)]
pub struct Output {
    /// The connector name (`HDMI-A-1`), or empty when the compositor names none.
    pub name: String,
    /// The surface's size in logical pixels, as the compositor configured it; `(0, 0)` until it did.
    pub size: (u32, u32),
    /// The scale of the output: the compositor's preferred fractional scale (`wp_fractional_scale_v1`) when it offers one, the
    /// integer scale of `wl_output` when it does not.
    pub scale: f64,
}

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

/// What the app asks of the client path, collected while it handles an event.
pub struct Control<M> {
    unlock: bool,
    quit: bool,
    timers: Vec<(Duration, M)>,
    poster: Poster<M>,
}

impl<M> Control<M> {
    /// Hands the session back: `unlock_and_destroy`, then the sync.
    pub fn unlock(&mut self) {
        self.unlock = true;
    }

    /// Ends the program's loop.
    pub fn quit(&mut self) {
        self.quit = true;
    }

    /// Sends `message` to the app after `delay`.
    pub fn after(&mut self, delay: Duration, message: M) {
        self.timers.push((delay, message));
    }

    /// A handle other threads post messages through.
    pub fn poster(&self) -> Poster<M> {
        self.poster.clone()
    }
}

/// Posts messages to the app from any thread; the loop wakes for each.
pub struct Poster<M>(Sender<M>);

impl<M> Clone for Poster<M> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<M> Poster<M> {
    /// Sends `message`. Fails only when the loop has ended.
    pub fn post(&self, message: M) -> bool {
        self.0.send(message).is_ok()
    }
}

/// Why the lock program could not run.
#[derive(Debug)]
pub struct Error(String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

fn fail(step: &str, error: impl std::fmt::Display) -> Error {
    Error(format!("{step}: {error}"))
}

/// What one lock surface keeps.
struct Face {
    lock_surface: SessionLockSurface,
    output: wl_output::WlOutput,
    name: String,
    size: (u32, u32),
    /// The scale the root is drawn at: [`Face::fractional`] when the compositor named one, the output's integer scale otherwise.
    scale: f64,
    /// The output's integer scale, the one in use until the compositor names a fractional scale.
    integer_scale: i32,
    /// The compositor named a preferred fractional scale: the buffer is attached at scale 1 and the viewport maps it to the
    /// surface's logical size.
    fractional: bool,
    /// Kept so the compositor goes on sending the scale; it is read by the event handler, never here.
    _fractional_scale: Option<WpFractionalScaleV1>,
    viewport: Option<WpViewport>,
    root: Option<EmbedRoot>,
    pool: Option<SlotPool>,
    /// What the root drew last, premultiplied RGBA.
    pixels: Vec<u8>,
    /// The next frame carries the whole picture.
    first: bool,
}

impl Face {
    fn surface(&self) -> &wl_surface::WlSurface {
        self.lock_surface.wl_surface()
    }
}

/// The state the Wayland handlers act on.
struct Core<A: LockApp> {
    app: A,
    appearance: Appearance,
    conn: Connection,
    loop_handle: LoopHandle<'static, Core<A>>,
    registry_state: RegistryState,
    output_state: OutputState,
    compositor: CompositorState,
    shm: Shm,
    seat_state: SeatState,
    lock_state: SessionLockState,
    fractional_manager: Option<WpFractionalScaleManagerV1>,
    viewporter: Option<WpViewporter>,
    lock: Option<SessionLock>,
    faces: Vec<Face>,
    poster: Poster<A::Message>,
    wake: Ping,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    pointer: Option<ThemedPointer>,
    keyboard_face: Option<usize>,
    pointer_face: Option<usize>,
    modifiers: Modifiers,
    /// The raw codes of keys the app kept, so their releases are not sent to a root.
    kept: HashSet<u32>,
    exit: bool,
    /// Set in a test run only: where the pixels of each attached buffer are written.
    frames: Option<FrameDump>,
    /// What reads the desktop's scheme and accent while the lock is up, when the program follows them ([`run_following`]).
    _look: Option<look::Follower>,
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

/// `xkeysym`'s name for the key, as bingux-ui's key map spells it (`Return`, `BackSpace`, `a`).
fn keysym_name(keysym: Keysym) -> String {
    keysym
        .name()
        .map(|name| name.strip_prefix("XK_").unwrap_or(name).to_owned())
        .unwrap_or_default()
}

/// Where the frames of a test run go (see [`run_with`]).
struct FrameDump {
    dir: std::path::PathBuf,
    sequence: u64,
    /// The file written last for each output, removed when the next one is in place.
    last: std::collections::HashMap<String, std::path::PathBuf>,
}

impl FrameDump {
    fn new(dir: std::path::PathBuf) -> Self {
        let _ = std::fs::create_dir_all(&dir);
        Self {
            dir,
            sequence: 0,
            last: std::collections::HashMap::new(),
        }
    }

    /// Writes `canvas`, the shm buffer's little-endian ARGB bytes (B, G, R, A), as a binary PPM named for the output and the
    /// next sequence number, through a temporary name so that a reader never sees half a file.
    fn write(&mut self, output: &str, (width, height): (u32, u32), canvas: &[u8]) {
        use std::io::Write;
        self.sequence += 1;
        let name = format!("{output}-{:08}.ppm", self.sequence);
        let path = self.dir.join(&name);
        let part = self.dir.join(format!(".{name}"));
        let mut bytes = format!("P6\n{width} {height}\n255\n").into_bytes();
        bytes.reserve(canvas.len() / 4 * 3);
        for pixel in canvas.chunks_exact(4) {
            bytes.extend_from_slice(&[pixel[2], pixel[1], pixel[0]]);
        }
        let written = std::fs::File::create(&part)
            .and_then(|mut file| file.write_all(&bytes))
            .and_then(|()| std::fs::rename(&part, &path));
        if written.is_ok() {
            if let Some(old) = self.last.insert(output.to_owned(), path) {
                let _ = std::fs::remove_file(old);
            }
        }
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
    run_looking(app, appearance, None, frames)
}

/// [`run_with`] for a screen that follows the desktop's look: the colour scheme and the accent `look` reads, once the lock is
/// held and again whenever they change, even while the screen is up. `appearance` is what the first frames are made with, and
/// what the rest of the look (reduced motion, the corner) is kept from.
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
    run_looking(app, appearance, Some(look), frames)
}

fn run_looking<A: LockApp>(
    app: A,
    appearance: Appearance,
    look: Option<LookSource>,
    frames: Option<std::path::PathBuf>,
) -> Result<(), Error> {
    let frames = frames.map(FrameDump::new);
    let conn =
        Connection::connect_to_env().map_err(|error| fail("the Wayland connection", error))?;
    let (globals, mut queue) =
        registry_queue_init(&conn).map_err(|error| fail("the registry", error))?;
    let qh = queue.handle();
    let mut event_loop: EventLoop<Core<A>> =
        EventLoop::try_new().map_err(|error| fail("the event loop", error))?;
    let handle = event_loop.handle();

    let (sender, receiver): (Sender<A::Message>, Channel<A::Message>) = channel::channel();
    let (wake, wake_source) = ping::make_ping().map_err(|error| fail("the wake-up", error))?;
    let mut core = Core {
        app,
        appearance,
        conn: conn.clone(),
        loop_handle: handle.clone(),
        registry_state: RegistryState::new(&globals),
        output_state: OutputState::new(&globals, &qh),
        compositor: CompositorState::bind(&globals, &qh)
            .map_err(|error| fail("wl_compositor", error))?,
        shm: Shm::bind(&globals, &qh).map_err(|error| fail("wl_shm", error))?,
        seat_state: SeatState::new(&globals, &qh),
        lock_state: SessionLockState::new(&globals, &qh),
        fractional_manager: globals.bind(&qh, 1..=1, ()).ok(),
        viewporter: globals.bind(&qh, 1..=1, ()).ok(),
        lock: None,
        faces: Vec::new(),
        poster: Poster(sender),
        wake,
        keyboard: None,
        pointer: None,
        keyboard_face: None,
        pointer_face: None,
        modifiers: Modifiers::default(),
        kept: HashSet::new(),
        exit: false,
        frames,
        _look: None,
    };

    // The outputs must be known before the lock surfaces are made, so a first round trip collects them.
    queue
        .roundtrip(&mut core)
        .map_err(|error| fail("the first round trip", error))?;
    queue
        .roundtrip(&mut core)
        .map_err(|error| fail("the second round trip", error))?;
    let lock = core
        .lock_state
        .lock(&qh)
        .map_err(|_| Error("the compositor does not offer ext-session-lock-v1".to_owned()))?;
    core.lock = Some(lock);
    for output in core.output_state.outputs().collect::<Vec<_>>() {
        core.add_face(&qh, output);
    }

    WaylandSource::new(conn, queue)
        .insert(handle.clone())
        .map_err(|error| fail("the Wayland source", error))?;
    handle
        .insert_source(receiver, |event, _, core| {
            if let channel::Event::Msg(message) = event {
                core.deliver(message);
            }
        })
        .map_err(|error| fail("the message source", error))?;
    handle
        .insert_source(wake_source, |(), _, core| core.draw_all())
        .map_err(|error| fail("the wake source", error))?;

    // The desktop's look is read once the lock is held, so that taking the lock waits for nothing: the first frames are made with
    // `appearance`, and a root takes the person's scheme and accent as soon as they are read.
    if let Some(look) = look {
        let (looks, heard): (Sender<Appearance>, Channel<Appearance>) = channel::channel();
        handle
            .insert_source(heard, |event, _, core| {
                if let channel::Event::Msg(live) = event {
                    core.follow(&live);
                }
            })
            .map_err(|error| fail("the look source", error))?;
        core._look = Some(look::start(look, move |live| {
            let _ = looks.send(live);
        }));
    }

    let mut control = core.control();
    core.app.start(&mut control);
    core.settle(control);

    while !core.exit {
        let wait = core
            .next_frame()
            .map(|at| at.saturating_duration_since(Instant::now()));
        event_loop
            .dispatch(wait, &mut core)
            .map_err(|error| fail("the event loop", error))?;
        core.draw_all();
    }
    Ok(())
}

impl<A: LockApp> Core<A> {
    fn control(&self) -> Control<A::Message> {
        Control {
            unlock: false,
            quit: false,
            timers: Vec::new(),
            poster: self.poster.clone(),
        }
    }

    /// Carries out what the app asked for while it handled an event.
    fn settle(&mut self, control: Control<A::Message>) {
        for (delay, message) in control.timers {
            let mut message = Some(message);
            let _ =
                self.loop_handle
                    .insert_source(Timer::from_duration(delay), move |_, (), core| {
                        if let Some(message) = message.take() {
                            core.deliver(message);
                        }
                        TimeoutAction::Drop
                    });
        }
        if control.unlock {
            self.unlock();
        }
        if control.quit {
            self.exit = true;
        }
    }

    /// Gives every root the scheme and the accent the desktop has now, and roots made later too.
    fn follow(&mut self, live: &Appearance) {
        if !look::take_followed(&mut self.appearance, live) {
            return;
        }
        for face in &mut self.faces {
            if let Some(root) = face.root.as_mut() {
                root.set_appearance(self.appearance.clone());
            }
        }
        self.draw_all();
    }

    fn deliver(&mut self, message: A::Message) {
        let mut control = self.control();
        self.app.message(message, &mut control);
        self.settle(control);
        self.draw_all();
    }

    /// `unlock_and_destroy`, then a sync on a queue of its own whose answer proves the request was processed.
    fn unlock(&mut self) {
        let Some(lock) = self.lock.take() else {
            return;
        };
        lock.unlock();
        let mut sync = Sync { done: false };
        let mut queue = self.conn.new_event_queue::<Sync>();
        let qh = queue.handle();
        let _callback = self.conn.display().sync(&qh, ());
        let proved = queue.roundtrip(&mut sync).is_ok() && sync.done;
        let mut control = self.control();
        if proved {
            self.app.unlock_confirmed(&mut control);
        } else {
            self.app.sync_failed(&mut control);
        }
        self.settle(control);
    }

    fn face_of(&self, surface: &wl_surface::WlSurface) -> Option<usize> {
        self.faces.iter().position(|face| face.surface() == surface)
    }

    fn add_face(&mut self, qh: &QueueHandle<Self>, output: wl_output::WlOutput) {
        let Some(lock) = &self.lock else {
            return;
        };
        if self.faces.iter().any(|face| face.output == output) {
            return;
        }
        let info = self.output_state.info(&output);
        let name = info
            .as_ref()
            .and_then(|info| info.name.clone())
            .unwrap_or_default();
        let integer_scale = info.as_ref().map_or(1, |info| info.scale_factor).max(1);
        let surface = self.compositor.create_surface(qh);
        // The compositor names a fractional scale through `wp_fractional_scale_v1`, and the viewport maps the buffer made for
        // it back to the surface's logical size. Without both the output's integer scale is used.
        let (fractional_scale, viewport) = match (&self.fractional_manager, &self.viewporter) {
            (Some(manager), Some(viewporter)) => (
                Some(manager.get_fractional_scale(&surface, qh, surface.clone())),
                Some(viewporter.get_viewport(&surface, qh, ())),
            ),
            _ => (None, None),
        };
        let lock_surface = lock.create_lock_surface(surface, &output, qh);
        self.faces.push(Face {
            lock_surface,
            output,
            name,
            size: (0, 0),
            scale: f64::from(integer_scale),
            integer_scale,
            fractional: false,
            _fractional_scale: fractional_scale,
            viewport,
            root: None,
            pool: None,
            pixels: Vec::new(),
            first: true,
        });
    }

    /// Makes or resizes the root of face `index` for its size and scale.
    fn prepare(&mut self, index: usize) {
        let face = &self.faces[index];
        let (width, height) = (face.size.0 as f32, face.size.1 as f32);
        if face.size.0 == 0 || face.size.1 == 0 {
            return;
        }
        let scale = face.scale;
        if self.faces[index].root.is_none() {
            let output = Output {
                name: self.faces[index].name.clone(),
                size: self.faces[index].size,
                scale: self.faces[index].scale,
            };
            let build = self.app.root(&output, &self.poster);
            let mut root = EmbedRoot::new(
                move || build(),
                (width, height),
                scale,
                self.appearance.clone(),
            );
            let wake = self.wake.clone();
            root.set_waker(move || wake.ping());
            if self.keyboard_face == Some(index) {
                root.focus_in();
            }
            root.settle(Duration::from_millis(150));
            self.faces[index].root = Some(root);
        } else if let Some(root) = self.faces[index].root.as_mut() {
            root.resize((width, height));
            root.set_scale(scale);
        }
        let face = &mut self.faces[index];
        if let Some(root) = face.root.as_mut() {
            face.pixels = vec![0; root.pixel_buffer_len()];
            root.invalidate();
        }
        face.first = true;
    }

    /// Ticks every root and sends the frames that changed.
    fn draw_all(&mut self) {
        let now = Instant::now();
        let qh_less: Vec<usize> = (0..self.faces.len()).collect();
        for index in qh_less {
            self.draw(index, now);
        }
        self.update_cursor();
    }

    fn draw(&mut self, index: usize, now: Instant) {
        let shm = &self.shm;
        let face = &mut self.faces[index];
        let Some(root) = face.root.as_mut() else {
            return;
        };
        root.tick(now);
        let damage = root.render(&mut face.pixels);
        if damage.is_empty() && !face.first {
            return;
        }
        let (width, height) = root.pixel_size();
        let stride = width as usize * 4;
        let needed = stride * height as usize * 2;
        let pool = match face.pool.as_mut() {
            Some(pool) => pool,
            None => match SlotPool::new(needed, shm) {
                Ok(pool) => face.pool.insert(pool),
                Err(_) => return,
            },
        };
        let Ok((buffer, canvas)) = pool.create_buffer(
            width as i32,
            height as i32,
            stride as i32,
            wl_shm::Format::Argb8888,
        ) else {
            return;
        };
        // Premultiplied RGBA to the shm's little-endian ARGB, which is the bytes B, G, R, A.
        for (to, from) in canvas.chunks_exact_mut(4).zip(face.pixels.chunks_exact(4)) {
            to[0] = from[2];
            to[1] = from[1];
            to[2] = from[0];
            to[3] = from[3];
        }
        let surface = face.lock_surface.wl_surface();
        match (face.fractional, face.viewport.as_ref()) {
            (true, Some(viewport)) => {
                surface.set_buffer_scale(1);
                viewport.set_destination(face.size.0 as i32, face.size.1 as i32);
            }
            _ => surface.set_buffer_scale(face.scale as i32),
        }
        if buffer.attach_to(surface).is_ok() {
            if let Some(frames) = self.frames.as_mut() {
                frames.write(&face.name, (width, height), canvas);
            }
            surface.damage_buffer(0, 0, width as i32, height as i32);
            surface.commit();
            face.first = false;
        }
    }

    /// When a root next wants a turn.
    fn next_frame(&self) -> Option<Instant> {
        self.faces
            .iter()
            .filter_map(|face| face.root.as_ref().and_then(EmbedRoot::next_frame_due))
            .min()
    }

    /// Shows the cursor the root under the pointer asks for.
    fn update_cursor(&mut self) {
        let (Some(index), Some(pointer)) = (self.pointer_face, self.pointer.as_ref()) else {
            return;
        };
        let Some(root) = self.faces.get(index).and_then(|face| face.root.as_ref()) else {
            return;
        };
        let wanted = root.cursor();
        let shape = match wanted.name {
            "pointer" => CursorIcon::Pointer,
            "text" => CursorIcon::Text,
            _ => CursorIcon::Default,
        };
        if wanted.visible {
            let _ = pointer.set_cursor(&self.conn, shape);
        } else {
            let _ = pointer.hide_cursor();
        }
    }

    fn key(&mut self, event: &WlKeyEvent, down: bool) {
        let name = keysym_name(event.keysym);
        let text = event.utf8.clone().unwrap_or_default();
        let key = if down {
            KeyEvent::down(&name, &text)
        } else {
            KeyEvent::up(&name)
        }
        .with_modifiers(self.modifiers);
        let mut control = self.control();
        let kept = if down {
            let kept = self.app.key(&key, &mut control);
            if kept {
                self.kept.insert(event.raw_code);
            }
            kept
        } else {
            // A release of a key the app kept goes to the app too, so it can stop a repeat of its own.
            let was_kept = self.kept.remove(&event.raw_code);
            let _ = self.app.key(&key, &mut control);
            was_kept
        };
        if !kept
            && let Some(root) = self
                .keyboard_face
                .and_then(|index| self.faces.get_mut(index))
                .and_then(|face| face.root.as_mut())
        {
            root.key(&key);
        }
        self.settle(control);
        self.draw_all();
    }
}

impl<A: LockApp> CompositorHandler for Core<A> {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        factor: i32,
    ) {
        if let Some(index) = self.face_of(surface) {
            self.faces[index].integer_scale = factor.max(1);
            if !self.faces[index].fractional {
                self.faces[index].scale = f64::from(factor.max(1));
            }
            self.prepare(index);
            self.draw_all();
        }
    }

    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: wl_output::Transform,
    ) {
    }

    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {}

    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }

    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
}

impl<A: LockApp> OutputHandler for Core<A> {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }

    fn new_output(&mut self, _: &Connection, qh: &QueueHandle<Self>, output: wl_output::WlOutput) {
        self.add_face(qh, output);
    }

    fn update_output(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        let Some(info) = self.output_state.info(&output) else {
            return;
        };
        if let Some(index) = self.faces.iter().position(|face| face.output == output) {
            self.faces[index].name = info.name.clone().unwrap_or_default();
            let integer = info.scale_factor.max(1);
            if self.faces[index].integer_scale != integer {
                self.faces[index].integer_scale = integer;
                if self.faces[index].fractional {
                    return;
                }
                self.faces[index].scale = f64::from(integer);
                self.prepare(index);
            }
        }
    }

    fn output_destroyed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        self.faces.retain(|face| face.output != output);
        self.keyboard_face = None;
        self.pointer_face = None;
    }
}

impl<A: LockApp> SessionLockHandler for Core<A> {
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
        self.faces[index].size = configure.new_size;
        self.prepare(index);
        self.draw(index, Instant::now());
    }
}

impl<A: LockApp> ShmHandler for Core<A> {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl<A: LockApp> SeatHandler for Core<A> {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }

    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}

    fn new_capability(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        match capability {
            Capability::Keyboard if self.keyboard.is_none() => {
                let keyboard = self.seat_state.get_keyboard_with_repeat(
                    qh,
                    &seat,
                    None,
                    self.loop_handle.clone(),
                    Box::new(|core: &mut Core<A>, _, event: WlKeyEvent| core.key(&event, true)),
                );
                self.keyboard = keyboard.ok();
            }
            Capability::Pointer if self.pointer.is_none() => {
                let surface = self.compositor.create_surface(qh);
                self.pointer = self
                    .seat_state
                    .get_pointer_with_theme(
                        qh,
                        &seat,
                        self.shm.wl_shm(),
                        surface,
                        ThemeSpec::System,
                    )
                    .ok();
            }
            _ => {}
        }
    }

    fn remove_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: wl_seat::WlSeat,
        capability: Capability,
    ) {
        match capability {
            Capability::Keyboard => {
                self.keyboard = None;
                self.keyboard_face = None;
            }
            Capability::Pointer => {
                self.pointer = None;
                self.pointer_face = None;
            }
            _ => {}
        }
    }

    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl<A: LockApp> KeyboardHandler for Core<A> {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        surface: &wl_surface::WlSurface,
        _: u32,
        _: &[u32],
        _: &[Keysym],
    ) {
        let Some(index) = self.face_of(surface) else {
            return;
        };
        self.keyboard_face = Some(index);
        if let Some(root) = self.faces[index].root.as_mut() {
            root.focus_in();
        }
        let name = self.faces[index].name.clone();
        let mut control = self.control();
        self.app.keyboard_focus(Some(&name), &mut control);
        self.settle(control);
        self.draw_all();
    }

    fn leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        surface: &wl_surface::WlSurface,
        _: u32,
    ) {
        let Some(index) = self.face_of(surface) else {
            return;
        };
        if let Some(root) = self.faces[index].root.as_mut() {
            root.focus_out();
        }
        if self.keyboard_face == Some(index) {
            self.keyboard_face = None;
            let mut control = self.control();
            self.app.keyboard_focus(None, &mut control);
            self.settle(control);
        }
        self.kept.clear();
        self.draw_all();
    }

    fn press_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: WlKeyEvent,
    ) {
        self.key(&event, true);
    }

    fn repeat_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: WlKeyEvent,
    ) {
        self.key(&event, true);
    }

    fn release_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: WlKeyEvent,
    ) {
        self.key(&event, false);
    }

    fn update_modifiers(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        modifiers: WlModifiers,
        _: RawModifiers,
        _: u32,
    ) {
        self.modifiers = Modifiers {
            shift: modifiers.shift,
            ctrl: modifiers.ctrl,
            alt: modifiers.alt,
            logo: modifiers.logo,
        };
    }
}

/// `BTN_LEFT`.
const BTN_LEFT: u32 = 0x110;

impl<A: LockApp> PointerHandler for Core<A> {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        for event in events {
            let Some(index) = self.face_of(&event.surface) else {
                continue;
            };
            let (x, y) = (event.position.0 as f32, event.position.1 as f32);
            let Some(root) = self.faces[index].root.as_mut() else {
                continue;
            };
            match event.kind {
                PointerEventKind::Enter { .. } => {
                    self.pointer_face = Some(index);
                    root.pointer_move(x, y);
                }
                PointerEventKind::Leave { .. } => {
                    root.leave();
                    if self.pointer_face == Some(index) {
                        self.pointer_face = None;
                    }
                }
                PointerEventKind::Motion { .. } => root.pointer_move(x, y),
                PointerEventKind::Press { button, .. } if button == BTN_LEFT => {
                    root.pointer_down(x, y, PointerButton::Left)
                }
                PointerEventKind::Release { button, .. } if button == BTN_LEFT => {
                    root.pointer_up(x, y, PointerButton::Left)
                }
                _ => {}
            }
        }
        self.draw_all();
    }
}

impl<A: LockApp> ProvidesRegistryState for Core<A> {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }

    registry_handlers![OutputState, SeatState];
}

delegate_compositor!(@<A: LockApp> Core<A>);
delegate_output!(@<A: LockApp> Core<A>);
delegate_shm!(@<A: LockApp> Core<A>);
delegate_seat!(@<A: LockApp> Core<A>);
delegate_keyboard!(@<A: LockApp> Core<A>);
delegate_pointer!(@<A: LockApp> Core<A>);
delegate_session_lock!(@<A: LockApp> Core<A>);
delegate_registry!(@<A: LockApp> Core<A>);
delegate_noop!(@<A: LockApp> Core<A>: ignore WpFractionalScaleManagerV1);
delegate_noop!(@<A: LockApp> Core<A>: ignore WpViewporter);
delegate_noop!(@<A: LockApp> Core<A>: ignore WpViewport);

impl<A: LockApp> Dispatch<WpFractionalScaleV1, wl_surface::WlSurface> for Core<A> {
    fn event(
        core: &mut Self,
        _: &WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        surface: &wl_surface::WlSurface,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        // The scale comes in 120ths: 150 is 1.25, 180 is 1.5.
        let wp_fractional_scale_v1::Event::PreferredScale { scale } = event else {
            return;
        };
        let Some(index) = core.face_of(surface) else {
            return;
        };
        let scale = f64::from(scale) / 120.0;
        if core.faces[index].fractional && core.faces[index].scale == scale {
            return;
        }
        core.faces[index].fractional = true;
        core.faces[index].scale = scale;
        core.prepare(index);
        core.draw_all();
    }
}
