//! The notification a capture leaves, and what its buttons do (`capture-notify.py`): Open, Copy, Save As… and Discard, kept alive
//! by a process of its own so they work after the capture that made them is over.

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use zbus::blocking::{Connection, MessageIterator};
use zbus::zvariant::Value;
use zbus::{MatchRule, message::Type};

use crate::clipboard;
use crate::portal::{self, Chooser};
use crate::request::Kind;

const NOTIFICATIONS: &str = "org.freedesktop.Notifications";
const OBJECT: &str = "/org/freedesktop/Notifications";

/// How long the buttons keep working.
const LIFETIME: Duration = Duration::from_secs(600);

fn title(kind: Kind) -> &'static str {
    match kind {
        Kind::Recording => "Recording",
        Kind::Screenshot => "Screenshot",
    }
}

fn actions(kind: Kind) -> Vec<&'static str> {
    let mut actions = vec!["default", "Open"];
    if kind == Kind::Screenshot {
        actions.extend(["copy", "Copy"]);
    }
    actions.extend(["save", "Save As…", "discard", "Discard"]);
    actions
}

struct Capture {
    conn: Connection,
    path: PathBuf,
    kind: Kind,
    clipboard: Option<PathBuf>,
    identity: (u64, u64, u64),
    identifier: u32,
}

impl Capture {
    fn fingerprint(path: &Path) -> Result<(u64, u64, u64), String> {
        use std::os::unix::fs::MetadataExt;
        let metadata = std::fs::symlink_metadata(path).map_err(|error| error.to_string())?;
        if !metadata.is_file() {
            return Err("Capture is no longer a regular file".to_owned());
        }
        Ok((metadata.dev(), metadata.ino(), metadata.size()))
    }

    fn validate(&self) -> Result<(), String> {
        if Self::fingerprint(&self.path)? == self.identity {
            Ok(())
        } else {
            Err("Capture changed since capture; leaving it untouched".to_owned())
        }
    }

    fn notify(&mut self, summary: &str, body: &str) -> Result<(), String> {
        let mut hints: HashMap<&str, Value<'_>> = HashMap::new();
        hints.insert("resident", Value::from(true));
        hints.insert("category", Value::from("transfer.complete"));
        if self.kind == Kind::Screenshot
            && let Some(uri) = thumbnail(&self.path)
        {
            hints.insert("image-path", Value::from(uri));
        }
        let icon = match self.kind {
            Kind::Recording => "media-record-symbolic",
            Kind::Screenshot => "camera-photo-symbolic",
        };
        let reply = self
            .conn
            .call_method(
                Some(NOTIFICATIONS),
                OBJECT,
                Some(NOTIFICATIONS),
                "Notify",
                &(
                    "Capture",
                    self.identifier,
                    icon,
                    summary,
                    body,
                    actions(self.kind),
                    hints,
                    -1_i32,
                ),
            )
            .map_err(|error| format!("The notification could not be sent: {error}"))?;
        self.identifier = reply
            .body()
            .deserialize::<u32>()
            .map_err(|error| error.to_string())?;
        Ok(())
    }

    fn close(&self) {
        let _ = self.conn.call_method(
            Some(NOTIFICATIONS),
            OBJECT,
            Some(NOTIFICATIONS),
            "CloseNotification",
            &(self.identifier,),
        );
    }

    fn name(&self) -> String {
        self.path
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned())
    }

    fn act(&mut self, action: &str) -> Result<bool, String> {
        self.validate()?;
        match action {
            "copy" if self.kind == Kind::Screenshot => {
                let mime = if matches!(
                    self.path.extension().and_then(|e| e.to_str()),
                    Some("jpg" | "jpeg")
                ) {
                    "image/jpeg"
                } else {
                    "image/png"
                };
                let owner = self
                    .clipboard
                    .as_deref()
                    .ok_or_else(|| "The clipboard owner is not installed".to_owned())?;
                clipboard::copy_image(owner, mime, &self.path)?;
                self.notify("Screenshot copied", &self.name())?;
            }
            "save" => {
                let chooser = Chooser::Save {
                    title: &format!("Save {}", title(self.kind).to_lowercase()),
                    name: &self.name(),
                };
                if let Some(paths) = portal::choose(&chooser)?
                    && let [destination] = paths.as_slice()
                {
                    let destination = Path::new(destination);
                    if destination != self.path {
                        std::fs::copy(&self.path, destination).map_err(|error| {
                            format!("Could not save {}: {error}", destination.display())
                        })?;
                    }
                    let summary = format!("{} saved", title(self.kind));
                    self.notify(&summary, &format!("Saved to {}", destination.display()))?;
                }
            }
            "discard" => {
                // Never delete for good when the file system has no trash.
                let status = Command::new("gio")
                    .arg("trash")
                    .arg(&self.path)
                    .status()
                    .map_err(|error| format!("Could not move the capture to the trash: {error}"))?;
                if !status.success() {
                    return Err("Could not move the capture to the trash".to_owned());
                }
                self.close();
                return Ok(true);
            }
            "default" => {
                Command::new("xdg-open")
                    .arg(&self.path)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .map_err(|error| format!("Could not open the capture: {error}"))?;
            }
            _ => {}
        }
        Ok(false)
    }
}

/// The resident process: sends the notification, then answers its buttons until it is closed, discarded or old.
pub fn run(path: &Path, kind: Kind, clipboard: Option<PathBuf>) -> Result<(), String> {
    let path = std::path::absolute(path).map_err(|error| error.to_string())?;
    let conn = Connection::session().map_err(|error| format!("No session bus: {error}"))?;
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .interface(NOTIFICATIONS)
        .map_err(|error| error.to_string())?
        .path(OBJECT)
        .map_err(|error| error.to_string())?
        .build();
    let signals =
        MessageIterator::for_match_rule(rule, &conn, None).map_err(|error| error.to_string())?;
    let mut capture = Capture {
        identity: Capture::fingerprint(&path)?,
        conn,
        path,
        kind,
        clipboard,
        identifier: 0,
    };
    capture.notify(&format!("{} saved", title(kind)), &capture.name())?;
    println!("notified");
    // A resident notification stays in the history until it is dismissed, so no close signal may ever come: without a limit every
    // capture would leave a process behind for the whole session. Standard output may be closed by now; the buttons go on working.
    std::thread::spawn(|| {
        std::thread::sleep(LIFETIME);
        std::process::exit(0);
    });
    for message in signals {
        let Ok(message) = message else {
            break;
        };
        let header = message.header();
        let Some(member) = header.member().map(|member| member.as_str().to_owned()) else {
            continue;
        };
        match member.as_str() {
            "ActionInvoked" => {
                let Ok((id, action)) = message.body().deserialize::<(u32, String)>() else {
                    continue;
                };
                if id != capture.identifier {
                    continue;
                }
                match capture.act(&action) {
                    Ok(true) => break,
                    Ok(false) => {}
                    Err(error) => {
                        let summary = format!("{} action failed", title(kind));
                        let _ = capture.notify(&summary, &error);
                    }
                }
            }
            "NotificationClosed" => {
                if let Ok((id, _)) = message.body().deserialize::<(u32, u32)>()
                    && id == capture.identifier
                {
                    break;
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// Starts the resident process for a saved capture and waits a second for it to have sent the notification: whether it did.
pub fn announce(path: &Path, kind: Kind, clipboard: Option<&Path>) -> bool {
    let Ok(program) = std::env::current_exe() else {
        return false;
    };
    let mut command = Command::new(program);
    command
        .arg("notify")
        .arg(kind_name(kind))
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());
    if let Some(clipboard) = clipboard {
        command.arg(clipboard);
    }
    let Ok(mut child) = std::os::unix::process::CommandExt::process_group(&mut command, 0).spawn()
    else {
        return false;
    };
    let Some(stdout) = child.stdout.take() else {
        return false;
    };
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let _ = BufReader::new(stdout).read_line(&mut line);
        let _ = sender.send(line);
    });
    receiver
        .recv_timeout(Duration::from_secs(1))
        .is_ok_and(|line| line.trim() == "notified")
}

/// The word the command line uses for a kind.
pub fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Screenshot => "screenshot",
        Kind::Recording => "recording",
    }
}

/// The URI the notification's thumbnail is named by. The file name has spaces (`Screenshot 2026-12-23 01-45-56-1a2b3c.png`), which a
/// URI must escape: the portal's own function does, so a path is never turned into one by hand.
fn thumbnail(path: &Path) -> Option<String> {
    path.to_str().and_then(bingux_portal::screenshot::file_uri)
}

/// A message of the shell's own, as the QML's `ShellNotifications.send` sent it: the app is "Bingux", the category an error's.
pub fn message(title: &str, body: &str) -> Result<(), String> {
    let conn = Connection::session().map_err(|error| format!("No session bus: {error}"))?;
    let mut hints: HashMap<&str, Value<'_>> = HashMap::new();
    hints.insert("category", Value::from("device.error"));
    let escaped = body
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    conn.call_method(
        Some(NOTIFICATIONS),
        OBJECT,
        Some(NOTIFICATIONS),
        "Notify",
        &(
            "Bingux",
            0_u32,
            "dialog-error-symbolic",
            title,
            escaped.as_str(),
            Vec::<&str>::new(),
            hints,
            -1_i32,
        ),
    )
    .map(|_| ())
    .map_err(|error| format!("The notification server rejected the message: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_thumbnail_of_a_default_named_screenshot_is_an_escaped_uri() {
        assert_eq!(
            thumbnail(Path::new(
                "/home/ada/Pictures/Screenshots/Screenshot 2026-12-23 01-45-56-1a2b3c.png"
            ))
            .as_deref(),
            Some(
                "file:///home/ada/Pictures/Screenshots/Screenshot%202026-12-23%2001-45-56-1a2b3c.png"
            )
        );
        assert_eq!(thumbnail(Path::new("relative.png")), None);
    }

    #[test]
    fn a_screenshot_can_be_copied_and_a_recording_cannot() {
        assert!(actions(Kind::Screenshot).contains(&"copy"));
        assert!(!actions(Kind::Recording).contains(&"copy"));
        assert_eq!(&actions(Kind::Recording)[..2], &["default", "Open"]);
    }
}
