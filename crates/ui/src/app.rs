//! The application loop: one per process, like GtkApplication.
//!
//! [`Application::run`] reads the location named on the command line, makes
//! sure only one copy of the application runs, and opens the window.
//!
//! * The app's routes ([`Application::routes`]) are its navigation tree. The
//!   window's router holds the stack of locations; components reach it with
//!   [`crate::nav::use_router`] and anywhere else with [`crate::nav::navigate`].
//! * A second launch does not open a second window. It sends its location (a
//!   URI such as `bingux-settings://network/proxy`, or a bare path of the
//!   app's scheme) to the running copy over a unix socket in
//!   `$XDG_RUNTIME_DIR` and exits 0. The running copy opens it and raises its
//!   window. A socket left behind by a crash is removed and replaced.
//!   `xdg-open bingux-settings://network/proxy` reaches the same path through
//!   the desktop file's `x-scheme-handler`.

mod single_instance;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Poll, Waker};
use std::time::Duration;

use freya::prelude::*;

use crate::nav::{Location, Mode, RouteTable, Router, provide_router};
use crate::theme;

/// Who the running application is: its id and the name its windows carry.
static IDENTITY: std::sync::OnceLock<(String, Title)> = std::sync::OnceLock::new();

/// The name of an application's windows: fixed text, or a catalogue message
/// asked for again whenever the language changes.
///
/// ```ignore
/// Application::new("bingux-calculator").title(Message::new(i18n_id!("calculator-title")))
/// Application::new("bingux-demo").title("Demo") // a name that is never translated
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Title {
    /// Text shown as it is, in every language.
    Text(String),
    /// The message with this ID (no variables), in the language shown.
    Message(std::borrow::Cow<'static, str>),
}

impl Title {
    /// The title in the language shown now.
    pub fn text(&self) -> String {
        match self {
            Title::Text(text) => text.clone(),
            Title::Message(id) => crate::i18n::text(id),
        }
    }
}

impl From<&str> for Title {
    fn from(text: &str) -> Title {
        Title::Text(text.to_owned())
    }
}

impl From<String> for Title {
    fn from(text: String) -> Title {
        Title::Text(text)
    }
}

impl From<crate::i18n::Message> for Title {
    fn from(message: crate::i18n::Message) -> Title {
        Title::Message(message.into_id())
    }
}

/// Marks that a view in this window sets the window's title itself (a
/// navigation shell, a tab window), so the window root leaves it alone.
#[derive(Clone, Default)]
pub(crate) struct TitleClaim(Rc<std::cell::Cell<bool>>);

/// Called while rendering by a view that keeps the window's title up to date
/// itself.
pub(crate) fn claim_window_title() {
    if let Some(claim) = try_consume_context::<TitleClaim>() {
        claim.0.set(true);
    }
}

/// The id the running application was started with ([`Application::new`]):
/// what the compositor reports as the `app_id` of each of its windows. Empty
/// before [`Application::run`] (in a headless snapshot, say).
pub fn app_id() -> &'static str {
    IDENTITY.get().map_or("", |(id, _)| id.as_str())
}

/// The name of the running application, as [`Application::title`] gave it,
/// in the language shown now. Empty before [`Application::run`].
pub fn app_title() -> String {
    IDENTITY
        .get()
        .map_or_else(String::new, |(_, title)| title.text())
}

/// The settings of one application: its identity, its routes, its window and
/// the usage text `--help` prints.
pub struct Application {
    app_id: String,
    routes: Option<RouteTable>,
    title: Title,
    size: (f32, f32),
    min_size: (f32, f32),
    borderless: bool,
    transparent: bool,
    usage: String,
    normalise: Option<fn(&std::ffi::OsStr) -> String>,
    address_options: Vec<&'static str>,
    about: Option<crate::about::AppInfo>,
    remember_window: bool,
    /// Whether this copy listens for other launches ([`Application::refuse_launches`]).
    takes_launches: bool,
}

impl Application {
    /// An application with id `app_id`. Without [`Application::routes`] its
    /// scheme is the id and it has no pages.
    pub fn new(app_id: impl Into<String>) -> Self {
        let app_id = app_id.into();
        let (width, height) = theme::WINDOW_SIZE;
        let (min_width, min_height) = theme::WINDOW_MIN_SIZE;
        Self {
            routes: None,
            usage: format!("Usage: {app_id} [URI]"),
            app_id,
            title: Title::Text(String::new()),
            size: (width as f32, height as f32),
            min_size: (min_width as f32, min_height as f32),
            borderless: false,
            transparent: false,
            normalise: None,
            address_options: Vec::new(),
            about: None,
            remember_window: false,
            takes_launches: true,
        }
    }

    /// The app's routes: its navigation tree as data. Every page, subpage and
    /// folder is a location of the table's scheme (`bingux-settings://network`),
    /// and a bare path on the command line takes that scheme. See
    /// [`crate::nav`].
    pub fn routes(mut self, routes: RouteTable) -> Self {
        self.routes = Some(routes);
        self
    }

    /// The name on the app's windows and in its About window: fixed text, or
    /// a catalogue message that follows a language switch
    /// (`.title(Message::new(i18n_id!("calculator-title")))`). See [`Title`].
    pub fn title(mut self, title: impl Into<Title>) -> Self {
        self.title = title.into();
        self
    }

    /// Who the application is, for its About window: name, id, version, icon,
    /// description, website, issue tracker, licence and authors. Build it with
    /// [`app_info!`](crate::app_info), which reads `Cargo.toml`:
    ///
    /// ```ignore
    /// Application::new("bingux-files").about(bingux_ui::app_info!(name = "Files"))
    /// ```
    ///
    /// Without it the About window still exists, with the id and title the
    /// application launched with, and `scripts/ui-lint.py` fails the crate.
    /// What the info leaves empty (the id, the name, the icon) is filled from
    /// [`Application::new`] and [`Application::title`].
    pub fn about(mut self, info: crate::about::AppInfo) -> Self {
        self.about = Some(info);
        self
    }

    pub fn size(mut self, width: f32, height: f32) -> Self {
        self.size = (width, height);
        self
    }

    pub fn min_size(mut self, width: f32, height: f32) -> Self {
        self.min_size = (width, height);
        self
    }

    /// No system title bar: the compositor draws the window's corners, border
    /// and shadow, so the window is opaque and square.
    pub fn borderless(mut self) -> Self {
        self.borderless = true;
        self
    }

    /// Windows are made with an alpha channel, so a window can be drawn
    /// faded and the windows under it show through (Files fades the window it
    /// is carrying over another window's tab strip, so the strip's marker
    /// can be seen). Everything in the window is still painted opaque; a
    /// window that never fades looks and costs the same.
    pub fn transparent(mut self) -> Self {
        self.transparent = true;
        self
    }

    /// Open the window at the size it was closed with, as the document scene
    /// ([`crate::document::SceneState`]) kept it. The first run uses
    /// [`Application::size`]. A size that no longer fits is left to the
    /// compositor to clamp.
    pub fn remember_window(mut self) -> Self {
        self.remember_window = true;
        self
    }

    /// Turn the command line's argument into the text of an address before
    /// anything reads it, in this copy and in the copy it is handed to. An
    /// application whose addresses name files makes a relative path absolute
    /// here, because the running copy does not share this process's folder.
    /// An empty argument, which only raises the running window, is not passed.
    /// The argument is the process's own bytes (`OsStr`): a file name that is
    /// not valid UTF-8 is a valid argument, and the address built from it
    /// must name that exact file. An option (`-h`) is not passed either.
    /// Declare `--name VALUE` and `--name=VALUE` as another way to write an
    /// address: `--mode convert` opens `convert`, as the bare argument does,
    /// on a first launch and in a copy that is already running. A desktop
    /// entry's actions use it (`Exec=bingux-calculator --mode convert`).
    pub fn address_option(mut self, name: &'static str) -> Self {
        self.address_options.push(name);
        self
    }

    pub fn normalise(mut self, normalise: fn(&std::ffi::OsStr) -> String) -> Self {
        self.normalise = Some(normalise);
        self
    }

    /// The text `--help` prints, normally the address forms the application
    /// understands.
    pub fn usage(mut self, usage: impl Into<String>) -> Self {
        self.usage = usage.into();
        self
    }

    /// This copy takes no launch of another: it does not listen on the
    /// application's socket, so a later launch starts a copy of its own (or
    /// reaches a copy that does listen) instead of handing its addresses to a
    /// window that would not show them. For a window that only says why the
    /// application cannot run, such as a browser profile another copy holds.
    pub fn refuse_launches(mut self) -> Self {
        self.takes_launches = false;
        self
    }

    /// Hands this launch's addresses (the command line, as [`Application::run`]
    /// reads it) to a running copy that takes launches. True when one took
    /// them: this process has nothing left to do. A command line that does not
    /// parse is left for [`Application::run`] to report.
    pub fn hand_off(&self) -> bool {
        let arguments: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
        self.hand_off_to(&socket_path(&self.app_id), &arguments)
    }

    fn hand_off_to(&self, socket: &std::path::Path, arguments: &[std::ffi::OsString]) -> bool {
        let Ok(launch) = Launch::parse(arguments, &self.address_options) else {
            return false;
        };
        if launch.help {
            return false;
        }
        let table = self.route_table();
        let forwarded = Self::forwarded(&self.addresses(&launch, &table));
        matches!(single_instance::hand_off(socket, &forwarded), Ok(true))
    }

    fn route_table(&self) -> RouteTable {
        self.routes
            .clone()
            .unwrap_or_else(|| RouteTable::new(&self.app_id))
    }

    /// One address per argument, in order. An empty argument names nothing
    /// and only raises a running copy. Text that is not a URI is not an
    /// error: the app opens its root and says so.
    fn addresses(&self, launch: &Launch, table: &RouteTable) -> Vec<Option<Location>> {
        launch
            .addresses
            .iter()
            .map(|text| {
                let text = match self.normalise {
                    Some(normalise) if !text.is_empty() => normalise(text),
                    // No address form to build: the text is a location as typed,
                    // and one that is not UTF-8 is not a location (it is
                    // reported below).
                    _ => text.to_string_lossy().into_owned(),
                };
                if text.is_empty() {
                    return None;
                }
                let parsed = Location::parse_in(table.scheme(), &text).unwrap_or_else(|| {
                    eprintln!("{}: not a location: {text}", self.app_id);
                    table.home()
                });
                Some(table.canonical(&parsed))
            })
            .collect()
    }

    /// What a running copy is told, one line each: no argument only raises it.
    fn forwarded(addresses: &[Option<Location>]) -> Vec<String> {
        if addresses.is_empty() {
            return vec![String::new()];
        }
        addresses
            .iter()
            .map(|location| {
                location
                    .as_ref()
                    .map(ToString::to_string)
                    .unwrap_or_default()
            })
            .collect()
    }

    /// The socket this copy listens on for other launches, or none when it
    /// refuses them or the socket cannot be made.
    fn listen_for_launches(&self, socket: &std::path::Path) -> Option<single_instance::Owner> {
        if !self.takes_launches {
            return None;
        }
        match single_instance::Owner::claim(socket) {
            Ok(owner) => Some(owner),
            Err(error) => {
                eprintln!(
                    "{}: running without a single-instance socket: {error}",
                    self.app_id
                );
                None
            }
        }
    }

    /// Run the application with `root` as its window content. Returns when
    /// the window closes, or straight away when another copy took the
    /// address.
    #[cfg(feature = "winit")]
    pub fn run<E: IntoElement + 'static>(self, root: impl Fn() -> E + 'static) {
        let table = Arc::new(self.route_table());
        let _ = IDENTITY.set((self.app_id.clone(), self.title.clone()));
        // What the window comes back to is read before the window exists.
        crate::document::preload_scene(&self.app_id);
        tune_allocator();
        // The words of the language in force are read before the window exists,
        // not in its first frame.
        crate::i18n::warm();
        // Panics are never fatal: the panic hook, the failure log and the
        // relaunch plan exist before the first window and the first thread.
        crate::resilience::install_for_app();
        crate::motion::install_probe();
        // `args()` panics on an argument that is not valid UTF-8, which a file
        // name may be; `args_os()` never does.
        let arguments: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
        let launch = match Launch::parse(&arguments, &self.address_options) {
            Ok(launch) => launch,
            Err(error) => {
                eprintln!("{}: {error}\n{}", self.app_id, self.usage);
                std::process::exit(2);
            }
        };
        if launch.help {
            println!("{}", self.usage);
            return;
        }
        let addresses = self.addresses(&launch, &table);
        let initial = addresses
            .first()
            .cloned()
            .flatten()
            .unwrap_or_else(|| table.canonical(&table.home()));
        let forwarded = Self::forwarded(&addresses);

        let socket = socket_path(&self.app_id);
        match single_instance::hand_off(&socket, &forwarded) {
            Ok(true) => return,
            Ok(false) => {}
            Err(error) => {
                eprintln!("{}: could not reach the running copy: {error}", self.app_id);
                std::process::exit(1);
            }
        }
        // Held until the event loop ends: dropping it removes the socket.
        let mut owner = self.listen_for_launches(&socket);
        let inbox = Arc::new(Inbox::default());
        // The first address starts the window; the others are what a second
        // launch would have handed it.
        for line in forwarded.iter().skip(1).filter(|line| !line.is_empty()) {
            inbox.push(line.clone());
        }
        if let Some(listener) = owner
            .as_mut()
            .and_then(single_instance::Owner::take_listener)
        {
            let inbox = Arc::clone(&inbox);
            // Half the launch's patience, so the refusal reaches it in time.
            let patience = single_instance::PATIENCE / 2;
            std::thread::spawn(move || {
                single_instance::listen(listener, |line| inbox.push_and_wait(line, patience))
            });
        }
        let _ = INBOX.set(Arc::clone(&inbox));
        FORWARDED.with(|slot| *slot.borrow_mut() = Some(inbox));

        // Anything that needs a process or a font scan to answer is asked now,
        // before the window exists, never on the first frame that wants it.
        let _ = crate::typography::mono_family();
        let _ = theme::font_family();
        // The About window's facts: the app's own, with what it left out taken
        // from the id and title it launched with. The system's side of them
        // (OS, session, graphics) is read now, not when the window is asked for.
        crate::about::register(
            self.about
                .clone()
                .unwrap_or_default()
                .completed(&self.app_id, &self.title.text()),
        );
        crate::about::read_facts();

        let (width, height) = match crate::document::loaded_window_size() {
            Some(size) if self.remember_window => size,
            _ => self.size,
        };
        let (min_width, min_height) = self.min_size;
        let app_id = self.app_id.clone();
        // The window's content is built once, so the boundary below it sees the
        // same closure on every render of this root and does not rebuild the
        // whole window when the location changes.
        let root: Rc<dyn Fn() -> Element> = Rc::new(move || root().into_element());
        let blueprint = Blueprint {
            table,
            root,
            app_id,
            min_size: (min_width, min_height),
            borderless: self.borderless,
            transparent: self.transparent,
        };
        let window = blueprint.window(initial, (width, height), None);
        SPAWNER.with(|spawner| *spawner.borrow_mut() = Some(blueprint));
        launch_application(window, self.borderless);
    }
}

/// What it takes to open one more window of the application: the same root,
/// routes, title and window attributes as the first. [`Application::run`]
/// keeps one for [`open_window`].
#[derive(Clone)]
#[cfg(feature = "winit")]
struct Blueprint {
    table: Arc<RouteTable>,
    root: Rc<dyn Fn() -> Element>,
    app_id: String,
    min_size: (f32, f32),
    borderless: bool,
    transparent: bool,
}

#[cfg(feature = "winit")]
impl Blueprint {
    /// The window opening on `initial`, `size` big. A window with a `seed`
    /// hands it to its root, which takes it with [`use_window_seed`].
    fn window(&self, initial: Location, size: (f32, f32), seed: Option<SeedCell>) -> WindowConfig {
        let (table, root) = (self.table.clone(), self.root.clone());
        let window = WindowConfig::new(move || {
            // From here on the thread is the UI thread: blocking calls are reported.
            crate::runtime::mark_ui_thread();
            let router = provide_router(table.clone(), &initial);
            if let Some(seed) = &seed {
                let seed = seed.clone();
                use_provide_context(move || seed.clone());
            }
            use_hook(move || {
                // The first window takes the inbox it was started with; a
                // window opened later reads the same one, so a second launch
                // is answered by whichever window is there.
                let inbox = FORWARDED
                    .with(|slot| slot.borrow_mut().take())
                    .or_else(|| INBOX.get().cloned());
                if let Some(inbox) = inbox {
                    start_forwarding(inbox, router);
                }
            });
            // The window's commands and undo stack, here so the app's root
            // component can declare window commands above its overlay host.
            crate::commands::provide_commands();
            crate::undo::provide_undo();
            // A relaunch after an unrecoverable failure opens this location.
            crate::resilience::note_location(&crate::nav::use_location().to_string());
            crate::resilience::use_window_notices();
            // A language switch (`i18n::set_locale`) mounts the content again,
            // so every string is asked for again; the router above keeps the
            // location.
            let language = crate::i18n::use_language();
            // The window's title follows the language too, unless a view in it
            // (a navigation shell, a tab window) keeps the title itself.
            let claim = use_provide_context(TitleClaim::default);
            use_side_effect_with_deps(&language, move |_| {
                if !claim.0.get() {
                    let title = app_title();
                    crate::host::request(crate::host::WindowRequest::Title(title));
                }
            });
            let name = match app_title() {
                name if name.is_empty() => crate::tr!("ui-app-unnamed"),
                name => name,
            };
            // The last resort: whatever fails below and has no boundary of its
            // own fails into this one, as a full-window error card.
            crate::resilience::window_boundary(name, root.clone())
                .key(language)
                .into_element()
        })
        // freya keeps the first title as `&'static str`; a window's title
        // changes later through `set_title`, so this one string per window
        // is all that is kept.
        .with_title(Box::leak(app_title().into_boxed_str()))
        .with_app_id(self.app_id.clone())
        .with_size(f64::from(size.0), f64::from(size.1))
        .with_min_size(f64::from(self.min_size.0), f64::from(self.min_size.1))
        .with_on_close(|_, id| close_requested(id));
        // An alpha channel is not enough: freya clears the canvas to the window's background
        // (white by default) before it draws, so a root drawn at 0.4 opacity would be mixed with
        // white, not with the windows under it. The clear must be transparent too.
        let window = if self.transparent {
            window
                .with_transparency(true)
                // ui-lint: allow(the window's own clear colour, not a box)
                .with_background(Color::TRANSPARENT)
        } else {
            window
        };
        if self.borderless {
            window.with_decorations(false)
        } else {
            window
        }
    }
}

#[cfg(feature = "winit")]
thread_local! {
    /// The blueprint of the running application, for [`open_window`].
    static SPAWNER: RefCell<Option<Blueprint>> = const { RefCell::new(None) };
}

/// What a new window is handed at birth, once.
#[derive(Clone)]
#[cfg(feature = "winit")]
struct SeedCell(Rc<RefCell<Option<Box<dyn std::any::Any>>>>);

/// Open another window of this application, on `location` (the app's home
/// for `None`), `size` big, and hand it `seed`, which its root takes with
/// [`use_window_seed`]. Resolves to the new window once it exists, or `None`
/// when the application has not started its first window. Call it from a
/// task (`spawn`) of a window of the application.
///
/// The window is an **independent toplevel**: it stacks, raises and closes on
/// its own (a second Files window, a window a tab was torn off into). A window
/// that belongs to another (a dialog or tool window that must stay above its
/// parent and go with it) is opened with [`open_child_window`].
#[cfg(feature = "winit")]
pub async fn open_window<T: 'static>(
    seed: T,
    location: Option<&str>,
    size: (f32, f32),
) -> Option<freya::winit::window::WindowId> {
    open_window_under(None, seed, location, size).await
}

/// Like [`open_window`], but the new window is a child of `parent`: the compositor keeps it above
/// `parent` and moves it with it (`xdg_toplevel.set_parent`), and the window stack
/// (`layers::WindowStack`) records the link.
#[cfg(feature = "winit")]
pub async fn open_child_window<T: 'static>(
    parent: freya::winit::window::WindowId,
    seed: T,
    location: Option<&str>,
    size: (f32, f32),
) -> Option<freya::winit::window::WindowId> {
    open_window_under(Some(parent), seed, location, size).await
}

#[cfg(feature = "winit")]
async fn open_window_under<T: 'static>(
    parent: Option<freya::winit::window::WindowId>,
    seed: T,
    location: Option<&str>,
    size: (f32, f32),
) -> Option<freya::winit::window::WindowId> {
    let blueprint = SPAWNER.with(|spawner| spawner.borrow().clone())?;
    let scheme = blueprint.table.scheme().to_string();
    let initial = match location {
        Some(text) => Location::parse_in(&scheme, text).unwrap_or_else(|| blueprint.table.home()),
        None => blueprint.table.home(),
    };
    let initial = blueprint.table.canonical(&initial);
    let cell = SeedCell(Rc::new(RefCell::new(Some(
        Box::new(seed) as Box<dyn std::any::Any>
    ))));
    let mut window = blueprint.window(initial, size, Some(cell));
    if let Some(parent) = parent {
        window = window.with_parent(parent);
    }
    let id = Platform::get().launch_window(window).await;
    crate::layers::with_stack(|stack| {
        let parent_id = parent.map(u64::from);
        if let Some(parent) = parent_id
            && !stack.contains(parent)
        {
            stack.open(
                parent,
                crate::layers::WindowKind::Toplevel,
                None,
                false,
                "window",
            );
        }
        let kind = if parent.is_some() {
            crate::layers::WindowKind::Dialog
        } else {
            crate::layers::WindowKind::Toplevel
        };
        stack.open(u64::from(id), kind, parent_id, false, "window");
    });
    Some(id)
}

/// The seed this window was opened with by [`open_window`], taken the first
/// time the root asks and kept for its life. `None` for a window the person
/// opened by launching the application, or of another type.
#[cfg(feature = "winit")]
pub fn use_window_seed<T: Clone + 'static>() -> Option<T> {
    use_hook(|| {
        try_consume_context::<SeedCell>()
            .and_then(|cell| cell.0.borrow_mut().take())
            .and_then(|seed| seed.downcast::<T>().ok())
            .map(|seed| *seed)
    })
}

/// What a window's close request (the compositor's close button, Alt+F4) does:
/// a window whose documents hold unsaved work asks first and closes itself
/// when it has been answered; any other window goes, and leaves the window
/// stack.
#[cfg(feature = "winit")]
fn close_requested(id: freya::winit::window::WindowId) -> freya_winit::config::CloseDecision {
    if crate::document::guard::must_wait(u64::from(id)) {
        return freya_winit::config::CloseDecision::KeepOpen;
    }
    crate::layers::with_stack(|stack| stack.close(u64::from(id)));
    window_going(u64::from(id));
    freya_winit::config::CloseDecision::Close
}

/// The windows whose close has been decided.
static CLOSING: Mutex<Vec<u64>> = Mutex::new(Vec::new());

/// `window` is going (its close was decided, by the compositor's button or
/// the window's own): from now on it takes no forwarded address, since a
/// launch handed to a window that is going would open nothing.
pub(crate) fn window_going(window: u64) {
    CLOSING
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(window);
}

fn window_closing(id: u64) -> bool {
    CLOSING
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .contains(&id)
}

/// The one place a bingux-ui process starts its event loop. It builds the
/// launch configuration, with the interface font and, when the inspector is
/// enabled (see [`crate::inspector::enabled`]), the inspector plugin. It is
/// the only place a window starts. [`Application::run`] is the only caller,
/// and `scripts/ui-lint.py` fails on `LaunchConfig::new()` or `freya::launch`
/// anywhere else.
#[cfg(feature = "winit")]
fn launch_application(window: WindowConfig, borderless: bool) {
    crate::warm::enable();
    let mut config = theme::with_font(LaunchConfig::new());
    if crate::inspector::enabled() {
        config = config.with_plugin(crate::inspector::plugin());
    }
    if borderless {
        config = config.with_plugin(freya::borderless::BorderlessPlugin::new());
    }
    launch(config.with_window(window));
}

/// Keep glibc's heap from holding on to freed memory. The default lets every
/// worker thread open its own arena and raises the threshold for mapping big
/// buffers up to 32 MiB, so decoded pictures and page models freed by one
/// thread stay in the process. Two arenas, and buffers over 256 KiB mapped
/// and unmapped on their own, hand that memory back.
fn tune_allocator() {
    // SAFETY: `mallopt` only sets allocator parameters. It runs first in
    // `run`, before the worker threads exist.
    unsafe {
        libc::mallopt(libc::M_ARENA_MAX, 2);
        libc::mallopt(libc::M_MMAP_THRESHOLD, 256 * 1024);
        libc::mallopt(libc::M_TRIM_THRESHOLD, 1024 * 1024);
    }
}

/// The inbox of the running application, for [`open_uri`] from any thread.
static INBOX: std::sync::OnceLock<Arc<Inbox>> = std::sync::OnceLock::new();

/// Open `uri` in this application's window from any thread, as a second launch
/// would: the window's task wakes, navigates (a deep link: the stack is the
/// location's ancestors) and raises the window. A search action, a D-Bus
/// `Activate` or a socket thread calls this. Returns false when the
/// application has not started yet, so nothing was queued.
pub fn open_uri(uri: &str) -> bool {
    match INBOX.get() {
        Some(inbox) => {
            inbox.push(uri.to_string());
            true
        }
        None => false,
    }
}

thread_local! {
    /// The forwarded addresses, from the listener thread to the window's
    /// root. The root takes it once, when the window opens.
    static FORWARDED: RefCell<Option<Arc<Inbox>>> = const { RefCell::new(None) };
}

/// `$XDG_RUNTIME_DIR/<app-id>.sock`, or the temporary directory when the
/// runtime directory is not set.
fn socket_path(app_id: &str) -> PathBuf {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    dir.join(format!("{app_id}.sock"))
}

/// The addresses forwarded by other copies, waiting for the window. The
/// listener thread pushes and wakes the window's task, so the window sleeps
/// until a copy actually hands off: no timer runs while the app is idle.
#[derive(Default)]
struct Inbox {
    state: Mutex<InboxState>,
    /// Signalled whenever a window takes an address.
    taken: std::sync::Condvar,
}

#[derive(Default)]
struct InboxState {
    /// Each address with the number it was pushed as.
    queue: VecDeque<(u64, String)>,
    pushed: u64,
    /// Whether a window has asked for an address yet. Before that the copy is
    /// starting, and what it is handed waits for its first window.
    started: bool,
    /// The windows waiting for an address: more than one when the application
    /// has opened more windows than its first.
    wakers: Vec<Waker>,
}

impl Inbox {
    fn lock(&self) -> std::sync::MutexGuard<'_, InboxState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Queues `line` and wakes the windows; returns its number.
    fn push(&self, line: String) -> u64 {
        let mut state = self.lock();
        state.pushed += 1;
        let number = state.pushed;
        state.queue.push_back((number, line));
        for waker in state.wakers.drain(..) {
            waker.wake();
        }
        number
    }

    /// Queues `line` and waits up to `patience` for a window to take it.
    /// One that is not taken in time is withdrawn: a copy whose last window
    /// is closing refuses it, and the launch runs a copy of its own. A copy
    /// whose first window is still being built keeps it for that window.
    fn push_and_wait(&self, line: String, patience: Duration) -> bool {
        let number = self.push(line);
        if !self.lock().started {
            return true;
        }
        let queued = |state: &mut InboxState| state.queue.iter().any(|(n, _)| *n == number);
        let (mut state, _) = self
            .taken
            .wait_timeout_while(self.lock(), patience, |state| queued(state))
            .unwrap_or_else(PoisonError::into_inner);
        if queued(&mut state) {
            state.queue.retain(|(n, _)| *n != number);
            return false;
        }
        true
    }

    /// The next address for a window, if one waits; none for a window that
    /// is closing, so the address waits for another window or is refused.
    fn take_for(&self, closing: bool) -> Option<String> {
        if closing {
            return None;
        }
        let line = self.lock().queue.pop_front().map(|(_, line)| line);
        if line.is_some() {
            self.taken.notify_all();
        }
        line
    }

    #[cfg(test)]
    fn try_take(&self) -> Option<String> {
        self.take_for(false)
    }

    /// A window asks for addresses from now on.
    fn start(&self) {
        self.lock().started = true;
    }

    /// The next address for the window `closing` asks about.
    async fn next(&self, closing: impl Fn() -> bool) -> String {
        self.start();
        std::future::poll_fn(|cx| {
            let closing = closing();
            if let Some(line) = self.take_for(closing) {
                return Poll::Ready(line);
            }
            if closing {
                // A closing window never asks again.
                return Poll::Pending;
            }
            let mut state = self.lock();
            // An address pushed between the take and the lock wakes no one.
            if !state.queue.is_empty() {
                cx.waker().wake_by_ref();
            } else if !state.wakers.iter().any(|other| other.will_wake(cx.waker())) {
                state.wakers.push(cx.waker().clone());
            }
            Poll::Pending
        })
        .await
    }
}

/// Open each forwarded location on the window's thread and raise the window.
///
/// A hierarchical app (Settings) navigates: the location is a deep link and
/// the stack becomes its ancestors. A linear app (Files) keeps its history
/// in its own tabs, so the window's router only carries the location the
/// window was last asked for, as a stack of one: a launch never leaves an
/// entry in any history.
fn start_forwarding(inbox: Arc<Inbox>, router: Router) {
    spawn(async move {
        let window = u64::from(crate::host::window_id());
        loop {
            let text = inbox.next(|| window_closing(window)).await;
            if !text.is_empty() {
                let table = router.table();
                match (
                    table.stack_mode(),
                    Location::parse_in(table.scheme(), &text),
                ) {
                    (Mode::Linear, Some(location)) => router.reset(&location),
                    (Mode::Hierarchical, Some(location)) => router.navigate_to(&location),
                    (_, None) => {}
                }
            }
            crate::host::focus_window(crate::host::window_id());
        }
    });
}

/// What a command line asks for: the options it holds and the addresses it
/// names. An option is never an address.
#[derive(Debug, PartialEq, Eq)]
struct Launch {
    help: bool,
    addresses: Vec<std::ffi::OsString>,
}

/// Why a command line was refused.
#[derive(Debug, PartialEq, Eq)]
enum LaunchError {
    Unknown(String),
    NeedsValue(String),
}

impl std::fmt::Display for LaunchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LaunchError::Unknown(name) => write!(f, "unknown option '{name}'"),
            LaunchError::NeedsValue(name) => write!(f, "option '{name}' needs a value"),
        }
    }
}

impl Launch {
    /// Split `arguments` (without the program name) into options and
    /// addresses. `--help` and `-h` ask for the usage; every other argument
    /// that starts with `-` is an unknown option, not a location, so a
    /// mistyped flag can never reach the app as a place to open. `--` ends the
    /// options, so a folder called `--odd` is opened as `-- --odd`. A lone `-`
    /// and every argument that does not start with `-` is an address.
    ///
    /// `address_options` are the options the app declared with
    /// [`Application::address_option`]: `--mode convert` and `--mode=convert`
    /// both name the address `convert`.
    fn parse(
        arguments: &[std::ffi::OsString],
        address_options: &[&str],
    ) -> Result<Self, LaunchError> {
        let mut launch = Launch {
            help: false,
            addresses: Vec::new(),
        };
        let mut options_end = false;
        let mut rest = arguments.iter();
        while let Some(argument) = rest.next() {
            let bytes = argument.as_encoded_bytes();
            if options_end || bytes == b"-" || !bytes.starts_with(b"-") {
                launch.addresses.push(argument.clone());
            } else if bytes == b"--" {
                options_end = true;
            } else if bytes == b"--help" || bytes == b"-h" {
                launch.help = true;
            } else if let Some(name) = address_options.iter().find(|name| bytes == name.as_bytes())
            {
                let value = rest
                    .next()
                    .ok_or_else(|| LaunchError::NeedsValue((*name).to_string()))?;
                launch.addresses.push(value.clone());
            } else if let Some(value) = address_options.iter().find_map(|name| {
                bytes
                    .strip_prefix(name.as_bytes())
                    .and_then(|tail| tail.strip_prefix(b"="))
            }) {
                launch.addresses.push(
                    <std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(value).to_owned(),
                );
            } else {
                return Err(LaunchError::Unknown(
                    argument.to_string_lossy().into_owned(),
                ));
            }
        }
        Ok(launch)
    }
}

#[cfg(test)]
mod launch_tests {
    use std::ffi::OsString;

    use super::*;

    fn parse(arguments: &[&str]) -> Result<Launch, LaunchError> {
        parse_with(arguments, &[])
    }

    fn parse_with(arguments: &[&str], options: &[&str]) -> Result<Launch, LaunchError> {
        let arguments: Vec<OsString> = arguments.iter().map(OsString::from).collect();
        Launch::parse(&arguments, options)
    }

    #[test]
    fn an_address_option_names_an_address() {
        let addresses = |arguments: &[&str]| -> Vec<String> {
            parse_with(arguments, &["--mode"])
                .expect("a command line")
                .addresses
                .iter()
                .map(|text| text.to_string_lossy().into_owned())
                .collect()
        };
        assert_eq!(addresses(&["--mode", "convert"]), ["convert"]);
        assert_eq!(addresses(&["--mode=convert"]), ["convert"]);
        assert_eq!(addresses(&["a", "--mode", "b", "c"]), ["a", "b", "c"]);
        // Its value is the address, even when the value starts with a dash.
        assert_eq!(addresses(&["--mode", "-x"]), ["-x"]);
    }

    #[test]
    fn an_address_option_without_a_value_is_refused() {
        let error = parse_with(&["--mode"], &["--mode"]).expect_err("refused");
        assert_eq!(error.to_string(), "option '--mode' needs a value");
        // An app that did not declare it still sees an unknown option.
        let error = parse(&["--mode", "x"]).expect_err("refused");
        assert_eq!(error.to_string(), "unknown option '--mode'");
    }

    fn addresses(arguments: &[&str]) -> Vec<String> {
        parse(arguments)
            .expect("a command line")
            .addresses
            .iter()
            .map(|text| text.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn no_argument_names_nothing() {
        assert_eq!(
            parse(&[]),
            Ok(Launch {
                help: false,
                addresses: vec![]
            })
        );
    }

    #[test]
    fn a_path_is_an_address_and_an_option_is_not() {
        assert_eq!(
            addresses(&["/usr", "docs", "~", "recent:///", "file:///tmp", "", "-"]),
            ["/usr", "docs", "~", "recent:///", "file:///tmp", "", "-"]
        );
    }

    #[test]
    fn help_is_asked_for_by_name() {
        assert!(parse(&["--help"]).expect("help").help);
        assert!(parse(&["-h"]).expect("help").help);
        assert!(parse(&["/usr", "-h"]).expect("help").help);
    }

    #[test]
    fn an_unknown_option_is_refused_whatever_it_looks_like() {
        for option in [
            "--snapshot",
            "--snapshot=/tmp/x",
            "-x",
            "---",
            "-1",
            "--HELP",
            "-hh",
        ] {
            let result = parse(&[option]);
            assert!(result.is_err(), "{option}: {result:?}");
        }
        let error = parse(&["--snapshot", "/tmp"]).expect_err("refused");
        assert_eq!(error.to_string(), "unknown option '--snapshot'");
        // Nothing before it is opened: the whole command line is refused.
        assert!(parse(&["/usr", "--snapshot"]).is_err());
    }

    #[test]
    fn two_dashes_end_the_options() {
        assert_eq!(addresses(&["--", "--odd", "-x"]), ["--odd", "-x"]);
        assert_eq!(addresses(&["/a", "--", "-b"]), ["/a", "-b"]);
        assert!(parse(&["--", "--help"]).is_ok_and(|launch| !launch.help));
    }

    #[test]
    fn a_name_that_is_not_utf8_is_an_address_or_an_unknown_option_by_its_first_byte() {
        use std::os::unix::ffi::OsStringExt;
        let odd = OsString::from_vec(b"/tmp/caf\xe9".to_vec());
        assert_eq!(
            Launch::parse(&[odd.clone()], &[])
                .expect("an address")
                .addresses,
            [odd]
        );
        let option = OsString::from_vec(b"-caf\xe9".to_vec());
        assert!(Launch::parse(&[option], &[]).is_err());
    }
}

#[cfg(test)]
mod inbox_tests {
    //! A forwarded address counts as taken only when a window takes it.
    //! Failure guarded against: a copy whose last window is closing takes a
    //! launch's address and exits, and the address never opens.

    use super::*;

    #[test]
    fn an_address_no_window_takes_is_withdrawn_and_refused() {
        let inbox = Inbox::default();
        inbox.start();
        assert!(!inbox.push_and_wait("one".to_string(), Duration::from_millis(100)));
        assert_eq!(inbox.try_take(), None, "it is not opened later");
    }

    #[test]
    fn a_copy_still_building_its_first_window_keeps_the_address_for_it() {
        // Failure guarded against (seen on the real engine): two quick
        // launches opened two copies, because the first copy's window was
        // not up yet to take the second launch's address.
        let inbox = Inbox::default();
        assert!(inbox.push_and_wait("early".to_string(), Duration::from_millis(100)));
        assert_eq!(inbox.try_take().as_deref(), Some("early"));
    }

    #[test]
    fn an_address_a_window_takes_is_accepted() {
        let inbox = Arc::new(Inbox::default());
        inbox.start();
        let window = Arc::clone(&inbox);
        let taker = std::thread::spawn(move || {
            for _ in 0..200 {
                if let Some(line) = window.try_take() {
                    return Some(line);
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            None
        });
        assert!(inbox.push_and_wait("two".to_string(), Duration::from_secs(2)));
        assert_eq!(taker.join().unwrap().as_deref(), Some("two"));
    }
}

#[cfg(test)]
mod closing_window_tests {
    //! Failure guarded against (seen on the real engine): a launch right
    //! behind a window's close button was taken by that window's task, the
    //! window went, and the address never opened.

    use super::*;

    #[test]
    fn a_closing_window_takes_no_address_so_it_is_refused() {
        let inbox = Arc::new(Inbox::default());
        inbox.start();
        let window = Arc::clone(&inbox);
        let closing = std::thread::spawn(move || {
            for _ in 0..40 {
                assert_eq!(window.take_for(true), None);
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        assert!(!inbox.push_and_wait("three".to_string(), Duration::from_millis(150)));
        closing.join().unwrap();
        assert_eq!(inbox.try_take(), None);
    }
}

#[cfg(test)]
mod launch_tests_refusal {
    //! A copy that only says why it cannot run (a profile another copy holds)
    //! must not take other launches: before, it claimed the socket, took a
    //! later launch's address and showed nothing for it.

    use std::ffi::OsString;

    use super::*;

    fn socket(name: &str) -> (PathBuf, PathBuf) {
        let dir =
            std::env::temp_dir().join(format!("bingux-ui-refusal-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let socket = dir.join("app.sock");
        (dir, socket)
    }

    #[test]
    fn a_copy_that_refuses_launches_leaves_the_socket_to_the_next_one() {
        let (dir, socket) = socket("refuse");
        let refusing = Application::new("bingux-test-refusing").refuse_launches();
        assert!(refusing.listen_for_launches(&socket).is_none());
        assert!(!socket.exists(), "a later launch finds no copy to hand to");
        let taking = Application::new("bingux-test-taking");
        let owner = taking.listen_for_launches(&socket);
        assert!(owner.is_some() && socket.exists());
        drop(owner);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_launch_is_handed_off_only_to_a_copy_that_takes_it() {
        let (dir, socket) = socket("hand-off");
        let app = Application::new("bingux-test-hand-off");
        let arguments = [OsString::from("bingux-test-hand-off://page")];
        assert!(!app.hand_off_to(&socket, &arguments), "nobody runs");
        let mut owner = single_instance::Owner::claim(&socket).unwrap();
        let listener = owner.take_listener().unwrap();
        let got = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&got);
        std::thread::spawn(move || {
            single_instance::listen(listener, |line| {
                sink.lock().unwrap().push(line);
                true
            })
        });
        assert!(app.hand_off_to(&socket, &arguments));
        assert_eq!(*got.lock().unwrap(), ["bingux-test-hand-off://page"]);
        drop(owner);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
