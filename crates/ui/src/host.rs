//! What a window does that the window system owns, asked of whichever host runs the tree.
//!
//! A bingux-ui tree runs in one of two hosts. In an application window (feature `winit`) the
//! window is a winit window: its title, size, minimise and maximise belong to the compositor
//! through winit. In an [`embed`](crate::embed) root (feature `embed`) there is no window: the
//! host owns a surface and is told what the tree asked for ([`WindowRequest`]). Components
//! never name either; they call [`request`], [`close_window`] and [`set_ime_area`], which find
//! the host of the window they run in.
//!
//! An id belongs to an embed root when the embed registry knows it; any other id is a winit
//! window's. With neither feature the request has nowhere to go and is dropped.

use freya::prelude::*;

/// The id of a window: winit's with the `winit` feature, a plain number without.
#[cfg(feature = "winit")]
pub(crate) type WindowId = freya::winit::window::WindowId;

/// The id of a window: winit's with the `winit` feature, a plain number without.
#[cfg(not(feature = "winit"))]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) struct WindowId(u64);

#[cfg(not(feature = "winit"))]
impl From<u64> for WindowId {
    fn from(id: u64) -> Self {
        Self(id)
    }
}

#[cfg(not(feature = "winit"))]
impl From<WindowId> for u64 {
    fn from(id: WindowId) -> Self {
        id.0
    }
}

/// The window whose component, handler or scoped task is running.
pub(crate) fn window_id() -> WindowId {
    WindowId::from(Platform::get().current_window().id)
}

/// What a tree asks of the window it is in: a change the host makes, not one the tree can.
#[derive(Clone, Debug, PartialEq)]
pub enum WindowRequest {
    /// Show this title (the main window's title; a shell surface may use it as its accessible
    /// name).
    Title(String),
    /// Minimise the window.
    Minimize,
    /// Maximise the window, or restore it when it is maximised.
    ToggleMaximize,
    /// Change the window's size to this many logical pixels.
    Resize { width: f32, height: f32 },
    /// The pointer went down on the window's drag handle (a header bar): start moving it.
    DragMove,
    /// Close the window: its Close button or Ctrl+W, after the guards that ask about unsaved work
    /// have been answered. An embed host takes its surface away.
    Close,
    /// The header bar was double-, middle- or right-clicked away from its controls, at `at` (logical
    /// pixels of the window). A window of the application's own maximises or restores on a double
    /// click, shows the window menu on a right click and does nothing on a middle click; an embed
    /// host decides (a compositor's settings say what each click does).
    Titlebar {
        click: TitlebarClick,
        at: (f32, f32),
    },
}

/// Which click on a header bar a [`WindowRequest::Titlebar`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TitlebarClick {
    /// Two presses of the primary button close together, away from a control.
    Double,
    /// The wheel button.
    Middle,
    /// The secondary button.
    Right,
}

/// Hands `request` to the host of the current window.
pub(crate) fn request(request: WindowRequest) {
    let id = window_id();
    if request == WindowRequest::Close {
        return close_window(id);
    }
    #[cfg(feature = "embed")]
    let request = match crate::embed::deliver(u64::from(id), request) {
        Ok(()) => return,
        Err(request) => request,
    };
    #[cfg(feature = "winit")]
    {
        use freya_winit::WinitPlatformExt as _;
        Platform::get().with_window(id, move |window| match request {
            WindowRequest::Title(title) => window.set_title(&title),
            WindowRequest::Minimize => window.set_minimized(true),
            WindowRequest::ToggleMaximize => window.set_maximized(!window.is_maximized()),
            WindowRequest::Resize { width, height } => {
                let _ = window.request_inner_size(freya::winit::dpi::LogicalSize::new(
                    f64::from(width),
                    f64::from(height),
                ));
            }
            WindowRequest::DragMove => {
                let _ = window.drag_window();
            }
            WindowRequest::Titlebar { click, at } => match click {
                TitlebarClick::Double => window.set_maximized(!window.is_maximized()),
                TitlebarClick::Middle => {}
                TitlebarClick::Right => window.show_window_menu(
                    freya::winit::dpi::LogicalPosition::new(f64::from(at.0), f64::from(at.1)),
                ),
            },
            // Handled above: a close goes through `close_window`.
            WindowRequest::Close => {}
        });
    }
    #[cfg(not(feature = "winit"))]
    let _ = request;
}

/// Closes `window` without asking: an embed root's host is told to take its surface away.
pub(crate) fn close_window(window: WindowId) {
    #[cfg(feature = "embed")]
    if crate::embed::close(u64::from(window)) {
        return;
    }
    #[cfg(feature = "winit")]
    {
        use freya_winit::WinitPlatformExt as _;
        Platform::get().close_window(window);
    }
    #[cfg(not(feature = "winit"))]
    let _ = window;
}

/// Whether the window is maximised or fullscreen. A hook. In an embed root it is what the host last
/// said ([`EmbedRoot::set_maximized`](crate::embed::EmbedRoot::set_maximized)): the host sizes the
/// surface, and a compositor that frames a window knows whether it fills the output.
pub(crate) fn use_maximized() -> State<bool> {
    #[cfg(feature = "embed")]
    if let Some(flags) = crate::embed::window_flags() {
        return flags.maximized;
    }
    #[cfg(feature = "winit")]
    {
        freya::borderless::use_maximized()
    }
    #[cfg(not(feature = "winit"))]
    {
        use_state(|| false)
    }
}

/// Whether the window is the one the user is working in: it has the keyboard. A hook. A window of the
/// application's own follows winit's focus; an embed root follows what the host last said
/// ([`EmbedRoot::set_window_active`](crate::embed::EmbedRoot::set_window_active)), because a surface
/// of the shell is drawn whether or not a window has the keyboard, and a titlebar the compositor frames
/// belongs to a window whose focus only the compositor knows. A header bar dims its title and its
/// window buttons while this is false.
pub(crate) fn use_window_active() -> State<bool> {
    // A picture of an inactive window (a specimen) says so itself.
    if try_consume_context::<crate::shell::InactiveWindow>().is_some() {
        return use_state(|| false);
    }
    #[cfg(feature = "embed")]
    if let Some(flags) = crate::embed::window_flags() {
        return flags.active;
    }
    crate::runtime::window_focus()
}

/// Raises `window` and gives it the keyboard. A window of the host's own (an embed root) has
/// nothing to raise: the compositor decides which surface has the keyboard.
pub(crate) fn focus_window(window: WindowId) {
    #[cfg(feature = "winit")]
    {
        use freya_winit::WinitPlatformExt as _;
        Platform::get().focus_window(window);
    }
    #[cfg(not(feature = "winit"))]
    let _ = window;
}

/// Where the input method's popup goes in `window`: by the caret of a view that draws its own,
/// or back to the whole focused node for `None`.
pub(crate) fn set_ime_area(window: WindowId, area: Option<Area>) {
    #[cfg(feature = "embed")]
    if crate::embed::set_ime_area(u64::from(window), area) {
        return;
    }
    #[cfg(feature = "winit")]
    {
        use freya_winit::WinitPlatformExt as _;
        Platform::get().set_ime_cursor_area(window, area);
    }
    #[cfg(not(feature = "winit"))]
    let _ = (window, area);
}

/// Asks for a frame of `window` that paints its whole tree again. For a view whose picture changes while its tree does not (frames
/// from a producer, a canvas that draws from state of its own): a host that paints only what the tree changed would go on showing
/// the picture it has. An application window paints the whole tree in every frame.
pub(crate) fn request_repaint(window: &PlatformWindow) {
    #[cfg(feature = "embed")]
    crate::embed::repaint(window.id);
    window.request_redraw();
}
