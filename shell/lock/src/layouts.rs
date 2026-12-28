//! The keyboard layouts of the bar's selector (`InputSourceSelector.qml`).
//!
//! The seat's layouts belong to the compositor, and only a plugin can read them or switch one. The lock screen is a program, so it
//! asks the top-bar plugin, which holds them for its own selector: `top-bar::keyboard` lists the layouts and the one in use, and
//! `top-bar::keyboard-select TYPE ID` asks the seat for one (`shell/plugins/top-bar/src/plugin.rs`). The lock calls both with
//! `gnoblinctl plugin call`, which the compositor serves to the session's owner while the session is locked. There is no feed and
//! no timer: the list is read when the program starts and when the keyboard first arrives, and again after each choice, which
//! is also how a choice is known to have worked. With no top-bar plugin running there are no layouts, and the bar has no selector.

use std::process::{Command, Stdio};
use std::sync::mpsc::Sender;
use std::time::Duration;

use bingux_statusd_client::input::{Layouts, Source, layouts_of};
use bingux_ui::desktop::{LayoutChoice, LayoutView};
use bingux_ui::session_lock::Poster;
use serde_json::Value;

use crate::app::Msg;

/// The selector's label is cut to this many characters (`InputSourceSelector.qml:26-31`).
const LABEL_CHARS: usize = 12;

/// The export that lists the layouts.
const LIST: &str = "top-bar::keyboard";
/// The export that asks the seat for a layout.
const SELECT: &str = "top-bar::keyboard-select";
/// The one bounded wait: how many times a choice is checked against the seat, and the pause between checks (2 s in all). An export
/// answers in the turn it runs in (`Host::export` takes an `FnMut(&[Val]) -> Result<Val>`), and the seat's `active_input_source`
/// change reaches the plugin in a later turn of the same thread, so `top-bar::keyboard-select` cannot hold its answer until the
/// seat reports the layout: it would block the thread that must deliver that event. The call says only that it was sent, and
/// the wait for the seat to show it is made here, in the lock's worker thread, which blocks nothing else.
const SETTLE_CHECKS: u32 = 50;
const SETTLE_PAUSE: Duration = Duration::from_millis(40);

/// What the bar shows of `layouts` while no change is under way and none has failed, or the layout Super+Space has reached.
/// A layout with no short name is labelled with its id.
pub fn view(
    layouts: &Layouts,
    busy: bool,
    error: Option<String>,
    cycling: Option<usize>,
) -> LayoutView {
    LayoutView {
        choices: layouts
            .sources
            .iter()
            .map(|source| {
                let short = if source.short_name.is_empty() {
                    &source.id
                } else {
                    &source.short_name
                };
                LayoutChoice {
                    short: short.chars().take(LABEL_CHARS).collect(),
                    name: source.display_name.clone(),
                }
            })
            .collect(),
        current: layouts.current,
        busy,
        error,
        cycling,
    }
}

/// What `gnoblinctl --json plugin call` printed: the export's answer text. A bare answer that is not text is kept as the JSON it is.
fn answer_of(output: &[u8]) -> Result<String, String> {
    let printed: Value = serde_json::from_slice(output)
        .map_err(|error| format!("gnoblinctl printed no JSON: {error}"))?;
    match printed.get("answer") {
        Some(Value::String(text)) => Ok(text.clone()),
        Some(other) => Ok(other.to_string()),
        None => Err("gnoblinctl printed no answer".to_owned()),
    }
}

/// Calls the export `name` with `arguments` and returns its answer text. Nothing secret is in a call or an answer.
fn call(name: &str, arguments: &[&str]) -> Result<String, String> {
    let output = Command::new("gnoblinctl")
        .args(["--json", "plugin", "call", "--", name])
        .args(arguments)
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("gnoblinctl could not run: {error}"))?;
    if !output.status.success() {
        let said = String::from_utf8_lossy(&output.stderr);
        return Err(format!("{name}: {}", said.trim()));
    }
    answer_of(&output.stdout)
}

/// The layouts as the seat tells them now. `Ok(None)` is a seat that cannot tell, so no selector.
fn read() -> Result<Option<Layouts>, String> {
    let answer = call(LIST, &[])?;
    let json: Value = serde_json::from_str(&answer)
        .map_err(|error| format!("{LIST} answered no JSON: {error}"))?;
    layouts_of(&json).ok_or_else(|| format!("{LIST} answered layouts that break the contract"))
}

/// Whether `layouts` has `source` in use.
fn in_use(layouts: &Layouts, source: &Source) -> bool {
    layouts
        .current
        .and_then(|index| layouts.sources.get(index))
        .is_some_and(|current| current.kind == source.kind && current.id == source.id)
}

/// Reads the layouts until one has `source` in use, at most `checks` times, with `pause` between reads. Ends with the layouts that
/// show it, or with why they never did.
fn settle(
    source: &Source,
    checks: u32,
    mut read: impl FnMut() -> Result<Option<Layouts>, String>,
    mut pause: impl FnMut(),
) -> Result<Layouts, String> {
    for check in 0..checks {
        if check > 0 {
            pause();
        }
        match read()? {
            Some(layouts) if in_use(&layouts, source) => return Ok(layouts),
            Some(_) => {}
            None => return Err("the seat no longer tells its layouts".to_owned()),
        }
    }
    Err(format!(
        "the seat stayed on another layout than {}:{}",
        source.kind, source.id
    ))
}

/// What `top-bar::keyboard-select` answered: nothing when the call went out, else its reason.
fn sent(answer: &str) -> Result<(), String> {
    let json: Value = serde_json::from_str(answer)
        .map_err(|error| format!("{SELECT} answered no JSON: {error}"))?;
    if json.get("ok").and_then(Value::as_bool) == Some(true) {
        return Ok(());
    }
    Err(json
        .get("error")
        .and_then(Value::as_str)
        .unwrap_or("the plugin refused")
        .to_owned())
}

/// Asks the seat for `source` and waits until the seat shows it. Ends with the layouts as they are then.
fn switch(source: &Source) -> Result<Layouts, String> {
    let answer = call(SELECT, &[source.kind.as_str(), source.id.as_str()])?;
    sent(&answer)?;
    settle(source, SETTLE_CHECKS, read, || {
        std::thread::sleep(SETTLE_PAUSE);
    })
}

/// Logs why a call to the plugin failed, and turns the failure into no value. The program shows what is missing.
fn logged<T>(done: Result<T, String>) -> Option<T> {
    done.map_err(|reason| eprintln!("bingux-lock: keyboard layouts: {reason}"))
        .ok()
}

/// A job for the worker.
enum Job {
    /// Read the layouts and the one in use.
    Read,
    /// Switch to this layout, and read the layouts once the seat shows it.
    Select(Source),
}

/// The thread that talks to the plugin. It runs the jobs in the order they arrive, so a read queued before a choice never
/// reports after it and the program shows what the seat said last. It ends when the worker is dropped.
pub struct Worker {
    jobs: Sender<Job>,
}

impl Worker {
    /// Starts the thread. What it finds is posted to the program: [`Msg::Layouts`] for a read and [`Msg::LayoutChanged`] for a
    /// choice, each with no layouts when the call failed (the reason is logged).
    pub fn start(poster: Poster<Msg>) -> Self {
        let (jobs, queue) = std::sync::mpsc::channel();
        let _ = std::thread::Builder::new()
            .name("lock-layouts".to_owned())
            .spawn(move || {
                for job in queue {
                    poster.post(match job {
                        Job::Read => Msg::Layouts(logged(read()).flatten()),
                        Job::Select(source) => Msg::LayoutChanged(logged(switch(&source))),
                    });
                }
            });
        Self { jobs }
    }

    /// Reads the layouts again.
    pub fn read(&self) {
        let _ = self.jobs.send(Job::Read);
    }

    /// Asks the seat for `source`.
    pub fn select(&self, source: &Source) {
        let _ = self.jobs.send(Job::Select(source.clone()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(id: &str, short: &str, name: &str) -> Source {
        Source {
            kind: "xkb".to_owned(),
            id: id.to_owned(),
            short_name: short.to_owned(),
            display_name: name.to_owned(),
        }
    }

    fn layouts(short: &str) -> Layouts {
        Layouts {
            sources: vec![
                source("gb", short, "English (UK)"),
                source("de", "", "German"),
            ],
            current: Some(1),
        }
    }

    #[test]
    fn the_view_lists_the_layouts_and_the_one_in_use() {
        let view = view(&layouts("en"), false, None, None);
        assert_eq!(view.choices.len(), 2);
        assert_eq!(view.current, Some(1));
        assert_eq!(view.choices[0].name, "English (UK)");
        assert_eq!(view.choices[0].short, "en");
    }

    #[test]
    fn a_layout_with_no_short_name_is_labelled_with_its_id() {
        assert_eq!(
            view(&layouts("en"), false, None, None).choices[1].short,
            "de"
        );
    }

    #[test]
    fn the_label_is_cut_to_twelve_characters() {
        let view = view(&layouts("abcdefghijklmnop"), false, None, None);
        assert_eq!(view.choices[0].short, "abcdefghijkl");
    }

    #[test]
    fn what_is_going_on_is_passed_through() {
        let view = view(&layouts("en"), true, Some("no".to_owned()), Some(0));
        assert!(view.busy);
        assert_eq!(view.error.as_deref(), Some("no"));
        assert_eq!(view.cycling, Some(0));
    }

    #[test]
    fn gnoblinctl_prints_the_answer_of_the_export_as_text() {
        let printed = br#"{"name":"top-bar::keyboard","answer":"{\"ok\":true}"}"#;
        assert_eq!(answer_of(printed).unwrap(), r#"{"ok":true}"#);
        let bare = br#"{"name":"top-bar::keyboard","answer":{"ok":true}}"#;
        assert_eq!(answer_of(bare).unwrap(), r#"{"ok":true}"#);
        assert!(answer_of(b"not json").is_err());
        assert!(answer_of(br#"{"name":"x"}"#).is_err());
    }

    #[test]
    fn a_choice_is_sent_when_the_plugin_says_ok_and_refused_with_its_reason_otherwise() {
        assert_eq!(sent(r#"{"ok":true}"#), Ok(()));
        assert_eq!(
            sent(r#"{"ok":false,"error":"the seat lists no keyboard layout xkb:zz"}"#),
            Err("the seat lists no keyboard layout xkb:zz".to_owned())
        );
        assert!(sent(r#"{"ok":false}"#).is_err());
        assert!(sent("ok").is_err());
    }

    #[test]
    fn a_choice_settles_on_the_first_read_that_shows_it() {
        let wanted = source("de", "", "German");
        let mut seen = 0;
        let mut pauses = 0;
        let settled = settle(
            &wanted,
            50,
            || {
                seen += 1;
                // The seat is still on the first layout for two reads.
                let mut layouts = layouts("en");
                layouts.current = Some(if seen < 3 { 0 } else { 1 });
                Ok(Some(layouts))
            },
            || pauses += 1,
        )
        .unwrap();
        assert_eq!(settled.current, Some(1));
        assert_eq!((seen, pauses), (3, 2));
    }

    #[test]
    fn a_choice_the_seat_never_shows_fails_after_the_checks_it_was_given() {
        let wanted = source("de", "", "German");
        let mut reads = 0;
        let mut first = layouts("en");
        first.current = Some(0);
        let failed = settle(
            &wanted,
            4,
            || {
                reads += 1;
                Ok(Some(first.clone()))
            },
            || {},
        );
        assert!(failed.is_err());
        assert_eq!(reads, 4);
    }

    #[test]
    fn a_seat_that_stops_telling_its_layouts_or_a_failed_read_ends_the_wait_at_once() {
        let wanted = source("de", "", "German");
        assert!(settle(&wanted, 50, || Ok(None), || {}).is_err());
        let mut reads = 0;
        let failed = settle(
            &wanted,
            50,
            || {
                reads += 1;
                Err("no plugin holds the name".to_owned())
            },
            || {},
        );
        assert_eq!(failed, Err("no plugin holds the name".to_owned()));
        assert_eq!(reads, 1);
    }
}
