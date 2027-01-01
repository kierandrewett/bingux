//! Running another program with a deadline.

use std::ffi::OsStr;
use std::io::Read;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

/// How a command that was given a deadline ended.
pub enum Ran {
    Finished { success: bool, stdout: Vec<u8> },
    TimedOut,
}

/// Runs `command` with its standard output captured and waits `timeout` for it; a command that is still running then is killed.
pub fn run_with_timeout<S: AsRef<OsStr>>(command: &[S], timeout: Duration) -> std::io::Result<Ran> {
    let mut child = Command::new(&command[0])
        .args(&command[1..])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut stream = child.stdout.take();
    let reader = thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(stream) = stream.as_mut() {
            let _ = stream.read_to_end(&mut bytes);
        }
        bytes
    });
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Ran::Finished {
                success: status.success(),
                stdout: reader.join().unwrap_or_default(),
            });
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(Ran::TimedOut);
        }
        thread::sleep(Duration::from_millis(10));
    }
}
