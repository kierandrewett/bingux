//! What the desktop menu does to the real system: look for a program, start it, and tell the person when it is missing.

use bingux_shell_host::Say;
use bingux_ui::platform::notify::Notification;
use gnoblin::process::Stream;
use gnoblin::{Host, LogLevel, Poster};

use crate::menu::{Launcher, is_on_path};

/// The notification's sender, as the QML's `shell_notify.py` names it.
const SENDER: &str = "Bingux";

/// The launcher of a running session.
pub struct System {
    host: Host,
    poster: Poster,
}

impl System {
    /// A launcher that starts programs through `host` and reports through the session's notification server.
    pub fn new(host: &Host) -> Self {
        Self {
            host: host.clone(),
            poster: host.poster(),
        }
    }
}

impl Launcher for System {
    fn found(&self, program: &str) -> bool {
        is_on_path(program, std::env::var_os("PATH").as_deref())
    }

    fn start(&self, command: &[String]) -> Result<(), String> {
        let (program, arguments) = command.split_first().ok_or("an empty command")?;
        self.host
            .command(program.as_str())
            .args(arguments.iter().cloned())
            .stdout(Stream::Discard)
            .stderr(Stream::Discard)
            .spawn()
            .map(|_| ())
            .map_err(|error| error.to_string())
    }

    fn report(&self, title: &str, detail: &str) {
        self.host.say(
            LogLevel::Warn,
            &format!("bingux-desktop-menu: {title}: {detail}"),
        );
        let notification = Notification::new(title)
            .body(detail)
            .app_name(SENDER)
            .icon("dialog-error-symbolic")
            .category("device.error");
        let poster = self.poster;
        // The call waits for the notification server, so it is made off the plugin's thread.
        let spawned = std::thread::Builder::new()
            .name("wallpaper-notify".to_owned())
            .spawn(move || {
                if let Err(error) = bingux_ui::platform::notify::send(&notification) {
                    poster.log_at(
                        LogLevel::Warn,
                        &format!(
                            "bingux-desktop-menu: the notification was not delivered: {error}"
                        ),
                    );
                }
            });
        if let Err(error) = spawned {
            self.host.say(
                LogLevel::Warn,
                &format!("bingux-desktop-menu: the notification could not be sent: {error}"),
            );
        }
    }

    fn warn(&self, message: &str) {
        self.host
            .say(LogLevel::Warn, &format!("bingux-desktop-menu: {message}"));
    }
}
