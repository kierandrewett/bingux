//! The pointer on a frame: the bar's root, which hears every event first and asks for what a click means, and the resize handles.
//! What a press and a motion add up to is [`crate::gesture`]'s; this is where the answers reach the window.

use std::rc::{Rc, Weak};

use bingux_shell_host::Say;
use bingux_shell_host::{Button, Input};
use bingux_ui::embed::{TitlebarClick, WindowRequest};
use gnoblin::stdlib::prelude::*;
use gnoblin::stdlib::{FocusPolicy, TitlebarAction, WindowState};
use gnoblin::tree::{NodeEvent, NodeId};
use gnoblin::{Gnoblin, Host};

use crate::bar::Sink;
use crate::frame::{Frames, Shared, client_of, handles, sync};
use crate::gesture::{BTN_LEFT, CLOSE_FADE_MS, CLOSE_RESTORE_MS, CLOSE_SCALE, RESTORE_SECONDS};
use crate::model::Handle;

/// What a window's bar tells the plugin: the compositor's pointer events before its root hears them, and what the root asks of the
/// window after.
pub struct FrameSink {
    shared: Weak<std::cell::RefCell<Frames>>,
    host: Host,
    id: NodeId,
}

impl FrameSink {
    pub fn new(shared: Weak<std::cell::RefCell<Frames>>, host: Host, id: NodeId) -> Self {
        Self { shared, host, id }
    }

    /// Runs `body` as a turn of the plugin, if the plugin still runs, and logs what went wrong.
    fn turn(&self, what: &str, body: impl FnOnce(&Shared) -> gnoblin::Result<()>) {
        let Some(shared) = self.shared.upgrade() else {
            return;
        };
        let turns = Rc::clone(&shared.borrow().turns);
        if let Err(error) = turns.run(what, || body(&shared)) {
            self.host
                .note(&format!("window-frames: {what} failed: {error}"));
        }
    }
}

impl Sink for FrameSink {
    fn input(&self, input: &Input) {
        self.turn("bar", |shared| {
            bar_input(shared, &self.host, self.id, input)
        });
    }

    fn request(&self, request: WindowRequest) {
        self.turn("request", |shared| {
            on_request(shared, &self.host, self.id, request)
        });
    }

    fn laid_out(&self) {
        self.turn("layout", |shared| {
            if !shared.borrow().frames.contains_key(&self.id) {
                return Ok(());
            }
            sync(shared, &self.host, self.id)
        });
    }
}

/// The pointer on the bar, before its root hears it. A press of any button takes the window as a press on it does (it gets the
/// keyboard, and comes to the top when std's focus settings say `raise_on_click`). A left press that the root then says is on the bar
/// itself, held and moved a few pixels, becomes the std move drag; the release ends it, and a drop on a screen edge tiles the window.
fn bar_input(shared: &Shared, host: &Host, id: NodeId, input: &Input) -> gnoblin::Result<()> {
    match input {
        Input::PointerButton {
            x,
            y,
            button,
            pressed: true,
        } => {
            take_press(shared, host, id)?;
            if *button == Button::Left
                && let Some(frame) = shared.borrow_mut().frames.get_mut(&id)
            {
                frame.gesture.button_down();
                frame.pressed_at = (*x, *y);
            }
            Ok(())
        }
        Input::PointerButton {
            button: Button::Left,
            pressed: false,
            ..
        } => bar_release(shared, id),
        Input::PointerMove { x, y } => bar_motion(shared, id, (*x, *y)),
        _ => Ok(()),
    }
}

/// What the root asked of the window.
fn on_request(
    shared: &Shared,
    host: &Host,
    id: NodeId,
    request: WindowRequest,
) -> gnoblin::Result<()> {
    match request {
        // The press that went down on the bar's own area: it waits for the pointer to travel before it is a move.
        WindowRequest::DragMove => {
            let pressed = {
                let frames = shared.borrow();
                match frames.frames.get(&id) {
                    Some(frame) => (frame.pressed_at, f64::from(frame.bar.chrome())),
                    None => return Ok(()),
                }
            };
            let ((x, y), chrome) = pressed;
            let root = root_point(host, id, 0.0, -chrome, (x, y))?;
            if let Some(frame) = shared.borrow_mut().frames.get_mut(&id) {
                frame.gesture.press((x, y), root);
            }
            Ok(())
        }
        WindowRequest::Titlebar { click, .. } => {
            if let Some(frame) = shared.borrow_mut().frames.get_mut(&id) {
                frame.gesture.cancel();
            }
            let state = WindowState::get(&handles(shared).1)?;
            let action = match click {
                TitlebarClick::Double => state.titlebar_double_click()?,
                TitlebarClick::Middle => state.titlebar_middle_click()?,
                TitlebarClick::Right => state.titlebar_right_click()?,
            };
            run_action(shared, host, id, action)
        }
        WindowRequest::Minimize => run_action(shared, host, id, TitlebarAction::Minimize),
        WindowRequest::ToggleMaximize => {
            run_action(shared, host, id, TitlebarAction::ToggleMaximize)
        }
        WindowRequest::Close => close(shared, host, id),
        // A title is the window's own; a bar has no size of its own to ask for and no input method.
        WindowRequest::Title(_) | WindowRequest::Resize { .. } => Ok(()),
    }
}

/// A press on the frame is a press on the window: the stock focus policy's answer to one (focus, and raise unless std's focus
/// settings turn `raise_on_click` off).
fn take_press(shared: &Shared, host: &Host, id: NodeId) -> gnoblin::Result<()> {
    let window = host.window(id)?;
    window.focus()?;
    let (g, std) = handles(shared);
    let raise = FocusPolicy::get(&std)?
        .settings()?
        .is_none_or(|settings| settings.raise_on_click);
    if raise && let Some(client) = client_of(&g, id)? {
        WindowState::get(&std)?.raise(&client)?;
    }
    Ok(())
}

/// The pointer moved while the left button is held on the bar: once it has gone the drag threshold the press is the std move drag,
/// which carries the window from there (a maximised or snapped one floats again first, and a drop on a screen edge tiles it).
fn bar_motion(shared: &Shared, id: NodeId, at: (f64, f64)) -> gnoblin::Result<()> {
    let from = {
        let frames = shared.borrow();
        match frames.frames.get(&id) {
            Some(frame) => frame.gesture.motion(at),
            None => return Ok(()),
        }
    };
    let Some(from) = from else {
        return Ok(());
    };
    let (g, std) = handles(shared);
    let started = match client_of(&g, id)? {
        Some(client) => WindowState::get(&std)?.begin_frame_move(&client, from.0, from.1)?,
        None => false,
    };
    if let Some(frame) = shared.borrow_mut().frames.get_mut(&id) {
        frame.gesture.started(started);
    }
    Ok(())
}

/// The left button came up: a move it started ends, and a drop on a screen edge tiles the window.
fn bar_release(shared: &Shared, id: NodeId) -> gnoblin::Result<()> {
    let moving = match shared.borrow_mut().frames.get_mut(&id) {
        Some(frame) => frame.gesture.release(),
        None => false,
    };
    if moving {
        let (_, std) = handles(shared);
        WindowState::get(&std)?.end_drag()?;
    }
    Ok(())
}

/// The window action a click names.
fn run_action(
    shared: &Shared,
    host: &Host,
    id: NodeId,
    action: TitlebarAction,
) -> gnoblin::Result<()> {
    let (g, std) = handles(shared);
    let Some(client) = client_of(&g, id)? else {
        return Ok(());
    };
    let state = WindowState::get(&std)?;
    match action {
        TitlebarAction::ToggleMaximize => {
            if host.window(id)?.is_maximised()? {
                state.unmaximise(&client)?;
            } else {
                state.maximise(&client)?;
            }
        }
        TitlebarAction::Lower => state.lower(&client)?,
        TitlebarAction::Minimize => {
            state.minimise(&client)?;
        }
        TitlebarAction::Menu => host.window(id)?.call("show_menu", &[])?,
        // Maximising along one axis has no stock behaviour: it does nothing, as `none` does.
        TitlebarAction::ToggleMaximizeHorizontally
        | TitlebarAction::ToggleMaximizeVertically
        | TitlebarAction::None => {}
    }
    Ok(())
}

/// The pointer on a resize handle: over it the pointer shows the resize cursor of its side (off it, the client's cursor again); a
/// left press starts the std resize drag from the corner or side under the pointer, and the release ends it.
pub fn on_handle(
    shared: &Shared,
    host: &Host,
    id: NodeId,
    handle: Handle,
    event: &NodeEvent,
) -> gnoblin::Result<()> {
    match event.kind.as_str() {
        "enter" => show_cursor(host, handle.cursor()),
        "leave" => show_cursor(host, ""),
        "press" if event.button == BTN_LEFT => {
            // Where the handle is: the compositor puts it on the edges of the size the window shows (`pin`), and that trails the
            // size the plugin wrote until the client has drawn it, so the window's size in the tree is not always where its handles
            // are. The press is as far into the handle as the event says, from the handle's own place.
            let place = {
                let frames = shared.borrow();
                frames
                    .frames
                    .get(&id)
                    .map(|frame| frame.handle_place(handle))
            };
            let Some((x, y)) = place.transpose()? else {
                return Ok(());
            };
            let pressed = root_point(host, id, x, y, (event.x, event.y))?;
            let (g, std) = handles(shared);
            if let Some(client) = client_of(&g, id)? {
                WindowState::get(&std)?.begin_frame_resize(&client, pressed.0, pressed.1)?;
            }
            Ok(())
        }
        "release" if event.button == BTN_LEFT => {
            let (_, std) = handles(shared);
            WindowState::get(&std)?.end_drag()
        }
        _ => Ok(()),
    }
}

/// Shows the theme cursor `name` over the desktop, or, when it is empty, the one the client under the pointer asked for.
fn show_cursor(host: &Host, name: &str) -> gnoblin::Result<()> {
    match crate::seat(host) {
        Some(seat) => Ok(seat.set("cursor_shape", name)?),
        None => Ok(()),
    }
}

/// Where a pointer event on a frame node at `left`, `top` in the window's coordinates is, in the root's: where a drag starts from.
fn root_point(
    host: &Host,
    id: NodeId,
    left: f64,
    top: f64,
    at: (f64, f64),
) -> gnoblin::Result<(f64, f64)> {
    let window = host.window(id)?;
    Ok((
        window.get_f64("x")? + left + at.0,
        window.get_f64("y")? + top + at.1,
    ))
}

/// Fades the window out and asks it to close after the fade; a window still there later fades back in. A second close while it
/// fades does nothing.
fn close(shared: &Shared, host: &Host, id: NodeId) -> gnoblin::Result<()> {
    {
        let mut frames = shared.borrow_mut();
        let Some(frame) = frames.frames.get_mut(&id) else {
            return Ok(());
        };
        if !frame.closing.begin() {
            return Ok(());
        }
    }
    let window = host.window(id)?;
    let seconds = f64::from(CLOSE_FADE_MS) / 1000.0;
    window.set_animated("opacity", 0.0, seconds)?;
    window.set_animated("scale", vec![CLOSE_SCALE, CLOSE_SCALE, 1.0], seconds)?;
    let g: Gnoblin = shared.borrow().g.clone();
    let shared = Rc::clone(shared);
    g.host()
        .after(CLOSE_FADE_MS, move |host| -> gnoblin::Result<()> {
            let Ok(window) = host.window(id) else {
                return Ok(());
            };
            window.close()?;
            let shared = Rc::clone(&shared);
            host.after(CLOSE_RESTORE_MS, move |host| -> gnoblin::Result<()> {
                if let Some(frame) = shared.borrow_mut().frames.get_mut(&id) {
                    frame.closing.end();
                }
                let Ok(window) = host.window(id) else {
                    return Ok(());
                };
                if !window.is_alive() {
                    return Ok(());
                }
                window.set_animated("opacity", 1.0, RESTORE_SECONDS)?;
                window.set_animated("scale", vec![1.0, 1.0, 1.0], RESTORE_SECONDS)?;
                Ok(())
            })?;
            Ok(())
        })?;
    host.note(&format!("window-frames: closing window {}", id.0));
    Ok(())
}
