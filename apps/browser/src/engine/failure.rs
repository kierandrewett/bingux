//! What the page says when the engine itself is gone.

use bingux_ui::icons::Icon;
use bingux_ui::prelude::tr;
use bingux_ui::web_view::FailureCause;

/// The page that stands in the whole window when the engine is gone: nothing
/// in the window can work without it, and what to do depends on why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnginePage {
    pub icon: Icon,
    pub title: String,
    pub text: String,
    /// How it ended, for the person who searches for it; empty when there is nothing to say.
    pub detail: String,
    /// "Start again" is offered.
    pub restart: bool,
}

impl EnginePage {
    /// How the engine ended: its exit status, or the signal that ended it.
    fn exit_text(code: u32) -> String {
        match code {
            0 => String::new(),
            129..=192 => tr!("browser-engine-signal-detail", signal = code - 128),
            code => tr!("browser-engine-exit-detail", code = code),
        }
    }

    /// The words of the page for an engine that is gone. `message` is the
    /// engine's or the library's own account; `restartable` says a new engine
    /// may be started.
    pub fn of(cause: FailureCause, message: &str, code: u32, restartable: bool) -> Self {
        let message = message.trim().trim_end_matches('.');
        let restart = if restartable { "yes" } else { "no" };
        let (icon, title, text) = match cause {
            FailureCause::Crashed => (
                Icon::DialogError,
                tr!("browser-engine-crashed-title"),
                tr!("browser-engine-crashed-description", restart = restart),
            ),
            FailureCause::ProtocolViolation => (
                Icon::DialogError,
                tr!("browser-engine-crashed-title"),
                tr!(
                    "browser-engine-violation-description",
                    message = message,
                    restart = restart
                ),
            ),
            FailureCause::ProfileLocked => (
                Icon::DialogWarning,
                tr!("browser-engine-locked-title"),
                tr!("browser-engine-locked-description"),
            ),
            FailureCause::StartFailed => (
                Icon::DialogError,
                tr!("browser-engine-start-failed-title"),
                tr!("browser-engine-start-failed-description", message = message),
            ),
        };
        Self {
            icon,
            title,
            text,
            detail: Self::exit_text(code),
            restart: restartable,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_crash_says_the_tabs_are_kept_when_a_restart_is_safe_and_how_it_ended() {
        crate::locale::register();
        let page = EnginePage::of(
            FailureCause::Crashed,
            "the engine process was killed",
            137,
            true,
        );
        assert!(page.restart);
        assert!(page.text.contains("tabs are kept"));
        assert_eq!(page.detail, "Ended by signal 9");
        let closed = EnginePage::of(FailureCause::Crashed, "gone", 1, false);
        assert!(!closed.restart && closed.text.contains("Close this window"));
        assert_eq!(closed.detail, "Exit status 1");
        assert_eq!(
            EnginePage::of(FailureCause::StartFailed, "x", 0, true).detail,
            "",
            "an engine that never ran has no exit status"
        );
    }

    #[test]
    fn every_cause_has_a_page_with_a_title_and_words() {
        crate::locale::register();
        for cause in [
            FailureCause::Crashed,
            FailureCause::ProtocolViolation,
            FailureCause::ProfileLocked,
            FailureCause::StartFailed,
        ] {
            let page = EnginePage::of(cause, "a message.", 0, false);
            assert!(!page.title.is_empty() && !page.text.is_empty(), "{cause:?}");
        }
        assert!(
            EnginePage::of(
                FailureCause::ProtocolViolation,
                "sent a frame it did not own.",
                0,
                true
            )
            .text
            .contains("sent a frame it did not own")
        );
    }
}
