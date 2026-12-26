//! What the clients that draw a bingux-ui root on every output share: [`session_lock`](crate::session_lock) (the lock screen) and
//! [`layer_surface`](crate::layer_surface) (a program on `zwlr_layer_shell_v1`, the login greeter).
//!
//! The two differ in one thing, the role the compositor gives each surface (a lock surface, a layer surface), and in the few
//! events of that role. Everything else is the same and lives here once: the root of each output, drawn with the renderer a
//! Gnoblin plugin uses ([`EmbedRoot`]) at the output's scale and size, the compositor's preferred fractional scale
//! (`wp_fractional_scale_v1` and `wp_viewporter`, the output's integer scale without them), the keyboard (first to the app,
//! which may keep a key, as a password field does, then to the root that has the keyboard focus), the pointer with the cursor
//! the root asks for, messages from other threads ([`Poster`]) and timers ([`Control::after`]), and the frames a test run
//! writes. A [`Role`] is the seam: the client path of one kind of surface implements it and nothing here knows which it is.

#[cfg_attr(not(feature = "session-lock"), allow(dead_code))]
pub(crate) mod look;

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
use sctk::reexports::client::globals::{GlobalList, registry_queue_init};
use sctk::reexports::client::protocol::{
    wl_keyboard, wl_output, wl_pointer, wl_seat, wl_shm, wl_surface,
};
use sctk::reexports::client::{Connection, Dispatch, EventQueue, QueueHandle, delegate_noop};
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
use sctk::shm::slot::SlotPool;
use sctk::shm::{Shm, ShmHandler};
use sctk::{
    delegate_compositor, delegate_keyboard, delegate_output, delegate_pointer, delegate_registry,
    delegate_seat, delegate_shm, registry_handlers,
};

use crate::embed::{Appearance, EmbedRoot, KeyEvent, Modifiers, PointerButton};

/// An output a client covers.
#[derive(Clone, Debug, PartialEq)]
pub struct Output {
    /// The connector name (`HDMI-A-1`); `output-N` (N is the `wl_output`'s id) when the compositor names none, so two outputs
    /// never share a name.
    pub name: String,
    /// The surface's size in logical pixels, as the compositor configured it; `(0, 0)` until it did.
    pub size: (u32, u32),
    /// The scale of the output: the compositor's preferred fractional scale (`wp_fractional_scale_v1`) when it offers one, the
    /// integer scale of `wl_output` when it does not.
    pub scale: f64,
}

/// What the app asks of the client path, collected while it handles an event.
pub struct Control<M> {
    #[cfg(feature = "session-lock")]
    pub(crate) unlock: bool,
    pub(crate) quit: bool,
    pub(crate) timers: Vec<(Duration, M)>,
    poster: Poster<M>,
}

impl<M> Control<M> {
    /// Hands the session back: `unlock_and_destroy`, then the sync. Only a lock has a session to hand back.
    #[cfg(feature = "session-lock")]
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

/// Why the program could not run.
#[derive(Debug)]
pub struct Error(String);

impl Error {
    pub(crate) fn new(text: impl Into<String>) -> Self {
        Self(text.into())
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

pub(crate) fn fail(step: &str, error: impl std::fmt::Display) -> Error {
    Error(format!("{step}: {error}"))
}

/// The surface a kind of client draws on, and what its app is asked.
pub(crate) trait Role: Sized + 'static {
    /// The program.
    type App: 'static;
    /// What other threads and timers send to the app.
    type Message: Send + 'static;
    /// The object that gives a `wl_surface` its role (a lock surface, a layer surface).
    type Surface;
    /// What the role keeps besides the surfaces (the lock, the layer shell).
    type State;
    /// What the program tells the role before it starts (the namespace of a layer surface).
    type Config;

    /// Binds what the role needs from the registry.
    fn bind(
        globals: &GlobalList,
        qh: &QueueHandle<Core<Self>>,
        config: Self::Config,
    ) -> Result<Self::State, Error>;
    /// Called once the outputs are known and before the first surface is made: takes the lock, for one.
    fn begin(core: &mut Core<Self>, qh: &QueueHandle<Core<Self>>) -> Result<(), Error>;
    /// Gives `surface` its role on `output`. `None` when it cannot be given now.
    fn create(
        state: &mut Self::State,
        surface: wl_surface::WlSurface,
        output: &wl_output::WlOutput,
        qh: &QueueHandle<Core<Self>>,
    ) -> Option<Self::Surface>;
    /// The `wl_surface` of a role object.
    fn wl_surface(surface: &Self::Surface) -> &wl_surface::WlSurface;
    /// The surfaces changed (one came or went), in the order the outputs came: a role arranges them (the first takes the keyboard).
    fn arrange(state: &mut Self::State, surfaces: &[&Self::Surface]);
    /// The same, for the app: the names of the outputs, in that order.
    fn outputs_changed(
        app: &mut Self::App,
        outputs: &[String],
        control: &mut Control<Self::Message>,
    );
    /// The app is asked to hand the session back and the role does it. A role with no session ignores it.
    #[cfg(feature = "session-lock")]
    fn unlock(core: &mut Core<Self>);
    /// The tree of one output's surface.
    fn root(
        app: &mut Self::App,
        output: &Output,
        poster: &Poster<Self::Message>,
    ) -> Box<dyn Fn() -> Element>;
    /// The program started: the surfaces are made and the loop is about to run.
    fn start(app: &mut Self::App, control: &mut Control<Self::Message>);
    /// A key went down or up; whether the app kept it.
    fn key(app: &mut Self::App, key: &KeyEvent<'_>, control: &mut Control<Self::Message>) -> bool;
    /// The keyboard moved to the surface of `output`, or to none.
    fn keyboard_focus(
        app: &mut Self::App,
        output: Option<&str>,
        control: &mut Control<Self::Message>,
    );
    /// A message arrived from a [`Poster`] or a timer.
    fn message(app: &mut Self::App, message: Self::Message, control: &mut Control<Self::Message>);
}

/// What one surface keeps.
pub(crate) struct Face<R: Role> {
    pub(crate) surface: R::Surface,
    pub(crate) output: wl_output::WlOutput,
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

impl<R: Role> Face<R> {
    pub(crate) fn wl_surface(&self) -> &wl_surface::WlSurface {
        R::wl_surface(&self.surface)
    }
}

/// The state the Wayland handlers act on.
pub(crate) struct Core<R: Role> {
    pub(crate) app: R::App,
    appearance: Appearance,
    pub(crate) conn: Connection,
    loop_handle: LoopHandle<'static, Core<R>>,
    registry_state: RegistryState,
    output_state: OutputState,
    compositor: CompositorState,
    shm: Shm,
    seat_state: SeatState,
    pub(crate) role: R::State,
    fractional_manager: Option<WpFractionalScaleManagerV1>,
    viewporter: Option<WpViewporter>,
    pub(crate) faces: Vec<Face<R>>,
    poster: Poster<R::Message>,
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
    /// What reads the desktop's scheme and accent while the program is up, when it follows them.
    _look: Option<look::Follower>,
}

/// `xkeysym`'s name for the key, as bingux-ui's key map spells it (`Return`, `BackSpace`, `a`).
fn keysym_name(keysym: Keysym) -> String {
    keysym
        .name()
        .map(|name| name.strip_prefix("XK_").unwrap_or(name).to_owned())
        .unwrap_or_default()
}

/// Where the frames of a test run go (see `session_lock::run_with`).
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

/// Connects, makes the surfaces and runs `app` until it quits.
pub(crate) fn run_role<R: Role>(
    app: R::App,
    appearance: Appearance,
    config: R::Config,
    look: Option<look::LookSource>,
    frames: Option<std::path::PathBuf>,
) -> Result<(), Error> {
    let frames = frames.map(FrameDump::new);
    let conn =
        Connection::connect_to_env().map_err(|error| fail("the Wayland connection", error))?;
    let (globals, mut queue): (GlobalList, EventQueue<Core<R>>) =
        registry_queue_init(&conn).map_err(|error| fail("the registry", error))?;
    let qh = queue.handle();
    let mut event_loop: EventLoop<Core<R>> =
        EventLoop::try_new().map_err(|error| fail("the event loop", error))?;
    let handle = event_loop.handle();

    let (sender, receiver): (Sender<R::Message>, Channel<R::Message>) = channel::channel();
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
        role: R::bind(&globals, &qh, config)?,
        fractional_manager: globals.bind(&qh, 1..=1, ()).ok(),
        viewporter: globals.bind(&qh, 1..=1, ()).ok(),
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

    // The outputs must be known before the surfaces are made, so a first round trip collects them.
    queue
        .roundtrip(&mut core)
        .map_err(|error| fail("the first round trip", error))?;
    queue
        .roundtrip(&mut core)
        .map_err(|error| fail("the second round trip", error))?;
    R::begin(&mut core, &qh)?;
    for output in core.output_state.outputs().collect::<Vec<_>>() {
        core.add_face(&qh, output);
    }
    core.faces_changed();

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

    // The desktop's look is read once the surfaces are up, so that starting waits for nothing: the first frames are made with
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
    R::start(&mut core.app, &mut control);
    core.settle(control);

    while !core.exit {
        let wait = core
            .next_frame()
            .map(|at| at.saturating_duration_since(crate::clock::real_now()));
        event_loop
            .dispatch(wait, &mut core)
            .map_err(|error| fail("the event loop", error))?;
        core.draw_all();
    }
    Ok(())
}

impl<R: Role> Core<R> {
    pub(crate) fn control(&self) -> Control<R::Message> {
        Control {
            #[cfg(feature = "session-lock")]
            unlock: false,
            quit: false,
            timers: Vec::new(),
            poster: self.poster.clone(),
        }
    }

    /// Carries out what the app asked for while it handled an event.
    pub(crate) fn settle(&mut self, control: Control<R::Message>) {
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
        #[cfg(feature = "session-lock")]
        {
            if control.unlock {
                R::unlock(self);
            }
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

    fn deliver(&mut self, message: R::Message) {
        let mut control = self.control();
        R::message(&mut self.app, message, &mut control);
        self.settle(control);
        self.draw_all();
    }

    pub(crate) fn face_of(&self, surface: &wl_surface::WlSurface) -> Option<usize> {
        self.faces
            .iter()
            .position(|face| face.wl_surface() == surface)
    }

    pub(crate) fn add_face(&mut self, qh: &QueueHandle<Self>, output: wl_output::WlOutput) {
        if self.faces.iter().any(|face| face.output == output) {
            return;
        }
        let info = self.output_state.info(&output);
        let name = info
            .as_ref()
            .and_then(|info| info.name.clone())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| {
                format!(
                    "output-{}",
                    sctk::reexports::client::Proxy::id(&output).protocol_id()
                )
            });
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
        let Some(role_surface) = R::create(&mut self.role, surface, &output, qh) else {
            return;
        };
        self.faces.push(Face {
            surface: role_surface,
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

    /// The surfaces came or went: the role arranges them and the app is told the outputs.
    pub(crate) fn faces_changed(&mut self) {
        let surfaces: Vec<&R::Surface> = self.faces.iter().map(|face| &face.surface).collect();
        R::arrange(&mut self.role, &surfaces);
        let names: Vec<String> = self.faces.iter().map(|face| face.name.clone()).collect();
        let mut control = self.control();
        R::outputs_changed(&mut self.app, &names, &mut control);
        self.settle(control);
    }

    /// Takes away the surface of `index`, and with it what pointed at it.
    pub(crate) fn remove_face(&mut self, index: usize) {
        self.faces.remove(index);
        self.keyboard_face = None;
        self.pointer_face = None;
        self.faces_changed();
    }

    /// Makes or resizes the root of face `index` for its size and scale.
    pub(crate) fn prepare(&mut self, index: usize) {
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
            let build = R::root(&mut self.app, &output, &self.poster);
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

    /// The compositor configured the surface of `index` to `size`.
    pub(crate) fn configured(&mut self, index: usize, size: (u32, u32)) {
        self.faces[index].size = size;
        self.prepare(index);
        self.draw(index, crate::clock::real_now());
    }

    /// Ticks every root and sends the frames that changed.
    pub(crate) fn draw_all(&mut self) {
        let now = crate::clock::real_now();
        for index in 0..self.faces.len() {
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
        let surface = R::wl_surface(&face.surface);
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
            let kept = R::key(&mut self.app, &key, &mut control);
            if kept {
                self.kept.insert(event.raw_code);
            }
            kept
        } else {
            // A release of a key the app kept goes to the app too, so it can stop a repeat of its own.
            let was_kept = self.kept.remove(&event.raw_code);
            let _ = R::key(&mut self.app, &key, &mut control);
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

impl<R: Role> CompositorHandler for Core<R> {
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

impl<R: Role> OutputHandler for Core<R> {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }

    fn new_output(&mut self, _: &Connection, qh: &QueueHandle<Self>, output: wl_output::WlOutput) {
        let before = self.faces.len();
        self.add_face(qh, output);
        if self.faces.len() != before {
            self.faces_changed();
        }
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
            if let Some(name) = info.name.clone().filter(|name| !name.is_empty()) {
                self.faces[index].name = name;
            }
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
        if let Some(index) = self.faces.iter().position(|face| face.output == output) {
            self.remove_face(index);
        }
    }
}

impl<R: Role> ShmHandler for Core<R> {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl<R: Role> SeatHandler for Core<R> {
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
                    Box::new(|core: &mut Core<R>, _, event: WlKeyEvent| core.key(&event, true)),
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

impl<R: Role> KeyboardHandler for Core<R> {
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
        R::keyboard_focus(&mut self.app, Some(&name), &mut control);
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
            R::keyboard_focus(&mut self.app, None, &mut control);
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

impl<R: Role> PointerHandler for Core<R> {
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

impl<R: Role> ProvidesRegistryState for Core<R> {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }

    registry_handlers![OutputState, SeatState];
}

delegate_compositor!(@<R: Role> Core<R>);
delegate_output!(@<R: Role> Core<R>);
delegate_shm!(@<R: Role> Core<R>);
delegate_seat!(@<R: Role> Core<R>);
delegate_keyboard!(@<R: Role> Core<R>);
delegate_pointer!(@<R: Role> Core<R>);
delegate_registry!(@<R: Role> Core<R>);
delegate_noop!(@<R: Role> Core<R>: ignore WpFractionalScaleManagerV1);
delegate_noop!(@<R: Role> Core<R>: ignore WpViewporter);
delegate_noop!(@<R: Role> Core<R>: ignore WpViewport);

impl<R: Role> Dispatch<WpFractionalScaleV1, wl_surface::WlSurface> for Core<R> {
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
