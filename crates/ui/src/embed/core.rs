//! The runtime behind an [`EmbedRoot`](super::EmbedRoot): a Freya runner, its tree and everything
//! a window gives one (a platform window, fonts, a ticker, accessibility), with no window.
//!
//! It follows `freya-testing`'s `TestingRunner`, which does the same for tests, and the winit
//! driver (`vendor/freya-winit`, `window.rs` and `renderer.rs`) for what a real window does that
//! the tests do not: scale changes, hover refresh after a wheel, key releases when focus is
//! lost, the wake-up when a task is ready. Several cores share a thread, so what is shared
//! (the platform, the clipboard, the fonts a task loads) is kept once per thread.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Wake, Waker};
use std::time::Instant;

use accesskit::Role;
use freya::engine::prelude::{
    AlphaType, ColorType, FontCollection, FontMgr, ImageInfo, PixelGeometry, SkData, SurfaceProps,
    SurfacePropsFlags, TypefaceFontProvider, register_font_typeface, wrap_pixels,
};
use freya::prelude::*;
use freya_components::cache::AssetCacher;
use freya_components::integration::integration;
use freya_core::integration::*;
use freya_core::paint_record::{PaintBox, PaintDamage, PaintRecord};
use freya_core::user_event::{GlobalUserEvent, UserEvent};
use futures_channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use torin::prelude::{Area, Point2D, Size2D};

use crate::host::WindowRequest;

/// What the platform window's callbacks and the host-facing functions of [`crate::host`] share
/// with a core: the things a tree asks for that are not a tree's to do.
#[derive(Default)]
pub(crate) struct Link {
    /// A component asked for a frame (`RequestRedraw`): an animation started, or stepped.
    pub(crate) redraw: Cell<bool>,
    /// A view's picture changed that its tree does not describe ([`crate::host::request_repaint`]): the next frame paints the
    /// whole tree.
    pub(crate) repaint: Cell<bool>,
    pub(crate) focus: RefCell<Option<AccessibilityFocusStrategy>>,
    pub(crate) requests: RefCell<Vec<WindowRequest>>,
    pub(crate) ime: Cell<Option<Area>>,
}

thread_local! {
    /// The cores of this thread by window id, for [`crate::host`].
    static REGISTRY: RefCell<HashMap<u64, Weak<Link>>> = RefCell::new(HashMap::new());
    /// Fonts a task loaded with `Platform::load_font`, in order; every core applies the ones it
    /// has not seen.
    static LOADED_FONTS: RefCell<Vec<(Cow<'static, str>, Bytes)>> = const { RefCell::new(Vec::new()) };
    static NEXT_ID: Cell<u64> = const { Cell::new(1) };
}

/// Window ids of cores start here: far from a winit id, and from the bits the popup and window
/// stacks borrow (61 and 62).
const ID_BASE: u64 = 1 << 60;

pub(crate) fn link_of(id: u64) -> Option<Rc<Link>> {
    REGISTRY.with(|registry| registry.borrow().get(&id).and_then(Weak::upgrade))
}

/// The thread's platform and clipboard, made once. A runtime made by another host on this thread
/// (a `TestingRunner`) may have made them first; they are kept.
fn ensure_globals() {
    let globals = GlobalContexts::register();
    globals.get_context_or_insert(|| {
        Platform::new(|event| match event {
            GlobalUserEvent::LoadFont {
                font_name,
                font_data,
            } => {
                LOADED_FONTS.with_borrow_mut(|fonts| fonts.push((font_name, font_data)));
            }
            // There is no browser to open a URL in and no event loop to exit: the host's own
            // handling of these is its business, and nothing in a tree waits for them.
            GlobalUserEvent::OpenUrl(_) | GlobalUserEvent::Exit | GlobalUserEvent::Erased(_) => {}
        })
    });
    globals.get_context_or_insert(|| {
        freya::clipboard::Clipboard::create(Some(Box::new(MemoryClipboard::default())))
    });
}

/// The clipboard of a host that has none of its own: text copied in one root pastes in any other
/// of the process, and nowhere else.
#[derive(Default)]
struct MemoryClipboard(String);

impl copypasta::ClipboardProvider for MemoryClipboard {
    fn get_contents(&mut self) -> Result<String, Box<dyn std::error::Error + Send + Sync>> {
        Ok(self.0.clone())
    }

    fn set_contents(
        &mut self,
        contents: String,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        self.0 = contents;
        Ok(())
    }
}

/// Calls the host's wake-up from whichever thread woke a task.
#[derive(Default)]
pub(crate) struct WakeHook {
    hook: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    /// While set, a wake is dropped: the host is already turning, or is told another way.
    muted: AtomicBool,
}

impl WakeHook {
    pub(crate) fn set(&self, hook: Arc<dyn Fn() + Send + Sync>) {
        *self
            .hook
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(hook);
    }
}

impl Wake for WakeHook {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        if self.muted.load(Ordering::SeqCst) {
            return;
        }
        let hook = self
            .hook
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        if let Some(hook) = hook {
            hook();
        }
    }
}

/// Drops the host's wake-ups while it is alive. Only a stretch of the host's own thread that is followed by a look at
/// the runner's channel may be muted: whatever arrived meanwhile is found there, and a wake that was dropped is not
/// missed.
struct Muted(Arc<WakeHook>);

impl Muted {
    fn new(hook: &Arc<WakeHook>) -> Self {
        hook.muted.store(true, Ordering::SeqCst);
        Self(hook.clone())
    }
}

impl Drop for Muted {
    fn drop(&mut self) {
        self.0.muted.store(false, Ordering::SeqCst);
    }
}

/// How many input events a root that is waiting for the fonts keeps.
const HELD_EVENTS: usize = 256;

/// How many times a turn runs what its last look at the runner's channel found before it leaves the rest to the
/// next turn.
const PARK_ROUNDS: usize = 4;

/// A typeface made on one thread and registered by others.
///
/// Skia counts a typeface's references atomically and never changes one after it is made, and its FreeType backend
/// serialises its calls on a lock of its own, so one typeface may be used from several threads: the shell makes the interface
/// font's typefaces on a thread of its own (the decode of four font files is tens of milliseconds) and the plugin thread
/// only registers them.
struct SharedFace(freya::engine::prelude::Typeface);

// SAFETY: see above. Only clones of the handle (an atomic increment) and registrations leave this thread.
unsafe impl Send for SharedFace {}
unsafe impl Sync for SharedFace {}

static INTERFACE_FACES: crate::computed::Computed<Vec<SharedFace>> =
    crate::computed::Computed::new();

/// Set when the process's text engine is ready to hand to the roots ([`warm_process_caches`] has made the interface font's typefaces
/// and a text engine with them), or when the warm-up ends some other way: from then on a root does not wait for the warm-up.
static ENGINE_READY: AtomicBool = AtomicBool::new(false);

/// Whether the warm-up has made the system's font manager ([`text_engine_ready`]).
static SYSTEM_FONTS_READY: AtomicBool = AtomicBool::new(false);

/// Set by [`expect_warm_up`]: a host has started, or is about to start, [`warm_process_caches`] on a thread of its own.
static EXPECTED: AtomicBool = AtomicBool::new(false);

/// The wake-ups of the roots that are waiting for the text engine ([`Core::pending`]).
static WAITING: Mutex<Vec<std::sync::Weak<WakeHook>>> = Mutex::new(Vec::new());

/// What the embed layer has to say about its work, for the host to log: a standard error that is a pipe can be full, and a write to it
/// would hold the plugin thread. Every line is a problem (a font that did not load), so the few kept are the first of a run.
static NOTES: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// How many lines [`NOTES`] keeps before the later ones are dropped.
const NOTES_KEPT: usize = 32;

/// Keeps `text` for [`take_notes`].
fn note(text: String) {
    let mut notes = NOTES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if notes.len() < NOTES_KEPT {
        notes.push(text);
    }
}

/// The lines the embed layer has had to say since the last call, oldest first: a host logs them where it logs its own, on any
/// thread. The layer itself writes nothing to standard error, which on the plugin thread of a compositor may wait for a reader.
pub fn take_notes() -> Vec<String> {
    std::mem::take(
        &mut *NOTES
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
    )
}

/// Whether the text engine is still being made by the warm-up thread: a root mounted now leaves its text engine, and so its first
/// frame, until the engine is there rather than make the fonts itself.
fn warm_up_in_flight() -> bool {
    EXPECTED.load(Ordering::Acquire) && !ENGINE_READY.load(Ordering::Acquire)
}

/// Says that the calling host starts [`warm_process_caches`] on another thread, before it starts it. Until that thread has made the
/// text engine (or [`abandon_warm_up`] says it will not), a root mounted in this process waits for it instead of making the fonts
/// itself: the plugin thread serves every plugin of the compositor, and finding the interface font (`fc-list`, reading its file,
/// starting fontconfig) takes seconds on a loaded machine with a cold cache, all of it a wait for a child process or the disk. The
/// root mounts at once and draws its first frame in the turn the engine is made, which wakes it. The warm-up's later stages
/// (the system fonts, the fonts of other scripts) take longer still and nothing waits for them. A host that never calls this
/// (an application, a test) has roots that make the fonts themselves, as they always did.
pub fn expect_warm_up() {
    EXPECTED.store(true, Ordering::Release);
}

/// Whether the warm-up [`expect_warm_up`] announced has made what a first frame draws with: the text engine, and the system's font
/// manager (the first use of which reads fontconfig's cache, tens of milliseconds). True in a process that expects no warm-up.
/// A root mounted before it is built in the turn the engine arrives, all of its first build at once, and its first text paints
/// wait for the font manager, so a card that is not needed at an exact moment waits for this.
pub fn text_engine_ready() -> bool {
    !EXPECTED.load(Ordering::Acquire)
        || (ENGINE_READY.load(Ordering::Acquire) && SYSTEM_FONTS_READY.load(Ordering::Acquire))
}

/// Says that the warm-up [`expect_warm_up`] announced will not run (its thread could not start): roots stop waiting for it.
pub fn abandon_warm_up() {
    EXPECTED.store(false, Ordering::Release);
    wake_waiting();
}

fn wake_waiting() {
    let waiting = std::mem::take(
        &mut *WAITING
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
    );
    for hook in waiting.iter().filter_map(std::sync::Weak::upgrade) {
        hook.wake_by_ref();
    }
}

/// The interface font's typefaces, made once for the whole process from its files. A thread that finds them unmade makes them
/// itself rather than wait for the warm-up thread (see [`crate::computed`]); [`interface_faces_ready`] says whether it would.
fn interface_faces() -> &'static [SharedFace] {
    INTERFACE_FACES.get_or_compute(|| {
        crate::theme::interface_font_files()
            .iter()
            .filter_map(|bytes| {
                let made = FontMgr::default().new_from_data(SkData::new_copy(bytes), None);
                if made.is_none() {
                    note(format!(
                        "[embed] could not load the font {}",
                        crate::theme::font_family()
                    ));
                }
                made.map(SharedFace)
            })
            .collect()
    })
}

fn interface_faces_ready() -> bool {
    INTERFACE_FACES.get().is_some()
}

/// What every core of a thread shares: the typefaces of the interface font and of the fonts tasks loaded, and the font
/// collection that lays text out with them. A typeface keeps its own copy of the font file (about 0.9 MB for the
/// interface font), and a popup is a core of its own, so making them for each core cost that much again with every menu
/// and kept it after the menu was gone. The collection's paragraph cache is on, so a label one core laid out is not laid
/// out again by the next (a menu opened a second time shapes none of its rows).
struct SharedFonts {
    provider: TypefaceFontProvider,
    manager: FontMgr,
    collection: FontCollection,
    default: Vec<Cow<'static, str>>,
    /// How many of `LOADED_FONTS` the provider has.
    loaded: usize,
}

thread_local! {
    static SHARED_FONTS: RefCell<Option<SharedFonts>> = const { RefCell::new(None) };
}

impl SharedFonts {
    /// The collection, the interface font's typefaces registered in it and the families a label draws with. Makes all of it, here,
    /// now: the process's warm-up thread builds one ([`warm_process_caches`]) and hands it to the first thread that asks, so that
    /// no turn of a plugin builds fonts.
    fn new() -> Self {
        let provider = TypefaceFontProvider::new();
        let manager: FontMgr = provider.clone().into();
        let mut collection = FontCollection::new();
        collection.set_default_font_manager(FontMgr::default(), None);
        collection.set_dynamic_font_manager(manager.clone());
        collection.paragraph_cache_mut().turn_on(true);
        let mut shared = Self {
            provider,
            manager,
            collection,
            default: crate::theme::fallback_families(),
            loaded: 0,
        };
        // The interface font from its files, so every weight is a real instance (see `theme::with_font`); without files Freya
        // looks the family up by name.
        let family = crate::theme::font_family();
        for face in interface_faces() {
            register_font_typeface(&mut shared.provider, family, face.0.clone());
        }
        shared
    }

    /// Registers the fonts tasks loaded since the last call.
    fn catch_up(&mut self) {
        let pending: Vec<(Cow<'static, str>, Bytes)> = LOADED_FONTS.with_borrow(|fonts| {
            fonts
                .get(self.loaded..)
                .map(<[_]>::to_vec)
                .unwrap_or_default()
        });
        self.loaded += pending.len();
        for (name, data) in &pending {
            register_typeface(&mut self.provider, name, data);
        }
    }
}

fn register_typeface(provider: &mut TypefaceFontProvider, name: &str, data: &[u8]) -> bool {
    let Some(typeface) = FontMgr::default().new_from_data(SkData::new_copy(data), None) else {
        note(format!("[embed] could not load the font {name}"));
        return false;
    };
    register_font_typeface(provider, name, typeface);
    true
}

/// Text engine state of one core.
struct Fonts {
    collection: FontCollection,
    manager: FontMgr,
    default: Vec<Cow<'static, str>>,
    /// How many of `LOADED_FONTS` this core has taken into account.
    loaded: usize,
    /// Whether these are the thread's shared fonts, and not the placeholders of a root that waits for them.
    complete: bool,
}

/// Makes this thread's shared interface fonts and text engine, if they are not made yet, and says whether they exist now.
///
/// The first root a thread makes builds them, and the interface font's typefaces are most of it: decoding four font files takes
/// tens of milliseconds. A plugin whose first root comes late (a menu, a toast, an OSD card) would spend that inside the input
/// or timer turn that opens it, with the thread unable to serve anything else. Calling this when the thread is idle moves what
/// is left of the cost out of the turn. The typefaces and the engine are made on the thread [`warm_process_caches`] runs on: when
/// it has not finished them this does nothing and answers `false`, and a later call finds them (it would otherwise hold the
/// thread for as long as making them takes). Needs no root, and does nothing when the fonts exist.
pub fn prepare_thread() -> bool {
    if SHARED_FONTS.with_borrow(Option::is_some) {
        return true;
    }
    if warm_up_in_flight() || !interface_faces_ready() {
        return false;
    }
    complete_shared_fonts()
}

/// A text engine made on the warm-up thread, on its way to the first thread that asks for one.
struct Made(SharedFonts);

// SAFETY: it is made on the warm-up thread, which keeps no reference to it, and then used on one thread only. Skia counts the
// references of the collection, the provider and the typefaces atomically, so passing the last owner from one thread to the next is
// all the sharing there is.
unsafe impl Send for Made {}

static MADE: Mutex<Option<Made>> = Mutex::new(None);

/// Gives this thread its shared fonts once the process's text engine is made: the engine the warm-up thread made (with the styles of
/// the desktop laid out in it) when nobody has taken it, else one made here. False while the warm-up has not made it: the caller
/// leaves what it was going to do with the fonts to a later turn. Taking the engine costs a pointer, so no turn pays for fonts.
fn complete_shared_fonts() -> bool {
    if SHARED_FONTS.with_borrow(Option::is_some) {
        return true;
    }
    if warm_up_in_flight() {
        return false;
    }
    let made = MADE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take()
        .map_or_else(SharedFonts::new, |made| made.0);
    SHARED_FONTS.with_borrow_mut(|slot| {
        slot.get_or_insert(made);
    });
    true
}

/// The font collection the embedded roots of this thread lay text out with, for measuring text the way a root draws it when there is
/// no tree to ask. `None` when this thread has none yet: no root has made it and `make` is false, or `make` is true and the process's
/// warm-up is still making the text engine.
///
/// With `make` the thread's fonts are completed first ([`complete_shared_fonts`]): the thread takes the engine the warm-up made, and
/// builds one itself only in a process with no warm-up (an application, a test) or after the warm-up ended without making one. While
/// the warm-up is in flight it never builds: finding the interface font runs `fc-list` and waits for it, and the thread that measures
/// may be the plugin thread. The caller measures without the engine and tries again later.
pub(crate) fn shared_collection(make: bool) -> Option<FontCollection> {
    if make {
        complete_shared_fonts();
    }
    SHARED_FONTS.with_borrow_mut(|slot| {
        let shared = slot.as_mut()?;
        shared.catch_up();
        Some(shared.collection.clone())
    })
}

/// Builds, once for the process, what the first root would otherwise build inside its turn and what any thread may build, in two
/// stages.
///
/// The first is what a root cannot draw without, and it is the only one a root waits for: the localiser's bundles (parsing the
/// catalogue of the interface language), the interface font's file and typefaces (which run `fc-list` and read the file), the
/// monospace family (`fc-list` again: the families of the first text any root measures include it, because a label's families are
/// chosen before its style is known to be monospace) and a text engine with them in which the styles of the desktop's Latin text are
/// laid out. The engine is handed to the first thread that asks ([`complete_shared_fonts`]) and the roots that waited for it are
/// woken. Nothing a root's first build asks the process for is made after the hand-over: a thread that found it unmade would make it
/// itself, which for a child process is a wait, and the plugin thread is the one thread that may not wait.
///
/// The second is what only some text needs, and takes as long as the disk takes: the system
/// font manager (fontconfig reads its configuration and the cache of every installed font the first time it is asked for a family,
/// a style or a fallback for a character) and the fonts of other scripts, which a layout of Japanese and Arabic text opens: a
/// large file read cold. It runs in an engine of its own that no root holds, so that what it makes (the text libraries' tables for
/// those scripts, the system's fallback typefaces) is in memory before a title in one of them is laid out by a turn.
///
/// The shell calls it from a thread of its own as soon as a plugin starts; a root made before the first stage ends waits for it.
pub fn warm_process_caches() {
    warm_process_caches_with(|_| {});
}

/// [`warm_process_caches`], calling `done` with the name of each part of it as that part ends, for a host that logs where the time of
/// a slow warm-up went.
pub fn warm_process_caches_with(mut done: impl FnMut(&'static str)) {
    /// Ends the wait of the roots, even when the warm-up unwinds: they then make what is missing themselves.
    struct Finish;
    impl Drop for Finish {
        fn drop(&mut self) {
            ENGINE_READY.store(true, Ordering::Release);
            SYSTEM_FONTS_READY.store(true, Ordering::Release);
            wake_waiting();
        }
    }
    let _finish = Finish;
    let _warming = crate::computed::warming();
    // The messages of the interface language first: it is the shortest of these and any text a plugin's thread asks for before the
    // warm-up ends is built there, a catalogue read the thread has to wait for. Parsing the catalogue takes tens of milliseconds.
    crate::i18n::warm();
    done("messages");
    // The interface font's files: each asks fontconfig by running `fc-list` and waiting for it, the first time in the process,
    // which is whichever thread builds the first root.
    let _ = interface_faces();
    done("interface font");
    // The monospace family: `fc-list` for Adwaita Mono, or `fc-match` when it is not installed. A root that builds right after the
    // hand-over measures text, and the families it names include this one, so it would run these on the plugin thread.
    let _ = crate::typography::mono_family();
    done("monospace family");
    let engine = SharedFonts::new();
    done("text engine");
    warm_latin(&engine);
    done("latin layout");
    *MADE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Made(engine));
    ENGINE_READY.store(true, Ordering::Release);
    wake_waiting();
    done("hand-over");

    crate::computed::diagnostic_pause_late();
    let system = FontMgr::default();
    let _ = system.count_families();
    let _ = system.match_family("sans-serif").count();
    let _ = system.match_family_style_character(
        "",
        freya::engine::prelude::FontStyle::default(),
        &[] as &[&str],
        i32::from(b'a'),
    );
    SYSTEM_FONTS_READY.store(true, Ordering::Release);
    done("system fonts");
    warm_other_scripts(&SharedFonts::new());
    done("other scripts");
}

/// Lays `text` out in `size` and `weight` with `engine` and drops the paragraph: what the engine and the text libraries keep of it
/// (the typeface of the style, its glyph caches, the libraries' tables) is what a later layout of the style does not make again.
fn lay_out(engine: &SharedFonts, size: f32, weight: i32, text: &str) {
    use freya::engine::prelude::{
        FontStyle, ParagraphBuilder, ParagraphStyle, TextStyle as SkTextStyle,
    };
    let mut style_of = SkTextStyle::new();
    style_of.set_font_size(size);
    style_of.set_font_families(&engine.default);
    style_of.set_font_style(FontStyle::new(
        weight.into(),
        freya::engine::prelude::Width::NORMAL,
        freya::engine::prelude::Slant::Upright,
    ));
    let mut style = ParagraphStyle::new();
    style.set_text_style(&style_of);
    let mut builder = ParagraphBuilder::new(&style, engine.collection.clone());
    builder.push_style(&style_of);
    builder.add_text(text);
    let mut paragraph = builder.build();
    paragraph.layout(240.0);
}

/// Lays the Latin text of the desktop out in `engine`, the engine the plugin thread then takes ([`complete_shared_fonts`]): the first
/// layout of the process loads the text libraries' tables (line-break data, shaping), and the first use of each weight and size
/// resolves its typeface and fills a glyph cache, which is tens of milliseconds for a style that a label of a root draws first. What
/// a style has made stays made, where a root that laid its first label out itself would spend it in its turn. The digits of a
/// calendar are laid out too, in the two weights the calendar draws them in.
fn warm_latin(engine: &SharedFonts) {
    lay_out(engine, 12.0, 400, "Aa Bb 0123456789% \u{2026} \u{2192}");
    // Every size and weight the desktop's styles use (`style::desktop`), once each.
    let letters: String = ('A'..='Z').chain('a'..='z').chain('0'..='9').collect();
    for size in WARMED_SIZES {
        for weight in WARMED_WEIGHTS {
            lay_out(engine, size, weight, &letters);
        }
    }
    for weight in [400, 600] {
        for day in 1..=31 {
            lay_out(engine, 14.0, weight, &day.to_string());
        }
    }
    // A terminal's four faces, for a process that has one (the sidebar's): the first measure and paint of its view would resolve them.
    #[cfg(feature = "terminal")]
    crate::terminal::warm_fonts(&mut engine.collection.clone());
}

/// Lays Japanese and Arabic text out in `engine`: the first text of a script the interface font has no glyphs for asks the system
/// for a font that has them, which opens a large file and loads the tables of the script's line breaking and shaping.
fn warm_other_scripts(engine: &SharedFonts) {
    lay_out(engine, 12.0, 400, "\u{65e5}\u{672c}\u{8a9e} \u{627}\u{644}");
}

/// The sizes of the desktop's text styles in px (`TextSize`), and the weights they are drawn in.
const WARMED_SIZES: [f32; 8] = [10.0, 12.0, 14.0, 16.0, 18.0, 20.0, 24.0, 26.0];
const WARMED_WEIGHTS: [i32; 4] = [400, 500, 600, 700];

impl Fonts {
    /// The thread's text engine: the shared one when the process's warm-up is over or none runs, else placeholders that the root
    /// swaps for it when it ends ([`Fonts::take_shared`]).
    fn new() -> Self {
        if complete_shared_fonts() {
            let mut fonts = Self::placeholder();
            fonts.take_shared();
            return fonts;
        }
        Self::placeholder()
    }

    /// What a root holds while it waits for the warm-up: nothing it could draw with.
    fn placeholder() -> Self {
        let provider = TypefaceFontProvider::new();
        Self {
            collection: FontCollection::new(),
            manager: provider.into(),
            default: Vec::new(),
            loaded: 0,
            complete: false,
        }
    }

    /// Takes the thread's shared collection, its manager and families, with the fonts tasks loaded so far.
    fn take_shared(&mut self) {
        SHARED_FONTS.with_borrow_mut(|slot| {
            if let Some(shared) = slot {
                shared.catch_up();
                self.collection = shared.collection.clone();
                self.manager = shared.manager.clone();
                self.default = shared.default.clone();
                self.complete = true;
            }
        });
        self.loaded = LOADED_FONTS.with_borrow(Vec::len);
    }

    /// Takes in the fonts tasks loaded since the last call. True when there were some.
    fn catch_up(&mut self) -> bool {
        let total = LOADED_FONTS.with_borrow(Vec::len);
        if total == self.loaded {
            return false;
        }
        SHARED_FONTS.with_borrow_mut(|slot| {
            if let Some(shared) = slot {
                shared.catch_up();
            }
        });
        self.loaded = total;
        self.collection.clear_caches();
        true
    }
}

pub(crate) const TILE: usize = 64;
/// The shortest time between two frames: 60 per second.
pub(crate) const FRAME: std::time::Duration = std::time::Duration::from_micros(16_667);

/// How frames are painted, from the environment, read once: `BINGUX_UI_PAINT_CHECK` paints every frame twice and compares
/// the two ([`Core::set_paint_check`]), and `BINGUX_UI_PAINT_WHOLE` paints the whole tree every frame, as a host that
/// keeps no picture would. The check is on in every build that is a test (this crate's own tests, and a plugin's tests,
/// which build it with the `testing` feature).
struct PaintMode {
    check: bool,
    whole: bool,
}

/// Whether a difference the check finds is a panic (a test) and not a line on stderr with the picture put right (a session).
fn paint_check_is_strict() -> bool {
    cfg!(test) || cfg!(feature = "testing")
}

fn paint_mode() -> &'static PaintMode {
    static MODE: std::sync::LazyLock<PaintMode> = std::sync::LazyLock::new(|| {
        let set = |name: &str| {
            std::env::var_os(name).is_some_and(|value| !value.is_empty() && value != "0")
        };
        PaintMode {
            check: paint_check_is_strict() || set("BINGUX_UI_PAINT_CHECK"),
            whole: set("BINGUX_UI_PAINT_WHOLE"),
        }
    });
    &MODE
}

thread_local! {
    /// The CPU time this thread has spent in the paint check since [`take_check_time`] was last called.
    static CHECK_TIME: Cell<std::time::Duration> = const { Cell::new(std::time::Duration::ZERO) };
}

/// The calling thread's CPU time so far.
fn thread_cpu() -> std::time::Duration {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `clock_gettime` writes the one `timespec` it is given.
    let done = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut now) };
    if done != 0 {
        return std::time::Duration::ZERO;
    }
    std::time::Duration::new(now.tv_sec.unsigned_abs(), now.tv_nsec.unsigned_abs() as u32)
}

/// The CPU time this thread has spent in the paint check since the last call. The check paints every frame a second time to
/// compare: it is how a test finds a missed node and not the cost of a frame, so a host that times its turns takes it out.
pub(crate) fn take_check_time() -> std::time::Duration {
    CHECK_TIME.with(Cell::take)
}

/// What a frame is for, besides what the tree changed: how far the diff of the tree is to be trusted. A later reason is a
/// stronger one, and a frame takes the strongest since the last.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
enum Reason {
    /// Only what the tree changed.
    #[default]
    Changed,
    /// A redraw was requested (an animation, a scroll, a view): paint the whole tree if no node differs, as then the tree does
    /// not say what the request is for.
    Asked,
    /// A view's picture changed that its tree does not describe: paint the whole tree over the buffer.
    Whole,
}

/// The pixels of a frame from which its whole paint is made in bands (a small picture is painted at once).
const SLICE_MIN_PIXELS: usize = 60_000;

/// About how many pixels a band of a whole paint holds.
const BAND_PIXELS: usize = 50_000;

/// How many times a whole paint is taken up after running out of its slice before the next call finishes it at once: a picture
/// of eight bands needs seven, and the rest are for the changes that are repainted on the way.
const MAX_RESUMES: u32 = 16;

/// The bands a whole frame of `width` by `height` pixels is painted in, top to bottom: between two and eight, none empty.
fn bands_of(width: u32, height: u32) -> Vec<PaintBox> {
    let count = (width as usize * height as usize)
        .div_ceil(BAND_PIXELS)
        .clamp(2, 8) as i32;
    let rows = (height as i32 + count - 1) / count;
    (0..count)
        .map(|band| {
            [
                0,
                band * rows,
                width as i32,
                ((band + 1) * rows).min(height as i32),
            ]
        })
        .filter(|band| band[1] < band[3])
        .collect()
}

/// A whole paint that ran out of its slice: what is painted of the picture, and what is left to paint.
struct Progress {
    /// The tree as the painted parts were painted from it.
    record: PaintRecord,
    /// The parts of the picture that are painted.
    painted: Vec<PaintBox>,
    /// The parts still to paint, in order.
    left: Vec<PaintBox>,
    /// Whether the host lost the picture, as the frame began.
    full: bool,
    /// The size of the picture in pixels: a frame of another size starts over.
    size: (u32, u32),
    /// How many times the paint has been taken up after running out of its slice.
    resumes: u32,
}

pub(crate) struct Core {
    id: u64,
    pub(crate) link: Rc<Link>,
    pub(crate) runner: Runner,
    tree: Rc<RefCell<Tree>>,
    nodes_state: NodesState<NodeId>,
    accessibility: AccessibilityTree,
    events_receiver: UnboundedReceiver<EventsChunk>,
    events_sender: UnboundedSender<EventsChunk>,
    platform: PlatformWindow,
    ticker: RenderingTickerSender,
    fonts: Fonts,
    /// The text engine was empty when the root was mounted, because the process's warm-up was still running: the root has built
    /// nothing and draws nothing until [`Core::fonts_ready`] finds the warm-up over, which wakes the host.
    pending: bool,
    /// The input that arrived while the root was pending, in order: its tree did not exist to take it, and it is sent when it does.
    held: Vec<PlatformEvent>,
    wake: Arc<WakeHook>,
    /// Logical size and scale. The layout and the buffer are in physical pixels.
    size: (f32, f32),
    scale: f64,
    /// Something changed that a frame has not shown yet.
    render_needed: bool,
    /// The runner has work queued that the last turn did not run, and holds no waker for the host.
    work_pending: bool,
    /// The last [`pump`](Core::pump) found something to do.
    activity: bool,
    /// Input arrived that `tick` has not processed yet.
    input_pending: bool,
    /// The next frame must report the whole buffer.
    full_damage: bool,
    /// What the next frame is for.
    reason: Reason,
    /// Where the pointer is, in physical pixels, while it is over the root.
    pointer: Option<CursorPoint>,
    /// A wheel moved the content: the hover is refreshed once the layout is.
    refresh_hover: bool,
    pressed_keys: Vec<(Key, Code)>,
    /// What the buffer held after the last frame, for the damage.
    last: Vec<u8>,
    /// What the last frame painted: the next frame paints again what differs from it.
    record: Option<PaintRecord>,
    /// The record before `record`: its tables are filled again by the next frame, and a test reads why the last frame painted
    /// what it did from the two.
    spare: Option<PaintRecord>,
    /// Every frame painted in parts is painted whole as well and the two compared ([`set_paint_check`](Core::set_paint_check)).
    check: bool,
    /// Where the parts of a frame are painted before they are copied into the host's buffer: a frame of the size of the host's,
    /// allocated zeroed (the pages are taken when a part is painted in them) and dropped when the frame changes size.
    scratch: Vec<u8>,
    /// How much of the thread's CPU time one frame may spend painting the whole tree of a large picture before it leaves the rest
    /// to the next frame, or `None` for no limit ([`set_paint_slice`](Core::set_paint_slice)).
    paint_slice: Option<std::time::Duration>,
    /// A whole paint that has run out of its slice.
    progress: Option<Progress>,
    /// The parts the last frame painted (tests): `None` when it painted all of the tree.
    #[cfg(feature = "testing")]
    pub(super) repainted: Option<Vec<PaintBox>>,
    /// Whether the last frame painted all of the tree because nothing of the one before could be kept (tests).
    #[cfg(feature = "testing")]
    pub(super) last_was_whole: bool,
    last_render: Option<Instant>,
    clock: Instant,
    /// The background the buffer is cleared to; transparent for a shell surface.
    clear: Color,
    /// For a popup's core, the root whose contexts its tree reads: nothing runs once that root is gone.
    reads: Option<u64>,
}

impl Drop for Core {
    fn drop(&mut self) {
        REGISTRY.with_borrow_mut(|registry| registry.remove(&self.id));
        if let Some(contexts) = GlobalContexts::try_get()
            && let Some(platform) = contexts.try_get_context::<Platform>()
        {
            platform.unregister_window(self.id);
        }
    }
}

impl Core {
    /// A runtime that shows `root` at `size` logical pixels and `scale`. `setup` provides the root
    /// contexts the content reads, before the first render.
    pub(crate) fn new(
        root: Rc<dyn Fn() -> Element>,
        size: (f32, f32),
        scale: f64,
        setup: impl FnOnce(&mut Runner),
    ) -> Self {
        // Not marked yet: the first root of a process reads the configuration, the fonts and the icon directories while it
        // mounts, which is what a start-up is for. The thread is the UI thread from the end of this function on.
        let began = Instant::now();
        crate::resilience::install();
        ensure_globals();
        super::pump_stage(7, began);

        let id = ID_BASE + NEXT_ID.with(|next| next.replace(next.get() + 1));
        let link = Rc::new(Link::default());
        REGISTRY.with_borrow_mut(|registry| {
            registry.retain(|_, link| link.strong_count() > 0);
            registry.insert(id, Rc::downgrade(&link));
        });

        let (events_sender, events_receiver) = unbounded();
        let app: AppComponent = (move || {
            let root = root.clone();
            crate::resilience::window_boundary(crate::tr!("ui-app-unnamed"), root)
        })
        .into();
        let mut runner = Runner::new(move || integration(app.clone()).into_element());
        runner.provide_root_context(ScreenReader::new);
        let (ticker, rendering_ticker) = RenderingTicker::new();
        runner.provide_root_context(|| rendering_ticker);
        runner.provide_root_context(AnimationClock::new);
        runner.provide_root_context(AssetCacher::create);
        runner.provide_root_context(TargetPlatform::detect);

        let tree = Rc::new(RefCell::new(Tree::default()));
        let physical = Size2D::new(size.0 * scale as f32, size.1 * scale as f32);
        let platform = runner.run_in({
            let link = link.clone();
            move || PlatformWindow {
                id,
                focused_accessibility_id: State::create(ACCESSIBILITY_ROOT_ID),
                focused_accessibility_node: State::create(accesskit::Node::new(Role::Window)),
                root_size: State::create(physical),
                scale_factor: State::create(scale),
                custom_scale_factor: State::create(1.0),
                navigation_mode: State::create(NavigationMode::NotKeyboard),
                preferred_theme: State::create(PreferredTheme::Light),
                // A shell surface is on screen for as long as it exists: what refreshes itself only
                // while "the window" is focused (`runtime::window_focus`) must go on.
                is_app_focused: State::create(true),
                accent_color: State::create(AccentColor::default()),
                sender: Rc::new(move |event| match event {
                    UserEvent::RequestRedraw => link.redraw.set(true),
                    UserEvent::FocusAccessibilityNode(strategy) => {
                        link.focus.borrow_mut().replace(strategy);
                    }
                    // The host owns the scale: there is no zoom of a surface.
                    UserEvent::SetCustomScaleFactor(_) => {}
                }),
            }
        });
        Platform::get().register_window(platform.clone());
        runner.provide_root_context(|| CurrentWindowId(platform.id));
        runner.provide_root_context(|| tree.borrow().accessibility_generator.clone());
        setup(&mut runner);

        let began = Instant::now();
        let fonts = Fonts::new();
        let pending = !fonts.complete;
        super::pump_stage(8, began);
        if fonts.complete {
            runner.provide_root_context(|| fonts.collection.clone());
        }

        let mut core = Self {
            id,
            link,
            runner,
            tree,
            nodes_state: NodesState::default(),
            accessibility: AccessibilityTree::default(),
            events_receiver,
            events_sender,
            platform,
            ticker,
            fonts,
            pending,
            held: Vec::new(),
            wake: Arc::new(WakeHook::default()),
            size,
            scale,
            render_needed: true,
            work_pending: false,
            activity: false,
            input_pending: false,
            full_damage: true,
            reason: Reason::Changed,
            pointer: None,
            refresh_hover: false,
            pressed_keys: Vec::new(),
            last: Vec::new(),
            record: None,
            spare: None,
            check: paint_mode().check,
            scratch: Vec::new(),
            paint_slice: None,
            progress: None,
            #[cfg(feature = "testing")]
            repainted: None,
            #[cfg(feature = "testing")]
            last_was_whole: true,
            last_render: None,
            clock: Instant::now(),
            // ui-lint: allow(the buffer's clear colour, not a box: a shell surface is transparent)
            clear: Color::TRANSPARENT,
            reads: None,
        };
        core.tree.borrow_mut().set_scale_factor(scale as f32);
        if core.pending {
            WAITING
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(Arc::downgrade(&core.wake));
        }
        let began = Instant::now();
        core.pump();
        super::pump_stage(9, began);
        crate::runtime::mark_ui_thread();
        core
    }

    pub(crate) fn id(&self) -> u64 {
        self.id
    }

    /// Says this core's tree reads the contexts of the root `window`.
    pub(crate) fn read_contexts_of(&mut self, window: Option<u64>) {
        self.reads = window;
    }

    /// Whether this is a popup's core and the root it reads is gone. The states its tree reads went with that root, so
    /// nothing of the tree runs (no handler, no render, no animation step) and nothing is drawn: a read would panic.
    pub(crate) fn orphaned(&self) -> bool {
        self.reads.is_some_and(|window| link_of(window).is_none())
    }

    pub(crate) fn size(&self) -> (f32, f32) {
        self.size
    }

    pub(crate) fn scale(&self) -> f64 {
        self.scale
    }

    /// The buffer's size in pixels.
    pub(crate) fn pixel_size(&self) -> (u32, u32) {
        (
            (f64::from(self.size.0) * self.scale).round().max(1.0) as u32,
            (f64::from(self.size.1) * self.scale).round().max(1.0) as u32,
        )
    }

    pub(crate) fn set_clear(&mut self, colour: Color) {
        self.clear = colour;
        self.invalidate();
    }

    pub(crate) fn set_wake(&self, hook: Arc<dyn Fn() + Send + Sync>) {
        self.wake.set(hook);
    }

    pub(crate) fn clock(&mut self, now: Instant) {
        self.clock = now;
    }

    /// Asks for a frame of everything: the buffer may no longer hold what was drawn.
    pub(crate) fn invalidate(&mut self) {
        self.render_needed = true;
        self.full_damage = true;
    }

    /// The next frame reports the whole buffer, without a repaint being due: the host has a new buffer for a core that is
    /// kept, and may fill it with [`restore`](Self::restore).
    pub(crate) fn damage_all(&mut self) {
        self.full_damage = true;
    }

    /// Puts `saved`, the pixels this core painted last, into `pixels` instead of painting them again, when nothing the
    /// tree shows has changed since. `None` when something has (or `saved` is not a frame of this size): paint then.
    pub(crate) fn restore(&mut self, pixels: &mut [u8], saved: &[u8]) -> Option<Vec<[u32; 4]>> {
        if self.orphaned() {
            return None;
        }
        if self.input_pending {
            self.pump();
        }
        let (width, height) = self.pixel_size();
        let len = width as usize * height as usize * 4;
        if self.render_needed || saved.len() != len || pixels.len() < len {
            return None;
        }
        pixels[..len].copy_from_slice(saved);
        self.full_damage = false;
        Some(vec![[0, 0, width, height]])
    }

    pub(crate) fn resize(&mut self, size: (f32, f32)) {
        if size == self.size {
            return;
        }
        self.size = size;
        let physical = self.physical();
        self.platform.root_size.set_if_modified(physical);
        let mut tree = self.tree.borrow_mut();
        tree.layout.clear_dirty();
        tree.layout.invalidate(NodeId::ROOT);
        drop(tree);
        self.invalidate();
        self.input_pending = true;
    }

    pub(crate) fn set_scale(&mut self, scale: f64) {
        if (scale - self.scale).abs() < f64::EPSILON {
            return;
        }
        self.scale = scale;
        self.platform.scale_factor.set(scale);
        self.platform.root_size.set_if_modified(self.physical());
        {
            let mut tree = self.tree.borrow_mut();
            tree.set_scale_factor(scale as f32);
            tree.layout.reset();
            tree.text_cache.reset();
        }
        self.invalidate();
        self.input_pending = true;
    }

    fn physical(&self) -> Size2D {
        let (width, height) = self.pixel_size();
        Size2D::new(width as f32, height as f32)
    }

    /// Whether the root was mounted while the process's font warm-up ran and is still waiting for it: it has built nothing.
    pub(crate) fn waits_for_fonts(&self) -> bool {
        self.pending
    }

    /// Whether the tree is built and every picture in it (icons rasterised on a worker) is in its cache and drawn into the tree: what
    /// the next frame shows is whole.
    pub(crate) fn is_whole(&self) -> bool {
        !self.pending
            && !self.work_pending
            && self
                .runner
                .run_in(|| AssetCacher::try_get().is_none_or(|cacher| cacher.loading() == 0))
    }

    /// Where the pixels of each picture in the asset cache are (icons and graphs rasterised on a worker): what the cache holds is the
    /// pictures a tree shows, and a test looks at who made their buffers.
    pub(crate) fn picture_addresses(&self) -> Vec<usize> {
        self.runner.run_in(|| {
            AssetCacher::try_get().map_or_else(Vec::new, |cacher| {
                cacher
                    .cached()
                    .iter()
                    .filter_map(|asset| {
                        asset.downcast_ref::<freya_core::elements::image::ImageHandle>()
                    })
                    .filter_map(|handle| handle.image.peek_pixels())
                    .map(|pixels| pixels.addr() as usize)
                    .collect()
            })
        })
    }

    /// Runs `run` in the runtime of this core (states written outside a component).
    pub(crate) fn run_in<T>(&self, run: impl FnOnce() -> T) -> T {
        self.runner.run_in(run)
    }

    // ----- input

    fn physical_point(&self, x: f32, y: f32) -> CursorPoint {
        CursorPoint::new(f64::from(x) * self.scale, f64::from(y) * self.scale)
    }

    /// Measures `event` against the tree as it is and queues the result for the next [`pump`](Self::pump).
    ///
    /// What the earlier events measured is delivered first. The measuring reads the nodes' pressed and hovered
    /// state, which delivery writes: a press and its release sent in one turn of the host, with no tick between,
    /// would otherwise be measured against a state that has not seen the press, and the release would not be a
    /// click (a button is pressed when it is released over a node that was pressed).
    pub(crate) fn send(&mut self, event: PlatformEvent) {
        if self.orphaned() {
            return;
        }
        if self.pending {
            // A move that follows a move replaces it: only where the pointer is now matters, and a pointer crossing the surface
            // would otherwise fill the list.
            let moved = |event: &PlatformEvent| {
                matches!(
                    event,
                    PlatformEvent::Mouse {
                        name: MouseEventName::MouseMove,
                        ..
                    }
                )
            };
            if moved(&event) && self.held.last().is_some_and(moved) {
                self.held.pop();
            }
            if self.held.len() < HELD_EVENTS {
                self.held.push(event);
            }
            return;
        }
        if self.process_chunks() {
            self.activity = true;
        }
        self.input_pending = true;
        let processed = EventsMeasurerAdapter {
            tree: &mut self.tree.borrow_mut(),
            scale_factor: self.scale,
        }
        .run(
            &mut vec![event],
            &mut self.nodes_state,
            self.accessibility.focused_node_id(),
        );
        let _ = self
            .events_sender
            .unbounded_send(EventsChunk::Processed(processed));
    }

    pub(crate) fn pointer_moved(&mut self, x: f32, y: f32) {
        let cursor = self.physical_point(x, y);
        self.pointer = Some(cursor);
        self.send(PlatformEvent::Mouse {
            name: MouseEventName::MouseMove,
            cursor,
            button: None,
        });
    }

    pub(crate) fn pointer_button(&mut self, x: f32, y: f32, button: MouseButton, pressed: bool) {
        let cursor = self.physical_point(x, y);
        self.pointer = Some(cursor);
        if pressed {
            self.platform
                .navigation_mode
                .set_if_modified(NavigationMode::NotKeyboard);
        }
        self.send(PlatformEvent::Mouse {
            name: if pressed {
                MouseEventName::MouseDown
            } else {
                MouseEventName::MouseUp
            },
            cursor,
            button: Some(button),
        });
    }

    pub(crate) fn pointer_left(&mut self) {
        let cursor = self.pointer.take().unwrap_or_default();
        self.send(PlatformEvent::PointerExit { cursor });
    }

    /// A wheel or touchpad event at the pointer: `dx` and `dy` are in notches for `Line` and in
    /// logical pixels for `Pixel`, with winit's signs.
    pub(crate) fn scroll(
        &mut self,
        x: f32,
        y: f32,
        dx: f64,
        dy: f64,
        source: WheelSource,
        phase: WheelPhase,
    ) {
        let cursor = self.physical_point(x, y);
        self.pointer = Some(cursor);
        let (dx, dy) = match source {
            // A notch is a logical distance; a touchpad's delta is in physical pixels, which
            // Freya divides by the scale again.
            WheelSource::Line => (
                dx * freya_core::bingux_input::wheel_step(),
                dy * freya_core::bingux_input::wheel_step(),
            ),
            _ => {
                let factor = freya_core::bingux_input::touchpad_factor() * self.scale;
                (dx * factor, dy * factor)
            }
        };
        let outer = freya_core::events::data::set_current_wheel_phase(phase);
        self.send(PlatformEvent::Wheel {
            name: WheelEventName::Wheel,
            scroll: (dx, dy).into(),
            cursor,
            source,
        });
        freya_core::events::data::set_current_wheel_phase(outer);
        self.refresh_hover = true;
    }

    pub(crate) fn touch(&mut self, id: u64, x: f32, y: f32, phase: TouchPhase) {
        let location = self.physical_point(x, y);
        self.pointer = Some(location);
        if phase == TouchPhase::Started {
            self.platform
                .navigation_mode
                .set_if_modified(NavigationMode::NotKeyboard);
        }
        let name = match phase {
            TouchPhase::Started => TouchEventName::TouchStart,
            TouchPhase::Moved => TouchEventName::TouchMove,
            TouchPhase::Ended => TouchEventName::TouchEnd,
            TouchPhase::Cancelled => TouchEventName::TouchCancel,
        };
        self.send(PlatformEvent::Touch {
            name,
            location,
            finger_id: id,
            phase,
            force: None,
        });
    }

    pub(crate) fn key(&mut self, down: bool, key: Key, code: Code, modifiers: Modifiers) {
        freya_core::bingux_input::set_live_modifiers(modifiers);
        self.pressed_keys.retain(|(_, pressed)| *pressed != code);
        if down {
            self.pressed_keys.push((key.clone(), code));
        }
        self.send(PlatformEvent::Keyboard {
            name: if down {
                KeyboardEventName::KeyDown
            } else {
                KeyboardEventName::KeyUp
            },
            key,
            code,
            modifiers,
        });
    }

    /// The root has or lost the keyboard. Keys released while another surface had it are never
    /// heard of, so losing it releases the ones held.
    pub(crate) fn set_focused(&mut self, focused: bool) {
        if !focused {
            let modifiers = freya_core::bingux_input::live_modifiers();
            freya_core::bingux_input::set_live_modifiers(Modifiers::empty());
            let released: Vec<_> = std::mem::take(&mut self.pressed_keys);
            for (key, code) in released {
                self.send(PlatformEvent::Keyboard {
                    name: KeyboardEventName::KeyUp,
                    key,
                    code,
                    modifiers,
                });
            }
        }
        self.input_pending = true;
    }

    // ----- running

    /// Polls tasks and events, applies what changed to the tree and lays it out. Returns whether
    /// there was anything to do.
    pub(crate) fn pump(&mut self) -> bool {
        if self.orphaned() || !self.fonts_ready() {
            return false;
        }
        let mut activity = self.pump_once();
        if !self.held.is_empty() {
            // The tree exists now: what was typed or pressed while it did not goes to it, with the focus it has taken.
            for event in std::mem::take(&mut self.held) {
                self.send(event);
            }
            activity |= self.pump_once();
        }
        activity
    }

    fn pump_once(&mut self) -> bool {
        {
            // The host is turning: what this turn does to the runner's channel needs no wake.
            let _quiet = Muted::new(&self.wake);
            // A ready task or dirty scope ends the wait at once, which is what `sync_and_update` is for.
            let began = std::time::Instant::now();
            let _ = self.poll_wait();
            super::pump_stage(4, began);
            self.settle_passes();
            if std::mem::take(&mut self.refresh_hover)
                && let Some(cursor) = self.pointer
            {
                // The content moved under a still pointer: what it is over now is known only once the
                // layout is.
                self.send(PlatformEvent::Mouse {
                    name: MouseEventName::MouseMove,
                    cursor,
                    button: None,
                });
                self.settle_passes();
            }
        }
        self.park();
        if self.link.redraw.take() {
            self.render_needed = true;
            self.reason = self.reason.max(Reason::Asked);
            self.activity = true;
        }
        if self.link.repaint.take() {
            self.render_needed = true;
            self.reason = Reason::Whole;
            self.activity = true;
        }
        self.input_pending = false;
        std::mem::take(&mut self.activity)
    }

    /// Whether the text engine this core draws with is complete. A root mounted while the process's warm-up was still running has
    /// built nothing; the first look after the warm-up ends takes its fonts and asks for its first frame.
    fn fonts_ready(&mut self) -> bool {
        if !self.pending {
            return true;
        }
        let began = Instant::now();
        if !complete_shared_fonts() {
            return false;
        }
        self.fonts.take_shared();
        let collection = self.fonts.collection.clone();
        self.runner.provide_root_context(move || collection);
        super::pump_stage(8, began);
        self.pending = false;
        self.render_needed = true;
        self.input_pending = true;
        self.activity = true;
        true
    }

    /// Polls the runner's wait once, with a waker that calls the host's wake-up. Pending means the runner has nothing
    /// queued and keeps that waker: the next message its channel receives (a task that became ready on any thread, a
    /// state written by another root) calls it, once. Ready means there is something to run.
    fn poll_wait(&mut self) -> std::task::Poll<()> {
        let waker = Waker::from(self.wake.clone());
        let mut cx = Context::from_waker(&waker);
        let mut wait = std::pin::pin!(self.runner.handle_events());
        wait.as_mut().poll(&mut cx)
    }

    /// Ends a turn with the host able to hear of the next thing that happens: either the runner holds the host's waker,
    /// or it has work queued and [`next_frame_due`](Self::next_frame_due) says when to come back for it.
    ///
    /// The waker is the runner's only way to reach the host, and a message takes it (it is called once). A turn that
    /// ends with a message queued, or that leaves no waker because its last poll found work, would otherwise leave a
    /// host that sleeps until it is woken with no reason to turn again: a motion that started in it stops after a frame.
    fn park(&mut self) {
        for _ in 0..PARK_ROUNDS {
            let began = std::time::Instant::now();
            let pending = self.poll_wait().is_pending();
            super::pump_stage(4, began);
            if pending {
                self.work_pending = false;
                return;
            }
            let _quiet = Muted::new(&self.wake);
            self.settle_passes();
        }
        self.work_pending = true;
    }

    /// Pass after pass until nothing more changes: a layout can send events, and an event can
    /// change what is laid out.
    fn settle_passes(&mut self) {
        for _ in 0..6 {
            let mut busy = self.process_focus();
            let began = std::time::Instant::now();
            busy |= self.process_chunks();
            super::pump_stage(5, began);
            let began = std::time::Instant::now();
            self.runner.handle_events_immediately();
            super::pump_stage(4, began);
            let began = std::time::Instant::now();
            let mutations = self.runner.sync_and_update();
            super::pump_stage(0, began);
            let empty = mutations.is_empty();
            let scale = self.scale as f32;
            let began = std::time::Instant::now();
            let result = self
                .runner
                .run_in(|| self.tree.borrow_mut().apply_mutations(mutations, scale));
            super::pump_stage(1, began);
            if result.needs_render {
                self.render_needed = true;
            }
            self.activity |= busy || !empty || result.needs_render;
            if let Some(strategy) = result.auto_focus {
                self.link.focus.borrow_mut().replace(strategy);
                busy = true;
            }
            let began = std::time::Instant::now();
            if self.fonts.catch_up() {
                let mut tree = self.tree.borrow_mut();
                tree.layout.reset();
                tree.text_cache.reset();
                self.render_needed = true;
            }
            super::pump_stage(2, began);
            let began = std::time::Instant::now();
            self.measure();
            super::pump_stage(3, began);
            let began = std::time::Instant::now();
            self.commit_accessibility();
            super::pump_stage(6, began);
            if empty && !busy && !result.needs_render {
                break;
            }
        }
    }

    fn process_focus(&mut self) -> bool {
        let Some(strategy) = self.link.focus.borrow_mut().take() else {
            return false;
        };
        self.tree
            .borrow_mut()
            .accessibility_diff
            .request_focus(strategy);
        true
    }

    fn process_chunks(&mut self) -> bool {
        let mut any = false;
        while let Ok(chunk) = self.events_receiver.try_recv() {
            any = true;
            match chunk {
                EventsChunk::Processed(processed) => {
                    EventsExecutorAdapter {
                        runner: &mut self.runner,
                    }
                    .run(&mut self.nodes_state, processed);
                }
                EventsChunk::Batch(events) => {
                    for event in events {
                        self.runner.handle_event(
                            event.node_id,
                            event.name,
                            event.data,
                            event.bubbles,
                        );
                    }
                }
            }
        }
        any
    }

    fn measure(&mut self) {
        let started = freya_core::bingux_frame::enabled().then(Instant::now);
        let size = self.physical();
        self.tree.borrow_mut().measure_layout(
            size,
            &mut self.fonts.collection,
            &self.fonts.manager,
            &self.events_sender,
            &mut self.nodes_state,
            self.scale,
            &self.fonts.default,
        );
        if let Some(started) = started {
            freya_core::bingux_frame::record(
                freya_core::bingux_frame::Stage::Layout,
                started.elapsed(),
            );
        }
    }

    fn commit_accessibility(&mut self) {
        let update = self.accessibility.process_updates(
            &mut self.tree.borrow_mut(),
            &self.events_sender,
            "",
        );
        self.platform
            .focused_accessibility_id
            .set_if_modified(update.focus);
        let Some(node_id) = self.accessibility.focused_node_id() else {
            return;
        };
        let tree = self.tree.borrow();
        if let Some(layout_node) = tree.layout.get(&node_id) {
            self.platform.focused_accessibility_node.set_if_modified(
                AccessibilityTree::create_node(node_id, layout_node, &tree, ""),
            );
        }
    }

    // ----- frames

    /// A frame has something to show, or input is waiting to be processed.
    pub(crate) fn frame_wanted(&self) -> bool {
        !self.pending && (self.render_needed || self.input_pending || self.link.redraw.get())
    }

    /// When the next turn of the host is due without a wake: now, or the end of the frame interval since the last frame,
    /// while a frame is wanted; and the end of the interval since the last turn or frame while tasks are ready that
    /// [`pump`](Core::pump) has not run (the animations the last frame let step). `None` while nothing is: then only a
    /// wake brings the next turn.
    pub(crate) fn next_frame_due(&self) -> Option<Instant> {
        if self.orphaned() || self.pending {
            return None;
        }
        if self.progress.is_some() {
            return Some(self.clock);
        }
        if self.frame_wanted() {
            Some(self.last_render.map_or(self.clock, |last| last + FRAME))
        } else if self.work_pending {
            let since = self
                .last_render
                .map_or(self.clock, |last| last.max(self.clock));
            Some(since + FRAME)
        } else {
            None
        }
    }

    /// Paints the tree into `pixels` (premultiplied RGBA8, `width * 4` bytes a row) and returns
    /// the rectangles that differ from the last frame. Nothing is painted, and `pixels` is not
    /// touched, while nothing changed.
    pub(crate) fn render(&mut self, pixels: &mut [u8]) -> Vec<[u32; 4]> {
        if self.orphaned() || !self.fonts_ready() {
            return Vec::new();
        }
        // Input or a resize the host has not ticked yet is in this frame.
        if self.input_pending {
            self.pump();
        }
        let (width, height) = self.pixel_size();
        let (w, h) = (width as usize, height as usize);
        assert!(
            pixels.len() >= w * h * 4,
            "embed: the buffer holds {} bytes, a {width}x{height} frame needs {}",
            pixels.len(),
            w * h * 4
        );
        if !self.render_needed && !self.full_damage {
            return Vec::new();
        }
        self.render_needed = false;
        let pixels = &mut pixels[..w * h * 4];

        let started = freya_core::bingux_frame::enabled().then(Instant::now);
        // A whole paint that the last call left unfinished goes on, unless the picture it was painting has been given up (the
        // host lost the buffer, or the size changed).
        let unfinished = self
            .progress
            .take()
            .filter(|progress| !self.full_damage && progress.size == (width, height));
        let mut full = match &unfinished {
            Some(progress) => progress.full,
            None => std::mem::take(&mut self.full_damage),
        };
        let reason = std::mem::take(&mut self.reason);
        // What the tree paints now, against what the buffer holds from the last frame: only what differs is painted again.
        // Without a record of the last frame, with another size or scale, or on a host's say, the whole tree is.
        let frame = [0, 0, width as i32, height as i32];
        let mut compared = false;
        let resumed = unfinished.is_some();
        let mut resumes = 0;
        let mut carried: Vec<PaintBox> = Vec::new();
        let (mut record, mut plan) = if let Some(progress) = unfinished {
            let Progress {
                record,
                painted,
                left,
                resumes: taken,
                ..
            } = self.resume(progress, &frame, reason);
            carried = painted;
            resumes = taken;
            (Some(record), PaintDamage::Boxes(left))
        } else if paint_mode().whole {
            (None, PaintDamage::Whole)
        } else {
            let record = PaintRecord::capture(&self.tree.borrow(), self.scale, self.spare.take());
            let plan = match &self.record {
                Some(last)
                    if !full && reason != Reason::Whole && self.last.len() == pixels.len() =>
                {
                    compared = true;
                    match record.damage_since(last, &frame) {
                        // A frame that was asked for and in which no node differs shows a picture that the tree does not
                        // describe (a view draws what a producer made): nothing says what changed, so all of it is painted.
                        PaintDamage::Boxes(boxes)
                            if reason == Reason::Asked && boxes.is_empty() =>
                        {
                            PaintDamage::Whole
                        }
                        plan => plan,
                    }
                }
                _ => PaintDamage::Whole,
            };
            (Some(record), plan)
        };
        // A whole paint of a large picture is made in bands, a few at a time, when the host asked for it: no turn spends more
        // than its slice on it, and the picture is shown once all of it is painted.
        let mut sliced = resumed;
        if !resumed
            && self.paint_slice.is_some()
            && record.is_some()
            && plan == PaintDamage::Whole
            && w * h >= SLICE_MIN_PIXELS
        {
            plan = PaintDamage::Boxes(bands_of(width, height));
            sliced = true;
        }
        if let Some(started) = started {
            freya_core::bingux_frame::record(
                freya_core::bingux_frame::Stage::Plan,
                started.elapsed(),
            );
        }
        let boxes: Option<&[PaintBox]> = match &plan {
            PaintDamage::Whole => None,
            PaintDamage::Boxes(boxes) => Some(boxes),
        };
        #[cfg(feature = "testing")]
        {
            self.last_was_whole = !compared;
        }
        #[cfg(not(feature = "testing"))]
        let _ = compared;
        // A paint that has been taken up [`MAX_RESUMES`] times is finished in this turn, whatever the slice: a tree that changes
        // in the parts that are painted on every frame would otherwise hand every slice to its own repaints and never finish.
        let until = (sliced && resumes < MAX_RESUMES)
            .then(|| self.paint_slice.map(|slice| thread_cpu() + slice))
            .flatten();
        let Some(painted) =
            self.paint_until(pixels, (width, height), record.as_ref(), boxes, until)
        else {
            // Nothing of this frame was painted, and what the buffer holds is not what the record says: the next frame paints the
            // whole tree and reports all of the buffer.
            self.full_damage = true;
            self.spare = record;
            return Vec::new();
        };
        if sliced
            && let Some(boxes) = boxes
            && painted < boxes.len()
        {
            // Out of its slice: the rest is painted by the next call, from the tree as it is then.
            let (done, left) = boxes.split_at(painted);
            carried.extend_from_slice(done);
            let left = left.to_vec();
            if let Some(record) = record.take() {
                self.progress = Some(Progress {
                    record,
                    painted: carried,
                    left,
                    full,
                    size: (width, height),
                    resumes,
                });
            }
            self.render_needed = true;
            return Vec::new();
        }
        if let Some(boxes) = boxes
            && self.check
        {
            let began = thread_cpu();
            let found = self.difference(pixels, (width, height), record.as_ref(), boxes);
            CHECK_TIME.with(|spent| spent.set(spent.get() + thread_cpu().saturating_sub(began)));
            if let Some((message, whole)) = found {
                if paint_check_is_strict() {
                    panic!("{message}");
                }
                note(message);
                // The picture is repaired: the whole of it is new to the host.
                pixels.copy_from_slice(&whole);
                full = true;
            }
        }
        if let Some(started) = started {
            freya_core::bingux_frame::record(
                freya_core::bingux_frame::Stage::Render,
                started.elapsed(),
            );
        }
        // Animations and loads that waited for a frame go on. The tasks this makes ready are the root's own, and
        // the host knows it just drew: the frame clock, not a wake, brings the next turn (see `next_frame_due`),
        // or an animation would step as fast as frames can be drawn.
        {
            let _quiet = Muted::new(&self.wake);
            self.ticker.notify();
        }
        self.work_pending = self.runner.has_pending_work();
        self.last_render = Some(Instant::now());

        let compare_started = freya_core::bingux_frame::enabled().then(Instant::now);
        let damage = match boxes {
            Some(boxes) if !full && !sliced => {
                super::damage::compare_within(&mut self.last, pixels, w, h, boxes)
            }
            _ => super::damage::compare(&mut self.last, pixels, w, h, full),
        };
        #[cfg(feature = "testing")]
        {
            self.repainted = boxes.filter(|_| !sliced).map(<[PaintBox]>::to_vec);
        }
        self.spare = std::mem::replace(&mut self.record, record);
        if let Some(started) = compare_started {
            freya_core::bingux_frame::record(
                freya_core::bingux_frame::Stage::Present,
                started.elapsed(),
            );
        }
        damage
    }

    /// Why the last frame painted what it did (tests): the nodes that differed from the frame before, and how. See
    /// [`PaintRecord::explain`]. It is worked out here, from the records of the last two frames, and not by every frame.
    #[cfg(feature = "testing")]
    pub(super) fn repaint_report(&self) -> String {
        match (&self.record, &self.spare) {
            (Some(now), Some(last)) if !self.last_was_whole => {
                let (width, height) = self.pixel_size();
                now.explain(last, &[0, 0, width as i32, height as i32])
            }
            _ => "the whole tree".to_owned(),
        }
    }

    /// Paints `record`'s tree into `pixels`: all of it, or the `boxes` of it over what the buffer holds. A box is painted in a
    /// buffer of its own, by every node that can draw in it and whole, and only the box is copied into `pixels`: a node that a
    /// clip cut at the box's edge would be rasterised a level or two differently from one that is not. False when the buffer
    /// cannot be drawn into.
    fn paint(
        &mut self,
        pixels: &mut [u8],
        size: (u32, u32),
        record: Option<&PaintRecord>,
        boxes: Option<&[PaintBox]>,
    ) -> bool {
        self.paint_until(pixels, size, record, boxes, None)
            .is_some()
    }

    /// [`paint`](Self::paint), but with `until` (a reading of the thread's CPU clock) it stops after the box that passes it, with
    /// boxes left. How many boxes were painted, or `None` when the buffer cannot be drawn into; a paint of all of the tree has no
    /// boxes, and says none.
    fn paint_until(
        &mut self,
        pixels: &mut [u8],
        size: (u32, u32),
        record: Option<&PaintRecord>,
        boxes: Option<&[PaintBox]>,
        until: Option<std::time::Duration>,
    ) -> Option<usize> {
        let (Some(record), Some(boxes)) = (record, boxes) else {
            return self.paint_on(pixels, size, None).then_some(0);
        };
        // A zeroed allocation takes its pages from the system as they are first written: a part painted in a large buffer
        // costs the pages of the part, not a fill of the whole. A frame of another size drops the old buffer for a new one.
        if self.scratch.len() != pixels.len() {
            self.scratch = vec![0; pixels.len()];
        }
        let mut scratch = std::mem::take(&mut self.scratch);
        let columns = size.0 as usize;
        let mut painted = true;
        let mut count = 0;
        // One box at a time and copied at once: a node that reaches two boxes is painted whole in each pass, over what the pass
        // before left in the buffer.
        for part in boxes {
            painted &= self.paint_on(&mut scratch, size, Some((record, *part)));
            let &[left, top, right, bottom] = part;
            for row in top as usize..bottom as usize {
                let (from, to) = (
                    (row * columns + left as usize) * 4,
                    (row * columns + right as usize) * 4,
                );
                pixels[from..to].copy_from_slice(&scratch[from..to]);
            }
            count += 1;
            if until.is_some_and(|until| thread_cpu() >= until) {
                break;
            }
        }
        self.scratch = scratch;
        painted.then_some(count)
    }

    /// Takes up a whole paint the last call left unfinished. The tree may have changed since the bands that are painted: what
    /// differs from the tree they were painted from is painted again where a band has been painted, then come the bands that
    /// are left. A `reason` that says the tree does not describe the picture (a view's picture changed, or a redraw in which no
    /// node differs) starts the bands again, as the same reason would have the whole paint of a finished picture. The paint,
    /// with the record of the tree as it is now.
    fn resume(&mut self, progress: Progress, frame: &PaintBox, reason: Reason) -> Progress {
        let now = PaintRecord::capture(&self.tree.borrow(), self.scale, self.spare.take());
        let Progress {
            record,
            painted,
            left,
            full,
            size,
            resumes,
        } = progress;
        let (painted, left) = match now.damage_since(&record, frame) {
            _ if reason == Reason::Whole => (Vec::new(), bands_of(size.0, size.1)),
            PaintDamage::Boxes(changed) if reason == Reason::Asked && changed.is_empty() => {
                (Vec::new(), bands_of(size.0, size.1))
            }
            PaintDamage::Boxes(changed) => {
                let mut again: Vec<PaintBox> = changed
                    .into_iter()
                    .filter(|changed| {
                        painted.iter().any(|part| {
                            changed[0] < part[2]
                                && part[0] < changed[2]
                                && changed[1] < part[3]
                                && part[1] < changed[3]
                        })
                    })
                    .collect();
                again.extend(left);
                (painted, again)
            }
            PaintDamage::Whole => (Vec::new(), bands_of(size.0, size.1)),
        };
        self.spare = Some(record);
        Progress {
            record: now,
            painted,
            left,
            full,
            size,
            resumes: resumes + 1,
        }
    }

    /// [`paint`](Self::paint) into one buffer, as the pipeline draws: the whole tree, or `part`, a box of `record`'s tree.
    fn paint_on(
        &mut self,
        pixels: &mut [u8],
        (width, height): (u32, u32),
        part: Option<(&PaintRecord, PaintBox)>,
    ) -> bool {
        let info = ImageInfo::new(
            (width as i32, height as i32),
            ColorType::RGBA8888,
            AlphaType::Premul,
            None,
        );
        let Some(mut surface) = wrap_pixels(
            &info,
            pixels,
            Some(width as usize * 4),
            surface_props().as_ref(),
        ) else {
            note(format!(
                "[embed] could not wrap the buffer ({width}x{height}) as a surface"
            ));
            return false;
        };
        let tree = self.tree.borrow();
        RenderPipeline {
            font_collection: &mut self.fonts.collection,
            font_manager: &self.fonts.manager,
            tree: &tree,
            canvas: surface.canvas(),
            scale_factor: self.scale,
            background: self.clear,
        }
        .render_within(part);
        true
    }

    /// Every frame that is painted in parts is also painted whole, and the two are compared: a difference is said on stderr and
    /// the whole painting is shown. Costs a second paint of every frame: for a session that looks for a node whose picture the
    /// damage does not account for (`BINGUX_UI_PAINT_CHECK=1` sets it for every root).
    pub(crate) fn set_paint_check(&mut self, on: bool) {
        self.check = on;
    }

    /// Gives back the memory only a frame painted in parts needs: a root that is kept for later is not painting.
    pub(crate) fn release_scratch(&mut self) {
        self.scratch = Vec::new();
    }

    /// Lets a frame that paints the whole tree of a large picture take as long as `slice` of the thread's CPU time, and leaves the
    /// rest of it to the next [`render`](Self::render) (`None`: a frame is painted at once). The picture is reported when all
    /// of it is painted.
    pub(crate) fn set_paint_slice(&mut self, slice: Option<std::time::Duration>) {
        self.paint_slice = slice;
        if slice.is_none() && self.progress.take().is_some() {
            self.invalidate();
        }
    }

    /// Whether a whole paint is part way done: the next [`render`](Self::render) goes on with it, and the host is to ask for one
    /// without waiting for a change.
    pub(crate) fn painting(&self) -> bool {
        self.progress.is_some()
    }

    /// Paints the whole tree anew and compares it with `pixels`, which was painted in `boxes`: what differs, and the whole
    /// painting, or `None` when they are the same.
    fn difference(
        &mut self,
        pixels: &[u8],
        size: (u32, u32),
        record: Option<&PaintRecord>,
        boxes: &[PaintBox],
    ) -> Option<(String, Vec<u8>)> {
        let mut whole = vec![0_u8; pixels.len()];
        if !self.paint(&mut whole, size, record, None) {
            return None;
        }
        // One comparison of the slices first: it is the common case, and a debug build is slow at going over a megabyte by byte.
        if pixels == whole.as_slice() {
            return None;
        }
        let first = pixels.iter().zip(&whole).position(|(a, b)| a != b)?;
        let count = pixels.iter().zip(&whole).filter(|(a, b)| a != b).count();
        let (x, y) = ((first / 4) % size.0 as usize, (first / 4) / size.0 as usize);
        let (got, want) = (&pixels[first / 4 * 4..][..4], &whole[first / 4 * 4..][..4]);
        let nodes =
            record.map_or_else(String::new, |record| record.describe_at(x as i32, y as i32));
        // The same painting by way of the scratch buffer, with the whole frame as the one box: if it differs from the whole
        // paint, the way a part is painted is wrong, and if not, the nodes chosen for the part were.
        let mut trial = vec![0_u8; pixels.len()];
        let frame = [[0, 0, size.0 as i32, size.1 as i32]];
        let by_scratch = self.paint(&mut trial, size, record, Some(&frame)) && trial == whole;
        let message = format!(
            "[embed] a repaint of part of the picture differs from a repaint of all of it: {count} bytes, the first at ({x}, {y}) of {}x{} ({got:?}, a whole paint {want:?}), painted in {boxes:?}; the whole frame as a part gives the whole paint: {by_scratch}; the nodes that draw there:{nodes}",
            size.0, size.1,
        );
        Some((message, whole))
    }

    /// Whether the picture of the tree as it is differs from what `pixels` shows once nothing is painted in it: what a repaint
    /// that missed every changed node leaves (tests: the check must see it).
    #[cfg(test)]
    pub(super) fn a_skipped_paint_is_seen(&mut self, pixels: &[u8]) -> bool {
        let size = self.pixel_size();
        let record = PaintRecord::capture(&self.tree.borrow(), self.scale, None);
        self.difference(pixels, size, Some(&record), &[]).is_some()
    }

    /// The text of every label and paragraph of the tree (tests).
    #[cfg(test)]
    pub(crate) fn labels(&self) -> Vec<String> {
        let tree = self.tree.borrow();
        let mut found = Vec::new();
        tree.traverse_depth(|id| {
            let Some(element) = tree.elements.get(&id) else {
                return;
            };
            if let Some(label) = Label::try_downcast(element.as_ref()) {
                found.push(label.text.to_string());
            } else if let Some(paragraph) = Paragraph::try_downcast(element.as_ref()) {
                found.push(
                    paragraph
                        .spans
                        .iter()
                        .map(|span| span.text.to_string())
                        .collect(),
                );
            }
        });
        found
    }

    /// Each label and paragraph of the tree with the font size it draws at, in logical pixels, as a
    /// whole number the way the engine takes it (tests).
    #[cfg(test)]
    pub(crate) fn text_sizes(&self) -> Vec<(String, i32)> {
        let tree = self.tree.borrow();
        let mut found = Vec::new();
        tree.traverse_depth(|id| {
            let Some(element) = tree.elements.get(&id) else {
                return;
            };
            if let Some(label) = Label::try_downcast(element.as_ref()) {
                let size = label.text_style_data.font_size.map_or(0, |size| *size);
                found.push((label.text.to_string(), size));
            } else if let Some(paragraph) = Paragraph::try_downcast(element.as_ref()) {
                for span in &paragraph.spans {
                    let size = span
                        .text_style_data
                        .font_size
                        .or(paragraph.text_style_data.font_size)
                        .map_or(0, |size| *size);
                    found.push((span.text.to_string(), size));
                }
            }
        });
        found
    }

    // ----- state the host reads

    pub(crate) fn cursor(&self) -> (CursorIcon, bool) {
        let tree = self.tree.borrow();
        (
            tree.cursor_icon(&self.nodes_state),
            tree.cursor_visible(&self.nodes_state),
        )
    }

    /// The components of the tree named `name` ([`ComponentName::component`](crate::component::ComponentName::component)): each
    /// one's layout area in logical pixels of the root and its accessible label, top to bottom and left to right.
    pub(crate) fn components(&self, name: &str) -> Vec<(Area, String)> {
        let tree = self.tree.borrow();
        let scale = self.scale as f32;
        let mut found: Vec<(Area, String)> = tree
            .elements
            .iter()
            .filter_map(|(id, element)| {
                let data = element.accessibility();
                if data.builder.class_name() != Some(name) {
                    return None;
                }
                let area = tree.layout.get(id)?.area;
                let label = data.builder.label().unwrap_or_default().to_owned();
                let min = area.origin;
                Some((
                    Area::new(
                        Point2D::new(min.x / scale, min.y / scale),
                        Size2D::new(area.size.width / scale, area.size.height / scale),
                    ),
                    label,
                ))
            })
            .collect();
        found.sort_by(|(a, _), (b, _)| {
            a.min_y()
                .total_cmp(&b.min_y())
                .then(a.min_x().total_cmp(&b.min_x()))
        });
        found
    }

    pub(crate) fn focused_role(&self) -> Role {
        self.platform.focused_accessibility_node.peek().role()
    }

    /// The accessible name of the control that has the keyboard focus, for a test of which control a key move landed on.
    #[cfg(all(test, feature = "testing"))]
    pub(crate) fn focused_label(&self) -> String {
        self.platform
            .focused_accessibility_node
            .peek()
            .label()
            .unwrap_or_default()
            .to_owned()
    }
}

/// The surface properties of a window's own software surface, so text is drawn with the same
/// contrast and gamma in a window and in a buffer.
fn surface_props() -> Option<SurfaceProps> {
    #[cfg(target_os = "linux")]
    {
        Some(SurfaceProps::new_with_text_properties(
            SurfacePropsFlags::default(),
            PixelGeometry::Unknown,
            0.2,
            1.0,
        ))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (PixelGeometry::Unknown, SurfacePropsFlags::default());
        None
    }
}

/// The width of `text` laid out with this thread's shared collection, for the tests of the typefaces.
#[cfg(test)]
pub(super) fn shared_text_width(text: &str) -> f32 {
    use freya::engine::prelude::{ParagraphBuilder, ParagraphStyle, TextStyle as SkTextStyle};
    SHARED_FONTS.with_borrow(|slot| {
        let shared = slot.as_ref().expect("the thread's fonts exist");
        let mut style = SkTextStyle::new();
        style.set_font_size(14.0);
        style.set_font_families(&shared.default);
        let mut paragraph_style = ParagraphStyle::new();
        paragraph_style.set_text_style(&style);
        let mut builder = ParagraphBuilder::new(&paragraph_style, shared.collection.clone());
        builder.push_style(&style);
        builder.add_text(text);
        let mut paragraph = builder.build();
        paragraph.layout(f32::MAX);
        paragraph.longest_line()
    })
}

#[cfg(test)]
mod note_tests {
    use super::*;

    #[test]
    fn the_notes_are_taken_once_oldest_first_and_only_so_many_are_kept() {
        // Other tests of the process may add a note of their own: only this test's lines are looked at.
        let _ = take_notes();
        for number in 0..NOTES_KEPT + 5 {
            note(format!("note-test {number}"));
        }
        let taken: Vec<String> = take_notes()
            .into_iter()
            .filter(|text| text.starts_with("note-test "))
            .collect();
        assert!(!taken.is_empty() && taken.len() <= NOTES_KEPT);
        assert_eq!(taken[0], "note-test 0", "the first of a run is kept");
        let numbers: Vec<usize> = taken
            .iter()
            .filter_map(|text| text.strip_prefix("note-test ")?.parse().ok())
            .collect();
        assert!(
            numbers.windows(2).all(|pair| pair[0] < pair[1]),
            "oldest first: {numbers:?}"
        );
        assert!(
            !take_notes()
                .iter()
                .any(|text| text.starts_with("note-test ")),
            "taking empties the queue"
        );
    }
}
