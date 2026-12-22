//! What the dock knows of programs it started (`Dock.qml:981-1121, 1609-1656`): the attempts that wait for a window, and the
//! failures a tile shows.
//!
//! A launch is an *attempt* from the click until a window of the group that was not there before appears, or the deadline passes
//! (20 s). A deadline that passes with no window is a failure the dock reports, unless the launch came from somewhere else (search,
//! a notification) that reports its own. A failure stays on the tile for five minutes or until the app shows a window.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use crate::windows::WindowId;

/// How long an attempt waits for a window (`Theme.dockLaunchTimeout`).
pub const TIMEOUT: Duration = Duration::from_secs(20);
/// How long a failure stays on its tile.
pub const FAILURE_TTL: Duration = Duration::from_secs(5 * 60);
/// How often attempts and failures are looked at (the QML's timer).
pub const SWEEP: Duration = Duration::from_millis(250);

/// The message of a launch whose window never came.
pub const NO_WINDOW: &str = "No new application window appeared. The app may still be starting or running in the background.";
/// The message of a launch of an app whose entry is gone.
pub const NOT_FOUND: &str =
    "The installed application could not be found. It may have been removed.";

/// Who reports a launch that fails.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reporter {
    /// The dock: a toast and a failure on the tile.
    Dock,
    /// The surface that started it: the dock only shows the pill until the window comes or the time is up.
    Other,
}

/// A launch waiting for its window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attempt {
    pub serial: u64,
    pub name: String,
    /// The group's windows when it started: any other is the new one.
    pub windows: Vec<WindowId>,
    pub deadline: Instant,
    pub reporter: Reporter,
}

/// A launch that did not give a window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub message: String,
    pub windows: Vec<WindowId>,
    pub expires: Instant,
}

/// What a failed launch asks the dock to tell the person.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    /// The group, which a retry launches again.
    pub group: String,
    /// "Could not open <name>".
    pub name: String,
    pub message: String,
}

/// The attempts and failures of every group.
#[derive(Clone, Debug, Default)]
pub struct Launches {
    attempts: BTreeMap<String, Attempt>,
    failures: BTreeMap<String, Failure>,
    sequence: u64,
}

impl Launches {
    pub fn attempt(&self, group: &str) -> Option<&Attempt> {
        self.attempts.get(group)
    }

    pub fn failure(&self, group: &str) -> Option<&Failure> {
        self.failures.get(group)
    }

    pub fn launching(&self, group: &str) -> bool {
        self.attempts.contains_key(group)
    }

    pub fn any(&self) -> bool {
        !self.attempts.is_empty() || !self.failures.is_empty()
    }

    pub fn clear_failure(&mut self, group: &str) {
        self.failures.remove(group);
    }

    /// Starts an attempt for `group`, clearing the failure it had; returns its serial.
    pub fn begin(
        &mut self,
        group: &str,
        name: &str,
        windows: Vec<WindowId>,
        reporter: Reporter,
        now: Instant,
    ) -> u64 {
        self.clear_failure(group);
        self.sequence += 1;
        self.attempts.insert(
            group.to_owned(),
            Attempt {
                serial: self.sequence,
                name: name.to_owned(),
                windows,
                deadline: now + TIMEOUT,
                reporter,
            },
        );
        self.sequence
    }

    /// Ends an attempt a person cancelled; whether there was one.
    pub fn cancel(&mut self, group: &str) -> bool {
        self.attempts.remove(group).is_some()
    }

    /// Ends the attempt of an external launch that reports for itself, when it says it is over.
    pub fn end_external(&mut self, group: &str) {
        if self
            .attempts
            .get(group)
            .is_some_and(|attempt| attempt.reporter == Reporter::Other)
        {
            self.attempts.remove(group);
        }
    }

    /// A launch failed. A failure of an attempt that was replaced since (`serial`) or that already gave a window is ignored.
    pub fn fail(
        &mut self,
        group: &str,
        serial: u64,
        message: &str,
        windows_now: &[WindowId],
        name: &str,
        now: Instant,
    ) -> Option<Notice> {
        let attempt = self.attempts.get(group)?;
        if attempt.serial != serial {
            return None;
        }
        if windows_now
            .iter()
            .any(|window| !attempt.windows.contains(window))
        {
            return None;
        }
        let attempt = self.attempts.remove(group)?;
        self.failures.insert(
            group.to_owned(),
            Failure {
                message: message.to_owned(),
                windows: attempt.windows,
                expires: now + FAILURE_TTL,
            },
        );
        Some(Notice {
            group: group.to_owned(),
            name: if name.is_empty() {
                attempt.name
            } else {
                name.to_owned()
            },
            message: message.to_owned(),
        })
    }

    /// The timer: an attempt whose group has a window it did not have ends; one past its deadline fails (or, for another surface's
    /// launch, ends); a failure that is old or has been overtaken by a window goes. `windows` is each group's windows now, `name`
    /// what a group is called. Returns the notices to show.
    pub fn sweep(
        &mut self,
        now: Instant,
        windows: &dyn Fn(&str) -> Vec<WindowId>,
        name: &dyn Fn(&str) -> String,
    ) -> Vec<Notice> {
        let mut notices = Vec::new();
        let ids: Vec<String> = self.attempts.keys().cloned().collect();
        for id in &ids {
            let Some(attempt) = self.attempts.get(id) else {
                continue;
            };
            if windows(id)
                .iter()
                .any(|window| !attempt.windows.contains(window))
            {
                self.attempts.remove(id);
                self.failures.remove(id);
            }
        }
        for id in ids {
            let Some(attempt) = self.attempts.get(&id) else {
                continue;
            };
            if now < attempt.deadline {
                continue;
            }
            match attempt.reporter {
                Reporter::Other => {
                    self.attempts.remove(&id);
                }
                Reporter::Dock => {
                    let serial = attempt.serial;
                    let current = windows(&id);
                    if let Some(notice) =
                        self.fail(&id, serial, NO_WINDOW, &current, &name(&id), now)
                    {
                        notices.push(notice);
                    }
                }
            }
        }
        let ids: Vec<String> = self.failures.keys().cloned().collect();
        for id in ids {
            let Some(failure) = self.failures.get(&id) else {
                continue;
            };
            if now >= failure.expires
                || windows(&id)
                    .iter()
                    .any(|window| !failure.windows.contains(window))
            {
                self.failures.remove(&id);
            }
        }
        notices
    }

    /// When the timer next has to look: a quarter of a second on while anything is waiting.
    pub fn next_sweep(&self, last: Instant) -> Option<Instant> {
        self.any().then_some(last + SWEEP)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn none(_: &str) -> Vec<WindowId> {
        Vec::new()
    }

    fn named(id: &str) -> String {
        id.to_owned()
    }

    #[test]
    fn a_new_window_ends_the_attempt_and_clears_an_old_failure() {
        let mut launches = Launches::default();
        let now = Instant::now();
        launches.begin("app", "App", vec![WindowId(1)], Reporter::Dock, now);
        launches.failures.insert(
            "app".to_owned(),
            Failure {
                message: String::new(),
                windows: vec![WindowId(1)],
                expires: now + FAILURE_TTL,
            },
        );
        let notices = launches.sweep(now, &|_| vec![WindowId(1), WindowId(2)], &named);
        assert!(notices.is_empty());
        assert!(!launches.launching("app"));
        assert!(launches.failure("app").is_none());
    }

    #[test]
    fn an_attempt_past_its_deadline_fails_with_a_toast_for_the_dock_and_quietly_for_others() {
        let mut launches = Launches::default();
        let now = Instant::now();
        launches.begin("mine", "Mine", Vec::new(), Reporter::Dock, now);
        launches.begin("theirs", "Theirs", Vec::new(), Reporter::Other, now);
        assert!(
            launches
                .sweep(now + TIMEOUT - SWEEP, &none, &named)
                .is_empty()
        );
        let notices = launches.sweep(now + TIMEOUT, &none, &named);
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0].group, "mine");
        assert_eq!(notices[0].message, NO_WINDOW);
        assert!(launches.failure("mine").is_some());
        assert!(launches.failure("theirs").is_none());
        assert!(!launches.launching("theirs"));
    }

    #[test]
    fn a_failure_goes_after_five_minutes_or_when_a_window_comes() {
        let mut launches = Launches::default();
        let now = Instant::now();
        launches.begin("app", "App", Vec::new(), Reporter::Dock, now);
        let serial = launches.attempt("app").unwrap().serial;
        launches.fail("app", serial, "no", &[], "", now);
        launches.sweep(now + FAILURE_TTL - SWEEP, &none, &named);
        assert!(launches.failure("app").is_some());
        launches.sweep(now + FAILURE_TTL, &none, &named);
        assert!(launches.failure("app").is_none());

        launches.begin("app", "App", Vec::new(), Reporter::Dock, now);
        let serial = launches.attempt("app").unwrap().serial;
        launches.fail("app", serial, "no", &[], "", now);
        launches.sweep(now, &|_| vec![WindowId(5)], &named);
        assert!(launches.failure("app").is_none());
    }

    #[test]
    fn a_failure_of_a_replaced_attempt_or_of_one_that_got_its_window_is_ignored() {
        let mut launches = Launches::default();
        let now = Instant::now();
        let first = launches.begin("app", "App", Vec::new(), Reporter::Dock, now);
        let second = launches.begin("app", "App", Vec::new(), Reporter::Dock, now);
        assert!(launches.fail("app", first, "late", &[], "", now).is_none());
        assert!(
            launches
                .fail("app", second, "late", &[WindowId(3)], "", now)
                .is_none()
        );
        assert!(launches.launching("app"));
        let notice = launches.fail("app", second, "broke", &[], "", now).unwrap();
        assert_eq!(notice.name, "App");
        assert!(!launches.launching("app"));
    }

    #[test]
    fn beginning_clears_the_failure_and_ending_an_external_launch_leaves_the_docks_own() {
        let mut launches = Launches::default();
        let now = Instant::now();
        launches.begin("app", "App", Vec::new(), Reporter::Dock, now);
        let serial = launches.attempt("app").unwrap().serial;
        launches.fail("app", serial, "no", &[], "", now);
        launches.begin("app", "App", Vec::new(), Reporter::Other, now);
        assert!(launches.failure("app").is_none());
        launches.end_external("app");
        assert!(!launches.launching("app"));
        launches.begin("app", "App", Vec::new(), Reporter::Dock, now);
        launches.end_external("app");
        assert!(launches.launching("app"));
        assert!(launches.cancel("app"));
        assert!(!launches.cancel("app"));
    }
}
