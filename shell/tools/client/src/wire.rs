//! One turn of a Wayland connection with a time limit: what `blocking_dispatch` does, without waiting for ever.

use std::time::Duration;

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use wayland_client::backend::WaylandError;
use wayland_client::{Connection, Dispatch, EventQueue};

/// Dispatches what has arrived, then waits up to `timeout` for more and dispatches that.
pub fn pump<S>(
    conn: &Connection,
    queue: &mut EventQueue<S>,
    state: &mut S,
    timeout: Duration,
) -> Result<(), String>
where
    S: 'static,
    S: Dispatch<
            wayland_client::protocol::wl_registry::WlRegistry,
            wayland_client::globals::GlobalListContents,
        >,
{
    let broken =
        |error: &dyn std::fmt::Display| format!("The connection to the compositor failed: {error}");
    queue
        .dispatch_pending(state)
        .map_err(|error| broken(&error))?;
    conn.flush().map_err(|error| broken(&error))?;
    if let Some(guard) = conn.prepare_read() {
        let fd = guard.connection_fd();
        let mut fds = [PollFd::new(&fd, PollFlags::IN)];
        let wait = Timespec {
            tv_sec: i64::try_from(timeout.as_secs()).unwrap_or(i64::MAX),
            tv_nsec: i64::from(timeout.subsec_nanos()),
        };
        // A signal (the stop of a recording is one) ends the wait early: nothing has arrived, and the caller looks again.
        let ready = match poll(&mut fds, Some(&wait)) {
            Ok(ready) => ready,
            Err(rustix::io::Errno::INTR) => 0,
            Err(error) => return Err(broken(&error)),
        };
        let readable = ready > 0 && fds[0].revents().contains(PollFlags::IN);
        if readable {
            match guard.read() {
                Ok(_) => {}
                Err(WaylandError::Io(error)) if error.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(error) => return Err(broken(&error)),
            }
        }
    }
    queue
        .dispatch_pending(state)
        .map_err(|error| broken(&error))?;
    Ok(())
}
