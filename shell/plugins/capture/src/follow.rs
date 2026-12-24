//! Hears a running worker through its state file without reading the file on the plugin thread.
//!
//! A plugin cannot read a program's output while the program runs (`gnoblin_core::process` hands over what it printed when it
//! ends), so the worker also writes its latest event to a file. A [`Follower`] is a thread of the plugin that looks at that file
//! every [`POLL_MS`] and, when its text changed, posts it to the plugin thread, where the callback of the job is called. The plugin
//! thread does no file I/O and is woken only when there is something to hear. `design/surfaces/capture.md` ("What Gnoblin lacks, and
//! what the tool does about it", the row on a program's output as a stream) says why this is a poll, and what Gnoblin would have to
//! offer for it to go.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use bingux_shell_host::Worker;
use gnoblin::Host;

/// How often the file is looked at.
pub const POLL_MS: u64 = 200;

/// What a job does with the text of its state file, by the job's number.
type Heard = Rc<dyn Fn(&str)>;

thread_local! {
    /// The jobs that are followed. Every native plugin shares one thread, but each library has its own thread-locals, so what a thread's
    /// post reaches is looked up here.
    static FOLLOWED: RefCell<HashMap<u64, Heard>> = RefCell::new(HashMap::new());
}

/// A thread that follows the state file of job `id`, until it is dropped.
pub struct Follower {
    id: u64,
    _worker: Option<Worker>,
}

impl Follower {
    /// Starts following `state`: `heard` is called on the plugin thread with the text each time it changes. A thread that cannot be
    /// started leaves the job unfollowed, which is reported to the caller as the reason.
    ///
    /// # Errors
    ///
    /// The thread could not be started.
    pub fn start(host: &Host, id: u64, state: PathBuf, heard: Heard) -> Result<Self, String> {
        let poster = host.poster();
        let worker = Worker::spawn(
            "capture-state",
            || {},
            move |stop| {
                let mut last = String::new();
                while !stop.sleep(Duration::from_millis(POLL_MS)) {
                    let Ok(text) = std::fs::read_to_string(&state) else {
                        continue;
                    };
                    if text == last {
                        continue;
                    }
                    last.clone_from(&text);
                    let posted = poster.post(move |g| {
                        bingux_shell_host::watch(g, "capture-state", || deliver(id, &text));
                    });
                    if posted.is_err() {
                        // The generation has retired.
                        break;
                    }
                }
            },
        )
        .map_err(|error| error.to_string())?;
        FOLLOWED.with(|followed| followed.borrow_mut().insert(id, heard));
        Ok(Self {
            id,
            _worker: Some(worker),
        })
    }
}

impl Drop for Follower {
    fn drop(&mut self) {
        FOLLOWED.with(|followed| followed.borrow_mut().remove(&self.id));
    }
}

/// Gives `text` to the job `id`, on the plugin thread; nothing when the job is no longer followed.
fn deliver(id: u64, text: &str) {
    let heard = FOLLOWED.with(|followed| followed.borrow().get(&id).cloned());
    if let Some(heard) = heard {
        heard(text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_job_hears_its_text_while_it_is_followed_and_not_after() {
        let heard: Rc<RefCell<Vec<String>>> = Rc::default();
        let kept = Rc::clone(&heard);
        FOLLOWED.with(|followed| {
            followed.borrow_mut().insert(
                7,
                Rc::new(move |text: &str| kept.borrow_mut().push(text.to_owned())),
            );
        });
        deliver(7, "one");
        deliver(8, "for another job");
        assert_eq!(*heard.borrow(), ["one"]);
        FOLLOWED.with(|followed| followed.borrow_mut().remove(&7));
        deliver(7, "two");
        assert_eq!(heard.borrow().len(), 1);
    }
}
