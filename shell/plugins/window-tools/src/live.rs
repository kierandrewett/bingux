//! What the window tools ask of Gnoblin: the facts of a window, and what the menu does to it.
//!
//! The menu's rows are the pure logic of [`crate::rows`]; this is the one place they meet the compositor. A window is known by
//! its node number, which is the id of its client in the model.

use std::rc::Rc;

use bingux_shell_host::Say;
use gnoblin::stdlib::prelude::*;
use gnoblin::stdlib::{ClientState, WindowState};
use gnoblin::{Client, Gnoblin, LogLevel};

use crate::rows::{Action, Can, Facts, OutputBox};

/// What the menu and the dialog need to know of a window.
#[derive(Clone, Debug, PartialEq)]
pub struct Info {
    pub id: u64,
    pub title: String,
    pub app_id: String,
    pub facts: Facts,
    /// Every output, in the order `Facts::output` and `Action::Output` index.
    pub outputs: Vec<OutputBox>,
}

/// The compositor, as the window tools use it.
pub trait Desktop {
    /// The window, or `None` when it is gone.
    fn info(&self, id: u64) -> Option<Info>;
    /// Does what the menu row asks of the window. False when the compositor did not take it: a keyboard move or resize of a window
    /// that is maximised, fullscreen, tiled, gone or not showing does not start.
    fn act(&self, id: u64, action: Action) -> bool;
    /// Ends the program that owns the window, the way the compositor's force quit does.
    fn kill(&self, id: u64);
    /// The window that has the keyboard and where its top left corner is, in global logical pixels.
    fn focused(&self) -> Option<(u64, (f64, f64))>;
    /// The middle of the window that has the keyboard, in global logical pixels: which output the person is working on.
    fn focused_centre(&self) -> Option<(f64, f64)>;
}

/// What the window allows. The tree has no `minimizable`, `maximizable`, `movable`, `resizable` or `closable`; the one thing it
/// says is the window's size hints, and a window whose least size is its most size cannot be resized or maximised (what Mutter's
/// `can_maximize` and `allows_resize` decided). The rest stay allowed, as the QML's `!== false` left them for a window that
/// stated nothing.
fn can_of(client: &Client) -> Can {
    can_from_hints(client.size_hints().ok().flatten().map(|hints| {
        (
            hints.min_width,
            hints.min_height,
            hints.max_width,
            hints.max_height,
        )
    }))
}

/// What a window allows given its size hints `(min width, min height, max width, max height)`, `None` when it states none. Only
/// maximising and resizing can be refused: Gnoblin's tree has no flag for minimising, moving or closing (see
/// `design/surfaces/window-tools.md`, "Gnoblin gaps"), so those three stay allowed, and `rows` is ready for the day it has.
pub fn can_from_hints(hints: Option<(f64, f64, f64, f64)>) -> Can {
    let fixed = hints.is_some_and(|(min_width, min_height, max_width, max_height)| {
        fixed_size(min_width, min_height, max_width, max_height)
    });
    Can {
        maximise: !fixed,
        resize: !fixed,
        ..Can::default()
    }
}

/// Whether the hints pin the window to one size. A field is 0 until the client states it.
pub fn fixed_size(min_width: f64, min_height: f64, max_width: f64, max_height: f64) -> bool {
    min_width > 0.0 && min_height > 0.0 && min_width == max_width && min_height == max_height
}

/// The desktop of a running Gnoblin.
pub struct Live {
    g: Gnoblin,
}

impl Live {
    pub fn new(g: &Gnoblin) -> Rc<Self> {
        Rc::new(Self { g: g.clone() })
    }

    fn client(&self, id: u64) -> Option<Client> {
        let wanted = id.to_string();
        self.g
            .clients()
            .ok()?
            .to_list()
            .ok()?
            .into_iter()
            .find(|client| client.id().is_ok_and(|held| held == wanted))
    }

    fn boxes(&self) -> Vec<OutputBox> {
        self.g
            .outputs()
            .and_then(|outputs| outputs.to_list())
            .unwrap_or_default()
            .iter()
            .filter(|output| output.enabled().unwrap_or(true))
            .filter_map(|output| {
                Some(OutputBox {
                    x: output.x().ok()?,
                    y: output.y().ok()?,
                    width: output.width().ok()?,
                    height: output.height().ok()?,
                })
            })
            .collect()
    }

    fn warn(&self, what: &str, error: &dyn std::fmt::Display) {
        self.g.host().say(
            LogLevel::Warn,
            &format!("window-tools: {what} failed: {error}"),
        );
    }

    fn run(&self, id: u64, action: Action) -> gnoblin::Result<bool> {
        let Some(client) = self.client(id) else {
            return Ok(false);
        };
        let std = self.g.objects()?.std()?;
        match action {
            Action::Maximise => {
                WindowState::get(&std)?.maximise(&client)?;
            }
            Action::Restore => {
                let state = WindowState::get(&std)?;
                if client.minimised()? {
                    client.set_minimised(false)?;
                } else if client.fullscreen()? {
                    state.leave_fullscreen(&client)?;
                } else if client.maximised()? {
                    state.unmaximise(&client)?;
                } else {
                    ClientState::of(&std, &client)?.unsnap()?;
                }
            }
            Action::Minimise => {
                WindowState::get(&std)?.minimise(&client)?;
            }
            Action::Move => return client.move_with_keys(),
            Action::Resize => return client.resize_with_keys(),
            Action::ToggleAbove => client.set_keep_above(!client.keep_above()?)?,
            Action::Workspace(index) => {
                let list = self.g.workspaces()?.list()?;
                if let Some(workspace) = list.get(index) {
                    client.move_to_workspace(workspace)?;
                }
            }
            Action::Output(index) => {
                let outputs: Vec<_> = self
                    .g
                    .outputs()?
                    .to_list()?
                    .into_iter()
                    .filter(|output| output.enabled().unwrap_or(true))
                    .collect();
                if let Some(output) = outputs.get(index) {
                    client.move_to_output(output)?;
                }
            }
            Action::Close => client.close()?,
        }
        Ok(true)
    }
}

impl Desktop for Live {
    fn info(&self, id: u64) -> Option<Info> {
        let client = self.client(id)?;
        let outputs = self.boxes();
        let centre = (
            client.x().ok()? + client.width().ok()? / 2.0,
            client.y().ok()? + client.height().ok()? / 2.0,
        );
        let output = outputs.iter().position(|output| {
            centre.0 >= output.x
                && centre.1 >= output.y
                && centre.0 < output.x + output.width
                && centre.1 < output.y + output.height
        });
        let workspaces = self
            .g
            .workspaces()
            .and_then(|workspaces| workspaces.list())
            .unwrap_or_default();
        let held = client
            .workspace()
            .ok()
            .flatten()
            .and_then(|workspace| workspace.id().ok());
        let workspace = held.and_then(|held| {
            workspaces
                .iter()
                .position(|workspace| workspace.id().is_ok_and(|id| id == held))
        });
        Some(Info {
            id,
            title: client.title().unwrap_or_default(),
            app_id: client.app_id().unwrap_or_default(),
            facts: Facts {
                can: can_of(&client),
                minimised: client.minimised().unwrap_or(false),
                maximised: client.maximised().unwrap_or(false),
                above: client.keep_above().unwrap_or(false),
                workspace,
                workspaces: workspaces.len(),
                output,
            },
            outputs,
        })
    }

    fn act(&self, id: u64, action: Action) -> bool {
        match self.run(id, action) {
            Ok(taken) => taken,
            Err(error) => {
                self.warn(&format!("{action:?}"), &error);
                false
            }
        }
    }

    fn focused(&self) -> Option<(u64, (f64, f64))> {
        let client = self.g.clients().ok()?.focused().ok()??;
        Some((
            client.id().ok()?.parse().ok()?,
            (client.x().ok()?, client.y().ok()?),
        ))
    }

    fn focused_centre(&self) -> Option<(f64, f64)> {
        let client = self.g.clients().ok()?.focused().ok()??;
        Some((
            client.x().ok()? + client.width().ok()? / 2.0,
            client.y().ok()? + client.height().ok()? / 2.0,
        ))
    }

    fn kill(&self, id: u64) {
        let Some(client) = self.client(id) else {
            return;
        };
        if let Err(error) = client.kill() {
            self.warn("force quit", &error);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{can_from_hints, fixed_size};

    #[test]
    fn a_pinned_window_cannot_maximise_or_resize_and_the_other_three_stay_allowed() {
        let pinned = can_from_hints(Some((400.0, 300.0, 400.0, 300.0)));
        assert!(
            !pinned.maximise && !pinned.resize,
            "a pinned size is not changed"
        );
        assert!(
            pinned.minimise && pinned.move_ && pinned.close,
            "the tree has no flag that refuses them"
        );
        for free in [
            None,
            Some((0.0, 0.0, 0.0, 0.0)),
            Some((200.0, 100.0, 800.0, 600.0)),
        ] {
            let can = can_from_hints(free);
            assert!(
                can.maximise && can.resize && can.minimise && can.move_ && can.close,
                "{free:?}: a window that states no fixed size allows everything"
            );
        }
    }

    #[test]
    fn only_equal_stated_least_and_most_sizes_pin_a_window() {
        assert!(fixed_size(400.0, 300.0, 400.0, 300.0));
        assert!(!fixed_size(400.0, 300.0, 800.0, 600.0));
        assert!(!fixed_size(0.0, 0.0, 0.0, 0.0));
        assert!(!fixed_size(400.0, 300.0, 0.0, 0.0));
    }
}
