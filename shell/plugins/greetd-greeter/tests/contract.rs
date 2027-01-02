//! Contract tests of the greeter plugin: its backdrop and card against Gnoblin's test compositor, a stand-in for greetd that speaks
//! the real protocol (4-byte native-order length, JSON) and a stand-in for `bingux-session`.
//!
//! They assert what pixels cannot show: where the card is for an output's size, that it takes the keyboard, what greetd hears (the
//! conversation, the cancel after a refusal, the session to start and its environment), what is written before the session starts,
//! and that the greeter's own session ends once greetd took the person's. What the pages look like is the component tests' and the
//! session test's. The greetd stand-in is a thread on a socket in a temporary directory, so the plugin's own connection code runs
//! unchanged.
#[path = "../../../host/tests/support/mod.rs"]
mod support;

use std::cell::{Cell, RefCell};
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use bingux_shell_greetd_greeter::auth::State;
use bingux_shell_greetd_greeter::commands::Commands;
use bingux_shell_greetd_greeter::content::place;
use bingux_shell_greetd_greeter::core::Core;
use bingux_shell_greetd_greeter::greeter::Msg;
use bingux_shell_greetd_greeter::link::Link;
use bingux_shell_greetd_greeter::plugin::install;
use bingux_shell_greetd_greeter::ui::Bus;
use bingux_shell_host::{LateWaker, Nid, OutputInfo, Stage};
use serde_json::{Value, json};
use support::Rig;

const OUTPUT: u64 = 40;
const PASSWORD: &str = "secret";
const CODE: &str = "123456";

/// What the stand-in greetd heard, in order, with whether the choice file was written when a session was asked for.
#[derive(Clone, Default)]
struct Heard(Arc<Mutex<Vec<(Value, bool)>>>);

impl Heard {
    fn of(&self, kind: &str) -> Vec<Value> {
        self.0
            .lock()
            .expect("lock")
            .iter()
            .filter(|(request, _)| request["type"] == kind)
            .map(|(request, _)| request.clone())
            .collect()
    }

    fn kinds(&self) -> Vec<String> {
        self.0
            .lock()
            .expect("lock")
            .iter()
            .map(|(request, _)| request["type"].as_str().unwrap_or("").to_owned())
            .collect()
    }

    /// Whether the choice was written when the first `start_session` came.
    fn written_before_start(&self) -> Option<bool> {
        self.0
            .lock()
            .expect("lock")
            .iter()
            .find(|(request, _)| request["type"] == "start_session")
            .map(|(_, written)| *written)
    }
}

fn read_frame(stream: &mut UnixStream) -> Option<Value> {
    let mut header = [0_u8; 4];
    stream.read_exact(&mut header).ok()?;
    let mut body = vec![0_u8; u32::from_ne_bytes(header) as usize];
    stream.read_exact(&mut body).ok()?;
    serde_json::from_slice(&body).ok()
}

fn write_frame(stream: &mut UnixStream, value: &Value) {
    let body = value.to_string().into_bytes();
    let mut frame = (body.len() as u32).to_ne_bytes().to_vec();
    frame.extend(body);
    let _ = stream.write_all(&frame);
}

fn message(kind: &str, text: &str) -> Value {
    json!({"type": "auth_message", "auth_message_type": kind, "auth_message": text})
}

/// greetd for the accounts of `bingux-session users`: `luna` (a password, `secret`), `ada` (the password, then a visible one-time
/// code, `123456`), `mallory` (a locked-account message, then a password that never works) and `rex` (a good password, then an
/// expired account).
fn converse(mut stream: UnixStream, heard: Heard, remembered: PathBuf) {
    let mut user = String::new();
    let mut steps: Vec<(&str, &str)> = Vec::new();
    let mut at = 0;
    let mut answers: Vec<String> = Vec::new();
    while let Some(request) = read_frame(&mut stream) {
        heard
            .0
            .lock()
            .expect("lock")
            .push((request.clone(), remembered.exists()));
        match request["type"].as_str() {
            Some("create_session") => {
                user = request["username"].as_str().unwrap_or("").to_owned();
                steps = match user.as_str() {
                    "ada" => vec![("secret", "Password: "), ("visible", "One-time code: ")],
                    "mallory" => vec![
                        ("error", "The account is locked due to 3 failed logins."),
                        ("secret", "Password: "),
                    ],
                    _ => vec![("secret", "Password: ")],
                };
                at = 0;
                answers.clear();
                write_frame(&mut stream, &message(steps[0].0, steps[0].1));
            }
            Some("post_auth_message_response") => {
                if matches!(steps[at].0, "secret" | "visible") {
                    answers.push(request["response"].as_str().unwrap_or("").to_owned());
                }
                at += 1;
                if at < steps.len() {
                    write_frame(&mut stream, &message(steps[at].0, steps[at].1));
                    continue;
                }
                let good = answers.first().map(String::as_str) == Some(PASSWORD)
                    && (user != "ada" || answers.last().map(String::as_str) == Some(CODE))
                    && user != "mallory";
                let failure = if good && user == "rex" {
                    Some("pam_acct_mgmt: ACCT_EXPIRED")
                } else if good {
                    None
                } else {
                    Some("pam_authenticate: AUTH_ERR")
                };
                write_frame(
                    &mut stream,
                    &match failure {
                        Some(text) => {
                            json!({"type": "error", "error_type": "auth_error", "description": text})
                        }
                        None => json!({"type": "success"}),
                    },
                );
            }
            Some("cancel_session" | "start_session") => {
                write_frame(&mut stream, &json!({"type": "success"}));
            }
            _ => write_frame(
                &mut stream,
                &json!({"type": "error", "error_type": "error", "description": "unexpected"}),
            ),
        }
    }
}

fn serve(socket: &Path, remembered: PathBuf) -> Heard {
    let listener = UnixListener::bind(socket).expect("a socket");
    let heard = Heard::default();
    let record = heard.clone();
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { return };
            let (record, remembered) = (record.clone(), remembered.clone());
            thread::spawn(move || converse(stream, record, remembered));
        }
    });
    heard
}

/// A `bingux-session` that answers what the greeter asks and writes the choice it is told to remember.
fn session_program(directory: &Path, remembered: &Path) -> PathBuf {
    let path = directory.join("bingux-session");
    let script = format!(
        r#"#!/bin/sh
case "$1" in
  users) echo '{{"users":[{{"name":"luna","displayName":"Luna Lovegood","icon":"","wallpaper":""}},{{"name":"ada","displayName":"Ada Lovelace","icon":"","wallpaper":""}},{{"name":"mallory","displayName":"Mallory Locked","icon":"","wallpaper":""}},{{"name":"rex","displayName":"Rex Expired","icon":"","wallpaper":""}}]}}' ;;
  sessions) echo '{{"sessions":[{{"id":"gnoblin","name":"Gnoblin","comment":"","command":["gnoblin-session"],"desktopNames":"Gnoblin"}},{{"id":"sway","name":"Sway","comment":"","command":["sway"],"desktopNames":"sway"}}]}}' ;;
  recall) echo '{{"user":"luna","session":"gnoblin"}}' ;;
  biometrics) echo '{{"fingerprint":false,"face":false}}' ;;
  remember) echo "$2 $3" > '{remembered}'; echo '{{}}' ;;
esac
"#,
        remembered = remembered.display()
    );
    std::fs::write(&path, script).expect("a script");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("executable");
    path
}

struct Fixture {
    rig: Rig,
    core: Rc<RefCell<Core>>,
    heard: Heard,
    late: LateWaker,
    ended: Rc<Cell<bool>>,
    remembered: PathBuf,
    _directory: tempfile::TempDir,
}

fn output() -> OutputInfo {
    OutputInfo {
        id: Nid(OUTPUT),
        connector: "DP-1".to_owned(),
        x: 0.0,
        y: 0.0,
        width: 1920.0,
        height: 1080.0,
        scale: 1.0,
        enabled: true,
        primary: true,
    }
}

fn fixture(with_greetd: bool) -> Fixture {
    let directory = tempfile::tempdir().expect("a directory");
    let socket = directory.path().join("greetd.sock");
    let remembered = directory.path().join("remembered");
    let heard = if with_greetd {
        serve(&socket, remembered.clone())
    } else {
        Heard::default()
    };
    let program = session_program(directory.path(), &remembered);
    let late = LateWaker::new();
    let mut rig = Rig::new(&[(OUTPUT, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)]);
    let (metrics, _, _) = place(&output(), true);
    let ended = Rc::new(Cell::new(false));
    let end = Rc::clone(&ended);
    let link = Link::open(Some(socket), late.clone());
    let commands = Commands::new(program.display().to_string(), late.clone());
    let core = Rc::new(RefCell::new(Core::new(
        link,
        commands,
        metrics,
        move |_bus: &Bus| {
            end.set(true);
        },
    )));
    core.borrow_mut().wake_on_messages(late.clone());
    rig.shell.bind(&late);
    install(&mut rig.shell, &core, &output());
    core.borrow_mut().start();
    rig.start();
    let mut fixture = Fixture {
        rig,
        core,
        heard,
        late,
        ended,
        remembered,
        _directory: directory,
    };
    fixture.settle();
    fixture
}

impl Fixture {
    fn settle(&mut self) {
        for _ in 0..20 {
            self.rig.advance(Duration::from_millis(25));
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn card(&mut self) -> Nid {
        self.rig.turn();
        self.rig.node("bingux-greeter DP-1")
    }

    /// Takes turns until `done` holds. What it waits on is the state of the plugin, which the stand-in greetd and the stand-in program
    /// change as they answer; the minute is only the bound of a test that would never end, so a machine that is slow to schedule
    /// the stand-ins makes the test slow, not wrong.
    fn until(&mut self, what: &str, mut done: impl FnMut(&Core) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(60);
        while Instant::now() < deadline {
            self.rig.advance(Duration::from_millis(25));
            thread::sleep(Duration::from_millis(2));
            if done(&self.core.borrow()) {
                return;
            }
        }
        let core = self.core.borrow();
        let greeter = core.greeter();
        panic!(
            "{what}: the state is {:?}, the user {:?}, the prompt {:?}, the status {:?}; greetd heard {:?}; warnings {:?}",
            greeter.auth.state(),
            greeter.selected_user,
            greeter.auth.prompt,
            greeter.auth.status,
            self.heard.kinds(),
            self.rig.warnings()
        );
    }

    /// Pushes the messages the way the card's own handlers do and lets the card draw what the page now says.
    fn send(&mut self, messages: impl IntoIterator<Item = Msg>) {
        for message in messages {
            self.core.borrow().bus.push(message);
        }
        self.late.wake();
        self.settle();
    }

    fn tap(&mut self, key: &str) {
        let node = self.card();
        self.rig.comp.key(node.0, key, "", true);
        self.rig.comp.key(node.0, key, "", false);
        self.rig.advance(Duration::from_millis(30));
    }

    /// The keys of `text` and Return as the compositor delivers them in one go: no turn of the plugin runs between them.
    fn type_in_one_frame(&mut self, text: &str) {
        let node = self.card();
        for character in text.chars() {
            let key = character.to_string();
            self.rig.comp.key(node.0, &key, &key, true);
            self.rig.comp.key(node.0, &key, &key, false);
        }
        self.rig.comp.key(node.0, "Return", "", true);
        self.rig.comp.key(node.0, "Return", "", false);
        self.rig.advance(Duration::from_millis(30));
    }

    /// Waits for the remembered account's first question.
    fn asked(&mut self) {
        self.until("the first question", |core| {
            core.greeter().can_submit() && core.greeter().auth.prompt == "Password"
        });
    }
}

#[test]
fn the_card_is_the_compact_kiosk_card_in_its_place_and_takes_the_keyboard() {
    let mut fixture = fixture(true);
    let node = fixture.card();
    let (metrics, _, _) = place(&output(), true);
    let (width, height) = metrics.frame();
    let (x, y) = metrics.origin();
    assert_eq!(fixture.rig.comp.number(node.0, "width"), f64::from(width));
    assert_eq!(fixture.rig.comp.number(node.0, "height"), f64::from(height));
    assert_eq!(fixture.rig.comp.number(node.0, "x"), f64::from(x));
    assert_eq!(fixture.rig.comp.number(node.0, "y"), f64::from(y));
    assert_eq!((width, height), (420.0, 360.0));
    assert_eq!(
        fixture.rig.stage().focus(),
        Some(node),
        "the card has the keyboard"
    );
    let backdrop = fixture.rig.node("bingux-greeter-backdrop DP-1");
    assert_eq!(
        fixture.rig.comp.number(backdrop.0, "width"),
        1920.0,
        "the backdrop covers the output"
    );
    assert_eq!(fixture.rig.warnings(), Vec::<String>::new());
}

#[test]
fn the_accounts_and_the_remembered_choice_start_a_conversation_for_the_remembered_account() {
    let mut fixture = fixture(true);
    fixture.asked();
    {
        let core = fixture.core.borrow();
        let greeter = core.greeter();
        assert_eq!(greeter.catalog.users.len(), 4);
        assert_eq!(greeter.selected_user, "luna");
        assert_eq!(greeter.chrome().title, "Luna Lovegood");
        assert_eq!(greeter.auth.state(), State::Authenticating);
    }
    let created = fixture.heard.of("create_session");
    assert_eq!(created.len(), 1, "one conversation: {created:?}");
    assert_eq!(created[0]["username"], "luna");
}

#[test]
fn a_wrong_password_shows_greetds_words_keeps_the_prompt_open_and_cancels_the_conversation() {
    let mut fixture = fixture(true);
    fixture.asked();
    fixture.send([Msg::Response("wrong".to_owned()), Msg::Submit]);
    fixture.until("the refusal", |core| core.greeter().auth.status_is_error);
    {
        let core = fixture.core.borrow();
        let greeter = core.greeter();
        assert_eq!(greeter.auth.status, "Authentication failed");
        assert!(greeter.can_submit(), "the prompt is open for the next try");
        assert_eq!(greeter.auth.refusals, 1);
        assert!(greeter.response.is_empty(), "the field is cleared");
    }
    let heard = fixture.heard.clone();
    fixture.until("the cancel reached greetd", move |_| {
        !heard.of("cancel_session").is_empty()
    });
    assert_eq!(
        fixture.heard.of("post_auth_message_response")[0]["response"],
        "wrong"
    );
    assert!(fixture.heard.of("start_session").is_empty());
    assert!(!fixture.ended.get());
}

#[test]
fn a_second_try_after_a_refusal_opens_a_new_conversation_and_signs_in() {
    let mut fixture = fixture(true);
    fixture.asked();
    fixture.send([Msg::Response("wrong".to_owned()), Msg::Submit]);
    fixture.until("the refusal", |core| core.greeter().auth.status_is_error);
    fixture.send([Msg::Response(PASSWORD.to_owned()), Msg::Submit]);
    let heard = fixture.heard.clone();
    fixture.until("the second conversation", move |_| {
        heard.of("create_session").len() == 2
    });
    fixture.until("the session started", |core| {
        core.greeter().auth.state() == State::Launched
    });
    assert_eq!(fixture.heard.of("start_session").len(), 1);
}

/// A person who types the whole answer and Return within one frame, or a frame that takes as long as the machine is busy, hands the
/// plugin the letters and Return in one turn: the greeter takes the answer at Return and the field's text is back to what it was
/// before the first letter. The field must still show what the greeter says (nothing), so that the next answer starts empty.
#[test]
fn an_answer_typed_with_its_return_in_one_frame_leaves_the_field_empty_for_the_next_try() {
    let mut fixture = fixture(true);
    fixture.asked();
    fixture.type_in_one_frame("wrongguess");
    fixture.until("the refusal", |core| core.greeter().auth.status_is_error);
    fixture.settle();
    fixture.type_in_one_frame(PASSWORD);
    let heard = fixture.heard.clone();
    fixture.until("the second conversation", move |_| {
        heard.of("create_session").len() == 2
    });
    fixture.until("the session started", |core| {
        core.greeter().auth.state() == State::Launched
    });
    let answers: Vec<Value> = fixture
        .heard
        .of("post_auth_message_response")
        .iter()
        .map(|request| request["response"].clone())
        .collect();
    assert_eq!(
        answers,
        [json!("wrongguess"), json!(PASSWORD)],
        "the second answer is what was typed for it, not added to the first"
    );
}

#[test]
fn the_right_password_remembers_the_choice_then_starts_the_session_and_ends_the_greeters_own() {
    let mut fixture = fixture(true);
    fixture.asked();
    fixture.send([Msg::Response(PASSWORD.to_owned())]);
    fixture.tap("Return");
    fixture.until("the session started", |core| {
        core.greeter().auth.state() == State::Launched
    });
    let started = fixture.heard.of("start_session");
    assert_eq!(started.len(), 1);
    assert_eq!(started[0]["cmd"], json!(["gnoblin-session"]));
    assert_eq!(
        started[0]["env"],
        json!([
            "XDG_SESSION_TYPE=wayland",
            "BINGUX_CONTINUING=1",
            "XDG_SESSION_DESKTOP=gnoblin",
            "XDG_CURRENT_DESKTOP=Gnoblin"
        ])
    );
    assert_eq!(
        std::fs::read_to_string(&fixture.remembered)
            .expect("the choice")
            .trim(),
        "luna gnoblin"
    );
    assert_eq!(
        fixture.heard.written_before_start(),
        Some(true),
        "the choice is written before the session is asked for"
    );
    assert!(fixture.ended.get(), "the greeter's own session ends");
    assert_eq!(
        fixture.core.borrow().greeter().auth.status,
        "Starting Gnoblin…"
    );
}

#[test]
fn another_account_has_its_own_conversation_and_a_second_question_shows_the_answer() {
    let mut fixture = fixture(true);
    fixture.asked();
    fixture.send([Msg::Secondary, Msg::ChooseUser("ada".to_owned())]);
    fixture.until("ada's question", |core| {
        core.greeter().selected_user == "ada" && core.greeter().can_submit()
    });
    let kinds = fixture.heard.kinds();
    assert_eq!(
        &kinds[..3],
        ["create_session", "cancel_session", "create_session"]
    );
    fixture.send([Msg::Response(PASSWORD.to_owned()), Msg::Submit]);
    fixture.until("the code is asked", |core| {
        core.greeter().auth.prompt == "One-time code"
    });
    assert!(fixture.core.borrow().greeter().auth.response_visible);
    fixture.send([Msg::Response(CODE.to_owned()), Msg::Submit]);
    fixture.until("the session started", |core| {
        core.greeter().auth.state() == State::Launched
    });
    assert_eq!(
        std::fs::read_to_string(&fixture.remembered)
            .expect("the choice")
            .trim(),
        "ada gnoblin"
    );
}

#[test]
fn a_locked_account_says_so_while_the_password_prompt_is_open() {
    let mut fixture = fixture(true);
    fixture.asked();
    fixture.send([Msg::Secondary, Msg::ChooseUser("mallory".to_owned())]);
    fixture.until("the message", |core| {
        core.greeter().selected_user == "mallory"
            && core.greeter().auth.status == "The account is locked due to 3 failed logins."
            && core.greeter().can_submit()
    });
    assert!(fixture.core.borrow().greeter().auth.status_is_error);
}

#[test]
fn an_expired_account_shows_the_failure_text_after_the_right_password() {
    let mut fixture = fixture(true);
    fixture.asked();
    fixture.send([Msg::Secondary, Msg::ChooseUser("rex".to_owned())]);
    fixture.until("rex's question", |core| {
        core.greeter().selected_user == "rex" && core.greeter().can_submit()
    });
    fixture.send([Msg::Response(PASSWORD.to_owned()), Msg::Submit]);
    fixture.until("the failure", |core| core.greeter().auth.status_is_error);
    assert_eq!(
        fixture.core.borrow().greeter().auth.status,
        "pam_acct_mgmt: ACCT_EXPIRED"
    );
}

#[test]
fn the_session_the_person_chooses_is_the_one_that_starts_and_is_remembered() {
    let mut fixture = fixture(true);
    fixture.asked();
    fixture.send([Msg::OpenSessions, Msg::ChooseSession(1)]);
    fixture.send([Msg::Response(PASSWORD.to_owned()), Msg::Submit]);
    fixture.until("the session started", |core| {
        core.greeter().auth.state() == State::Launched
    });
    let started = fixture.heard.of("start_session");
    assert_eq!(started[0]["cmd"], json!(["sway"]));
    assert!(
        started[0]["env"]
            .as_array()
            .expect("env")
            .contains(&json!("XDG_CURRENT_DESKTOP=sway"))
    );
    assert_eq!(
        std::fs::read_to_string(&fixture.remembered)
            .expect("the choice")
            .trim(),
        "luna sway"
    );
}

#[test]
fn a_greetd_that_is_not_there_says_that_sign_in_is_not_available() {
    let mut fixture = fixture(false);
    fixture.until("the status", |core| {
        core.greeter().auth.status
            == "Sign-in is not available. Restart the computer and try again."
    });
    let core = fixture.core.borrow();
    assert!(core.greeter().auth.status_is_error);
    assert!(!core.greeter().can_submit());
    assert!(!fixture.ended.get());
}
