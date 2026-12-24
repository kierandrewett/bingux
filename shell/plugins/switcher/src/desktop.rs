//! What the switcher asks of the compositor, behind a trait so the session logic runs in tests with a fake desktop.

use crate::model::Window;

/// A rectangle in global logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OutputRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// The compositor, as the switcher uses it.
pub trait Desktop {
    /// Every window, the focus history first: the window with the keyboard, then the one before it, and so on; windows that
    /// never had the keyboard follow in the order they opened.
    fn history(&self) -> Vec<Window>;
    /// Whether the window is still there.
    fn alive(&self, id: u64) -> bool;
    /// The output the strip opens on: the one the focused window is on, else the first.
    fn output_of_focused(&self) -> OutputRect;
    /// Shows the window's workspace, brings it back when it was minimised, raises it and gives it the keyboard.
    fn switch_to(&self, id: u64);
    /// Runs `run` on the plugin's thread after `ms` milliseconds.
    fn after(&self, ms: u32, run: Box<dyn FnOnce()>);
}

/// The desktop of a running Gnoblin.
pub mod gnoblin_desktop {
    use bingux_shell_host::Say;
    use gnoblin::stdlib::ShowOptions;
    use gnoblin::stdlib::prelude::*;
    use gnoblin::{Client, FocusFilter, Gnoblin, LogLevel};

    use super::{Desktop, OutputRect};
    use crate::model::Window;

    /// How long showing the chosen window's workspace slides, in milliseconds.
    const SHOW_MS: f64 = 250.0;

    /// The switcher's view of Gnoblin.
    pub struct Live {
        g: Gnoblin,
    }

    impl Live {
        pub fn new(g: &Gnoblin) -> Self {
            Self { g: g.clone() }
        }

        fn clients(&self) -> gnoblin::Result<Vec<Client>> {
            let history = self.g.focus()?.history_with(&FocusFilter {
                workspace_id: None,
                monitor_id: None,
                limit: Some(256),
            })?;
            let mut ids: Vec<String> = history
                .iter()
                .filter_map(|client| client.id().ok())
                .collect();
            let mut clients = history;
            for client in self.g.clients()?.to_list()? {
                let Ok(id) = client.id() else {
                    continue;
                };
                if ids.contains(&id) || !client.alive().unwrap_or(false) {
                    continue;
                }
                ids.push(id);
                clients.push(client);
            }
            clients.retain(|client| client.alive().unwrap_or(false));
            Ok(clients)
        }

        fn focus_window(client: &Client) -> gnoblin::Result<()> {
            if let Some(workspace) = client.workspace()?
                && !workspace.active()?
            {
                workspace.show_with(&ShowOptions {
                    duration: SHOW_MS,
                    progress: 0.0,
                    output: None,
                })?;
            }
            if client.minimised()? {
                client.set_minimised(false)?;
            }
            client.raise()?;
            client.focus()?;
            Ok(())
        }
    }

    /// A window as the switcher lists it; `None` for one that has no node number.
    pub fn window_of(client: &Client) -> Option<Window> {
        Some(Window {
            id: client.id().ok()?.parse().ok()?,
            title: client.title().unwrap_or_default(),
            app_id: client.app_id().unwrap_or_default(),
            size: (
                client.width().unwrap_or(0.0) as f32,
                client.height().unwrap_or(0.0) as f32,
            ),
            focused: client.focused().unwrap_or(false),
        })
    }

    impl Desktop for Live {
        fn history(&self) -> Vec<Window> {
            match self.clients() {
                Ok(clients) => clients.iter().filter_map(window_of).collect(),
                Err(error) => {
                    self.g.host().say(
                        LogLevel::Warn,
                        &format!("switcher: the windows could not be listed: {error}"),
                    );
                    Vec::new()
                }
            }
        }

        fn alive(&self, id: u64) -> bool {
            self.g.host().window(gnoblin::tree::NodeId(id)).is_ok()
        }

        fn output_of_focused(&self) -> OutputRect {
            let host = self.g.host();
            let outputs: Vec<OutputRect> = host
                .outputs()
                .unwrap_or_default()
                .into_iter()
                .filter_map(|output| {
                    Some(OutputRect {
                        x: output.get_f64("x").ok()?,
                        y: output.get_f64("y").ok()?,
                        width: output.get_f64("width").ok()?,
                        height: output.get_f64("height").ok()?,
                    })
                })
                .collect();
            let focused = self
                .g
                .clients()
                .ok()
                .and_then(|clients| clients.focused().ok().flatten());
            let centre = focused.and_then(|client| {
                Some((
                    client.x().ok()? + client.width().ok()? / 2.0,
                    client.y().ok()? + client.height().ok()? / 2.0,
                ))
            });
            centre
                .and_then(|(cx, cy)| {
                    outputs
                        .iter()
                        .find(|o| {
                            cx >= o.x && cy >= o.y && cx < o.x + o.width && cy < o.y + o.height
                        })
                        .copied()
                })
                .or_else(|| outputs.first().copied())
                .unwrap_or(OutputRect {
                    x: 0.0,
                    y: 0.0,
                    width: 1280.0,
                    height: 800.0,
                })
        }

        fn switch_to(&self, id: u64) {
            let wanted = id.to_string();
            let found = self.clients().ok().and_then(|clients| {
                clients
                    .into_iter()
                    .find(|c| c.id().is_ok_and(|held| held == wanted))
            });
            if let Some(client) = found
                && let Err(error) = Self::focus_window(&client)
            {
                self.g.host().say(
                    LogLevel::Warn,
                    &format!("switcher: the window could not be focused: {error}"),
                );
            }
        }

        fn after(&self, ms: u32, run: Box<dyn FnOnce()>) {
            let mut run = Some(run);
            let _ = self.g.host().after(ms, move |_| {
                if let Some(run) = run.take() {
                    run();
                }
            });
        }
    }
}
