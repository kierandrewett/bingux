//! The clipboard, with an image: the program that owns it (`helpers/image-clipboard`) holds the selection through
//! `ext-data-control-v1` until another program takes it, so the picture outlives the worker.

use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

/// Starts `owner` for the picture at `path` and waits for it to say it holds the clipboard.
pub fn copy_image(owner: &Path, mime: &str, path: &Path) -> Result<(), String> {
    let mut command = Command::new(owner);
    command
        .arg(mime)
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = std::os::unix::process::CommandExt::process_group(&mut command, 0)
        .spawn()
        .map_err(|error| format!("The clipboard owner could not be started: {error}"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "The clipboard owner has no output".to_owned())?;
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let _ = BufReader::new(stdout).read_line(&mut line);
        let _ = sender.send(line);
    });
    match receiver.recv_timeout(Duration::from_secs(4)) {
        Ok(line) if line.trim() == "ready" => Ok(()),
        _ => {
            let _ = child.kill();
            let _ = child.wait();
            Err("The Wayland clipboard owner did not start".to_owned())
        }
    }
}
