//! `bingux-shell-client`: the Wayland client the shell's plugins start (`design/surfaces/capture.md`, "The worker";
//! `design/surfaces/emoji.md`, "Insertion").
//!
//! A plugin is a library in the compositor's process: it cannot be a Wayland client of its own compositor, and the encoding of a
//! picture or a video must not run on the thread that draws the desktop. So a plugin that needs the screen's pixels or has to type
//! into another app starts this program for the job:
//!
//! | Command                                | Reads                    | Does                                                                |
//! | -------------------------------------- | ------------------------ | ------------------------------------------------------------------- |
//! | `capabilities`                         |                          | prints what the session can capture, as one JSON object             |
//! | `preview --dir DIR --token TOKEN`      | the outputs, as JSON     | takes the frozen pictures of the outputs into `DIR`                 |
//! | `capture [--state FILE]`               | the request, as JSON     | takes a screenshot or records, saves it, copies it and announces it |
//! | `choose-folder`                        |                          | asks the file chooser of the desktop portal for a folder            |
//! | `notify KIND PATH [CLIPBOARD]`         |                          | the notification of a saved capture and its buttons, until closed   |
//! | `notify-failure TEXT`                  |                          | the notification that a capture failed ("Capture failed")           |
//! | `insert-text TEXT`                     |                          | types the text into the focused app's text field as an input method |
//!
//! Every job prints its events as one JSON object a line. A recording ends when the program is sent `SIGTERM` or `SIGINT`.

mod clipboard;
mod events;
mod input;
mod notify;
mod paths;
mod pixels;
mod portal;
mod record;
mod request;
mod shot;
mod wire;
mod wl;

use std::io::Read;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use serde_json::json;

use crate::events::Events;
use crate::request::{Kind, Request};

fn stdin_text() -> Result<String, String> {
    let mut text = String::new();
    std::io::stdin()
        .take(1 << 20)
        .read_to_string(&mut text)
        .map_err(|error| format!("Could not read the request: {error}"))?;
    Ok(text)
}

/// The value of the option `name` in `arguments`.
fn option(arguments: &[String], name: &str) -> Option<String> {
    let at = arguments.iter().position(|argument| argument == name)?;
    arguments.get(at + 1).cloned()
}

fn stop_flag() -> Arc<AtomicBool> {
    let stop = Arc::new(AtomicBool::new(false));
    for signal in [signal_hook::consts::SIGTERM, signal_hook::consts::SIGINT] {
        let _ = signal_hook::flag::register(signal, Arc::clone(&stop));
    }
    stop
}

fn usage() -> ExitCode {
    eprintln!(
        "usage: bingux-shell-client capabilities | preview --dir DIR --token TOKEN | capture [--state FILE] | choose-folder | notify KIND PATH [CLIPBOARD] | notify-failure TEXT | insert-text TEXT"
    );
    ExitCode::from(2)
}

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let Some(command) = arguments.first().map(String::as_str) else {
        return usage();
    };
    match command {
        "capabilities" => {
            println!("{}", shot::capabilities());
            ExitCode::SUCCESS
        }
        "preview" => {
            let (Some(dir), Some(token)) =
                (option(&arguments, "--dir"), option(&arguments, "--token"))
            else {
                return usage();
            };
            let events = Events::new(None);
            let parsed = stdin_text().and_then(|text| {
                serde_json::from_str::<shot::PreviewRequest>(&text)
                    .map_err(|error| format!("Invalid preview request: {error}"))
            });
            match parsed {
                Ok(request) => shot::preview(&request, &PathBuf::from(dir), &token, &events),
                Err(warning) => events.named(
                    "preview",
                    json!({"token": "", "images": {}, "warning": warning}),
                ),
            }
            ExitCode::SUCCESS
        }
        "capture" => {
            let events = Events::new(option(&arguments, "--state").map(PathBuf::from));
            let request = stdin_text().and_then(|text| Request::parse(&text));
            let request = match request {
                Ok(request) => request,
                Err(message) => {
                    events.named("error", json!({"message": message, "partial": ""}));
                    events.clean();
                    return ExitCode::FAILURE;
                }
            };
            let stop = stop_flag();
            let done = match request.kind {
                Kind::Screenshot => shot::screenshot(&request, &events, &stop),
                Kind::Recording => record::record(&request, &events, &stop),
            };
            if !done
                && !request.portal
                && let Some((message, partial)) = events.last_error()
            {
                // The QML told the user of a failure the same way (`notifyError`); a portal request reports it through its result.
                let detail = if partial.is_empty() {
                    message
                } else {
                    format!("{message}\nPartial recording preserved: {partial}")
                };
                let _ = notify::message("Capture failed", &detail);
            }
            events.clean();
            if done {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        "choose-folder" => {
            let chooser = portal::Chooser::Folder {
                title: "Choose the folder captures are saved in",
            };
            match portal::choose(&chooser) {
                Ok(Some(paths)) if !paths.is_empty() => println!("{}", json!({"path": paths[0]})),
                Ok(_) => println!("{}", json!({"cancelled": true})),
                Err(message) => println!("{}", json!({"error": message})),
            }
            ExitCode::SUCCESS
        }
        "notify" => {
            let (Some(kind), Some(path)) = (arguments.get(1), arguments.get(2)) else {
                return usage();
            };
            let kind = match kind.as_str() {
                "screenshot" => Kind::Screenshot,
                "recording" => Kind::Recording,
                _ => return usage(),
            };
            let clipboard = arguments.get(3).map(PathBuf::from);
            match notify::run(std::path::Path::new(path), kind, clipboard) {
                Ok(()) => ExitCode::SUCCESS,
                Err(message) => {
                    eprintln!("bingux-shell-client: {message}");
                    ExitCode::FAILURE
                }
            }
        }
        "notify-failure" => {
            let Some(text) = arguments.get(1) else {
                return usage();
            };
            match notify::message("Capture failed", text) {
                Ok(()) => ExitCode::SUCCESS,
                Err(message) => {
                    eprintln!("bingux-shell-client: {message}");
                    ExitCode::FAILURE
                }
            }
        }
        "insert-text" => {
            let Some(text) = arguments.get(1) else {
                return usage();
            };
            match input::insert(text, std::time::Duration::from_secs(3)) {
                Ok(()) => ExitCode::SUCCESS,
                Err(message) => {
                    eprintln!("bingux-shell-client: {message}");
                    if let Err(error) = notify::message(
                        "Could not insert emoji",
                        message.trim_start_matches("Could not insert emoji: "),
                    ) {
                        eprintln!("bingux-shell-client: {error}");
                    }
                    ExitCode::FAILURE
                }
            }
        }
        _ => usage(),
    }
}
