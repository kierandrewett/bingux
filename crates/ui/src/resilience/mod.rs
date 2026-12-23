//! Panics are never fatal.
//!
//! Upstream Freya lets a panic in a component, a handler, an effect or a task
//! unwind into winit, which aborts the process: one hook out of order and the
//! whole window is gone. In Bingux apps every place that runs app code catches
//! the panic instead (the patched `freya-core`, see `vendor/README.md`)
//! and one of these happens:
//!
//! | What panicked | What happens |
//! |---|---|
//! | A component's `render` (any descendant of a boundary) | The nearest [`ErrorBoundary`] replaces its content with an error card (message, component path, Retry, Copy details). Retry mounts the content again in a new scope with fresh hook state. The rest of the window keeps running. |
//! | An event handler, an effect, a spawned task, a `use_drop` callback | The work is abandoned, the window shows a toast with Copy details, the effect keeps listening. |
//! | A worker thread (`spawn_blocking`, `spawn_detached`) | The pool survives, the failure is recorded and the window shows a toast. |
//! | The renderer or the runner itself | The window is laid out and rebuilt from the components' state on the next event. |
//! | Out of memory, a graphics driver that cannot be rebuilt, the framework failing five times in three seconds | The app starts a fresh copy of itself at the same location, once, and says why. |
//!
//! Boundaries exist by construction: around the window's root
//! ([`Application::run`](crate::app::Application::run)), every page, every
//! popup and sheet body and every dialog body. An app adds its own
//! with [`error_boundary`] around a part that may fail alone.
//!
//! Every failure is written to stderr with the component path and the panic
//! location (and a backtrace when `RUST_BACKTRACE` asks for one) and kept in a
//! ring buffer: [`recent_errors`], [`report_text`] and the inspector's
//! Performance tab read it.

mod boundary;
mod log;
#[cfg(feature = "winit")]
mod relaunch;
#[cfg(all(test, feature = "testing"))]
mod tests;

use std::sync::Once;

pub use boundary::{ErrorBoundary, Look, error_boundary, error_boundary_with};
pub use log::{
    ErrorRecord, clear_errors, display_path, error_count, recent_errors, report_text, short_name,
};

pub(crate) use boundary::window_boundary;
#[cfg(feature = "winit")]
pub(crate) use relaunch::note_location;

#[cfg(feature = "winit")]
use freya::prelude::*;

/// Install the panic hook and the failure observer for this process. Idempotent.
/// [`Application::run`](crate::app::Application::run) and the headless
/// [`snapshot`](crate::snapshot) harness call it; a program that builds its
/// own runner calls it first.
pub fn install() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        freya_core::guard::install_panic_hook();
        freya_core::guard::set_observer(log::record);
    });
}

/// [`install`], plus what only an application that owns its process needs: the
/// relaunch on an unrecoverable failure, its plan and its `SIGABRT` handler. A
/// window hosted inside another process never restarts that process. Call
/// before any other thread starts.
#[cfg(feature = "winit")]
pub(crate) fn install_for_app() {
    install();
    freya_core::guard::set_unrecoverable_handler(|failure| {
        relaunch::relaunch(failure);
    });
    relaunch::install();
}

/// The window's task for what happens off the UI thread: it shows the toast
/// for a worker thread's failure, and one for why this copy of the app was
/// restarted. Call from the window root; it uses a hook.
#[cfg(feature = "winit")]
pub(crate) fn use_window_notices() {
    use_hook(|| {
        let restarted = relaunch::take_restart_reason();
        spawn(async move {
            if restarted.is_some() {
                // The window must have drawn once to have somewhere to toast.
                // The reason (the panic's first line) stays in the failure
                // log; the person is told what happened in their words.
                timer(std::time::Duration::from_millis(700)).await;
                toast(crate::tr!("ui-error-restarted"));
            }
            while let Some(record) = log::next_thread_failure().await {
                // The panic message is in the failure log, not in the toast.
                toast(crate::tr!(
                    "ui-error-background",
                    what = log::short_name(&record.component)
                ));
            }
        });
    });
}

#[cfg(feature = "winit")]
fn toast(text: String) {
    if let Some(overlays) = crate::nav::try_router().and_then(|router| router.overlays_handle()) {
        overlays.toast(text);
    }
}
