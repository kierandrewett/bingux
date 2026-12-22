//! The pointer on a frame: the bar, the window buttons and the resize handles, and what each asks of the std library's window
//! policy. What a press and a motion add up to is [`crate::gesture`]'s; this is where the answers reach the window.

use std::rc::Rc;
use std::time::Instant;

use bingux_ui::shell::FrameButton;
use gnoblin::stdlib::prelude::*;
use gnoblin::stdlib::{FocusPolicy, TitlebarAction, WindowState};
use gnoblin::tree::{NodeEvent, NodeId};
use gnoblin::{Gnoblin, Host};

use crate::frame::{Shared, client_of, handles, place};
use crate::gesture::{
    BTN_LEFT, CLOSE_FADE_MS, CLOSE_RESTORE_MS, CLOSE_SCALE, Click, RESTORE_SECONDS,
};
use crate::model::{Handle, Pointer};

/// The pointer on the bar. A press of any button takes the window as a press on it does (it gets the keyboard, and comes to the
/// top when std's focus settings say `raise_on_click`); a left press held and moved a few pixels becomes the std move drag; a
/// double, middle or right click does what std's `WindowState.titlebar_*` names.
pub fn on_bar(shared: &Shared, host: &Host, id: NodeId, event: &NodeEvent) -> gnoblin::Result<()> {
    match event.kind.as_str() {
        "press" => {}
        "motion" => return bar_motion(shared, id, event),
        "release" if event.button == BTN_LEFT => return bar_release(shared, id),
        _ => return Ok(()),
    }
    take_press(shared, host, id)?;
    let top = -f64::from(shared.borrow().metrics.height());
    let pressed = root_point(host, id, 0.0, top, event)?;
    let click = {
        let mut frames = shared.borrow_mut();
        let Some(frame) = frames.frames.get_mut(&id) else {
            return Ok(());
        };
        frame
            .gesture
            .press(event.button, (event.x, event.y), pressed, Instant::now())
    };
    let Some(click) = click else {
        return Ok(());
    };
    let state = WindowState::get(&handles(shared).1)?;
    let action = match click {
        Click::Double => state.titlebar_double_click()?,
        Click::Middle => state.titlebar_middle_click()?,
        Click::Right => state.titlebar_right_click()?,
    };
    run_action(shared, host, id, action)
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
fn bar_motion(shared: &Shared, id: NodeId, event: &NodeEvent) -> gnoblin::Result<()> {
    let from = {
        let frames = shared.borrow();
        match frames.frames.get(&id) {
            Some(frame) => frame.gesture.motion((event.x, event.y)),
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

/// The left button came up after a press on the bar: a move it started ends, and a drop on a screen edge tiles the window.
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

/// The pointer on a window button: it shows where the pointer is (over it, or held on it), and a release over it runs its action.
pub fn on_button(
    shared: &Shared,
    host: &Host,
    id: NodeId,
    button: FrameButton,
    event: &NodeEvent,
) -> gnoblin::Result<()> {
    let side = f64::from(shared.borrow().metrics.target);
    let inside = (0.0..=side).contains(&event.x) && (0.0..=side).contains(&event.y);
    let pointer = {
        let frames = shared.borrow();
        let Some(frame) = frames.frames.get(&id) else {
            return Ok(());
        };
        frame.model.pointer()
    };
    let next = match event.kind.as_str() {
        "enter" | "motion" if pointer == Pointer::Held(button) => pointer,
        "enter" | "motion" => Pointer::Over(button),
        "leave" if matches!(pointer, Pointer::Over(at) | Pointer::Held(at) if at == button) => {
            Pointer::Away
        }
        "press" if event.button == BTN_LEFT => Pointer::Held(button),
        "release" if event.button == BTN_LEFT => {
            if inside {
                Pointer::Over(button)
            } else {
                Pointer::Away
            }
        }
        _ => pointer,
    };
    let changed = match shared.borrow_mut().frames.get_mut(&id) {
        Some(frame) => frame.model.set_pointer(next),
        None => false,
    };
    if changed {
        place(shared, &host.window(id)?)?;
    }
    if event.kind == "release"
        && event.button == BTN_LEFT
        && inside
        && pointer == Pointer::Held(button)
    {
        match button {
            FrameButton::Minimise => run_action(shared, host, id, TitlebarAction::Minimize)?,
            FrameButton::Maximise => run_action(shared, host, id, TitlebarAction::ToggleMaximize)?,
            FrameButton::Close => close(shared, host, id)?,
        }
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
            let (width, height) = {
                let window = host.window(id)?;
                (window.get_f64("width")?, window.get_f64("height")?)
            };
            let (reach, top) = {
                let frames = shared.borrow();
                (frames.reach, -f64::from(frames.metrics.height()))
            };
            let [x, y, ..] = handle.rect(width, height, top, reach);
            let pressed = root_point(host, id, x, y, event)?;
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
    event: &NodeEvent,
) -> gnoblin::Result<(f64, f64)> {
    let window = host.window(id)?;
    Ok((
        window.get_f64("x")? + left + event.x,
        window.get_f64("y")? + top + event.y,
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
    host.log(&format!("window-frames: closing window {}", id.0));
    Ok(())
}
