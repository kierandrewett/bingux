//! A bingux-ui root on every output as a `zwlr_layer_shell_v1` surface: the client path for a program that is a screen of its
//! own and not a window, such as the login greeter of a session manager's compositor.
//!
//! [`run`] makes one overlay layer surface per output, anchored to every edge with no exclusive zone (the compositor's other
//! surfaces do not shrink it), draws a root into each with the same renderer a Gnoblin plugin uses
//! ([`EmbedRoot`](crate::embed::EmbedRoot)), and hands the app what it needs, the same way [`session_lock`](crate::session_lock)
//! does:
//!
//! - a root for each output, made by [`LayerApp::root`], redrawn at the output's scale and size as they change, and for an
//!   output that appears later;
//! - the keyboard, first to the app ([`LayerApp::key`], which may keep a key, as a password field does) and then to the root
//!   that has the keyboard focus; the pointer to the root it is over, with the cursor the root asks for;
//! - messages from other threads ([`Poster`]) and timers ([`Control::after`]);
//! - the names of the outputs in the order they came ([`LayerApp::outputs`]). The first takes the keyboard exclusively and the
//!   others take none, so a program with one place to type has one output that receives keys; when the first goes, the next
//!   is promoted.
//!
//! Nothing here owns the session: a client that exits leaves the compositor to show whatever it shows without one. A popup of a
//! layer surface is not composed by every compositor, so a program that needs a menu draws it inside its root.

use std::marker::PhantomData;

use freya::prelude::Element;
use sctk::delegate_layer;
use sctk::reexports::client::globals::GlobalList;
use sctk::reexports::client::protocol::{wl_output, wl_surface};
use sctk::reexports::client::{Connection, QueueHandle};
use sctk::shell::WaylandSurface;
use sctk::shell::wlr_layer::{
    Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
    LayerSurfaceConfigure,
};

use crate::embed::{Appearance, KeyEvent};
pub use crate::output_client::{Control, Error, Output, Poster};
use crate::output_client::{Core, Role, run_role};

/// The program behind a layer-shell screen: what it shows and how it reacts.
pub trait LayerApp: Sized + 'static {
    /// What other threads and timers send to [`LayerApp::message`].
    type Message: Send + 'static;

    /// The tree of one output's surface, called when the surface is first configured. It runs on every render of the root,
    /// like a component.
    fn root(&mut self, output: &Output, poster: &Poster<Self::Message>)
    -> Box<dyn Fn() -> Element>;

    /// The program started and its surfaces are made: read what the screen shows, and start what needs a thread.
    fn start(&mut self, control: &mut Control<Self::Message>);

    /// The outputs, by name, in the order they came. Called when one comes or goes. The first has the keyboard.
    fn outputs(&mut self, outputs: &[String], control: &mut Control<Self::Message>);

    /// A key went down or up. Returns whether the app kept it: a kept key reaches no root, and neither does its release.
    fn key(&mut self, key: &KeyEvent<'_>, control: &mut Control<Self::Message>) -> bool;

    /// The keyboard moved to the surface of `output`, or to none.
    fn keyboard_focus(&mut self, output: Option<&str>, control: &mut Control<Self::Message>);

    /// A message arrived from a [`Poster`] or a timer.
    fn message(&mut self, message: Self::Message, control: &mut Control<Self::Message>);
}

/// What the layer path keeps besides the surfaces.
pub(crate) struct LayerState {
    shell: LayerShell,
    namespace: String,
}

/// The layer path's [`Role`]: every surface is an overlay layer surface of the same namespace.
pub(crate) struct LayerRole<A>(PhantomData<A>);

impl<A: LayerApp> Role for LayerRole<A> {
    type App = A;
    type Message = A::Message;
    type Surface = LayerSurface;
    type State = LayerState;
    /// The namespace of the surfaces.
    type Config = String;

    fn bind(
        globals: &GlobalList,
        qh: &QueueHandle<Core<Self>>,
        namespace: String,
    ) -> Result<LayerState, Error> {
        let shell = LayerShell::bind(globals, qh)
            .map_err(|_| Error::new("the compositor does not offer the layer shell protocol"))?;
        Ok(LayerState { shell, namespace })
    }

    fn begin(_: &mut Core<Self>, _: &QueueHandle<Core<Self>>) -> Result<(), Error> {
        Ok(())
    }

    fn create(
        state: &mut LayerState,
        surface: wl_surface::WlSurface,
        output: &wl_output::WlOutput,
        qh: &QueueHandle<Core<Self>>,
    ) -> Option<LayerSurface> {
        let layer = state.shell.create_layer_surface(
            qh,
            surface,
            Layer::Overlay,
            Some(state.namespace.clone()),
            Some(output),
        );
        layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
        // -1: this surface is not moved by another surface's exclusive zone.
        layer.set_exclusive_zone(-1);
        layer.set_size(0, 0);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        layer.commit();
        Some(layer)
    }

    fn wl_surface(surface: &LayerSurface) -> &wl_surface::WlSurface {
        surface.wl_surface()
    }

    /// The first surface takes the keyboard exclusively, the others none.
    fn arrange(_: &mut LayerState, surfaces: &[&LayerSurface]) {
        for (index, surface) in surfaces.iter().enumerate() {
            surface.set_keyboard_interactivity(if index == 0 {
                KeyboardInteractivity::Exclusive
            } else {
                KeyboardInteractivity::None
            });
            surface.commit();
        }
    }

    fn outputs_changed(app: &mut A, outputs: &[String], control: &mut Control<A::Message>) {
        app.outputs(outputs, control);
    }

    #[cfg(feature = "session-lock")]
    fn unlock(_: &mut Core<Self>) {}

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

/// Makes an overlay surface of `namespace` on every output and runs `app` until it quits.
///
/// # Errors
///
/// The Wayland connection, the registry or the layer shell could not be used.
pub fn run<A: LayerApp>(app: A, appearance: Appearance, namespace: &str) -> Result<(), Error> {
    run_with(app, appearance, namespace, None)
}

/// [`run`], writing the pixels of every buffer a surface attaches into `frames` (a directory) when it is given: a file
/// `OUTPUT-SEQUENCE.ppm` for each commit of an output's surface, the file of the commit before removed, so the newest frame of
/// an output is the highest sequence number in its name.
///
/// # Errors
///
/// As [`run`].
pub fn run_with<A: LayerApp>(
    app: A,
    appearance: Appearance,
    namespace: &str,
    frames: Option<std::path::PathBuf>,
) -> Result<(), Error> {
    run_role::<LayerRole<A>>(app, appearance, namespace.to_owned(), None, frames)
}

impl<A: LayerApp> LayerShellHandler for Core<LayerRole<A>> {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        if let Some(index) = self.face_of(layer.wl_surface()) {
            self.remove_face(index);
        }
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _: u32,
    ) {
        let Some(index) = self.face_of(layer.wl_surface()) else {
            return;
        };
        self.configured(index, configure.new_size);
    }
}

delegate_layer!(@<A: LayerApp> Core<LayerRole<A>>);
