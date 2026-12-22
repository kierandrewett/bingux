//! The terminal: the grid drawn in the Bingux colour scheme with its cursor, a selection, and the history. Every specimen
//! runs a [`TerminalBackend`] of its own that prints a script and echoes what is typed, so the page needs no shell and shows
//! the same screen every time. Click in a specimen to give it the keyboard (the cursor turns from an outline to a block)
//! and type; drag to select; turn the wheel to scroll the history.

use bingux_ui::desktop::desktop_scope;
use bingux_ui::prelude::*;
use bingux_ui::style::{DeskPaint, fill};
use bingux_ui::terminal::{
    BackendInput, BackendIo, ExitInfo, SessionState, TerminalBackend, TerminalSession, terminal,
    use_session_state,
};
use freya::prelude::*;

use crate::model::Spec;

/// A backend that prints a script, then echoes what it is sent and starts a new prompt on every Return.
struct Scripted {
    script: String,
}

impl TerminalBackend for Scripted {
    fn run(self: Box<Self>, io: BackendIo) {
        io.output.started(None);
        io.output.bytes(self.script.clone().into_bytes());
        for message in io.input {
            let BackendInput::Bytes(data) = message else {
                if matches!(message, BackendInput::Close) {
                    break;
                }
                continue;
            };
            let mut echoed = Vec::with_capacity(data.len() + 4);
            for byte in data {
                match byte {
                    b'\r' => echoed.extend_from_slice(b"\r\n\x1b[32m$\x1b[0m "),
                    0x7f => echoed.extend_from_slice(b"\x08 \x08"),
                    other => echoed.push(other),
                }
            }
            io.output.bytes(echoed);
        }
    }
}

/// A box in the shell's panel colour, at the desktop's density: what the terminal sits on in the sidebar.
#[derive(PartialEq)]
struct Surface(Element);

impl Component for Surface {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        rect()
            .width(Size::fill())
            .height(Size::fill())
            .tw(&tokens, &[fill(DeskPaint::Panel.color(&tokens))])
            .child(self.0.clone())
    }
}

pub(super) fn on_panel(child: impl IntoElement) -> Element {
    desktop_scope(Surface(child.into_element()).into_element()).into_element()
}

fn specimen(script: String) -> Element {
    let session =
        use_hook(move || TerminalSession::with_backend(Scripted { script }, 80, 24, 1000));
    on_panel(terminal(session).label("Terminal"))
}

/// A prompt, a listing with colours, and the cursor after the prompt.
fn shell() -> Element {
    specimen(
        "\x1b[1;34mkieran@bingux\x1b[0m:\x1b[1;34m~/dev\x1b[0m$ ls --color\r\n\
         \x1b[1;34mbingux-ui\x1b[0m  \x1b[1;34mgnoblin\x1b[0m  \x1b[0;32mbuild.sh\x1b[0m  notes.md  \x1b[0;31marchive.tar.gz\x1b[0m\r\n\
         \x1b[1;34mkieran@bingux\x1b[0m:\x1b[1;34m~/dev\x1b[0m$ "
            .to_owned(),
    )
}

/// The scheme's sixteen colours, normal and bold, the cube and the ramp, and the attributes.
fn colours() -> Element {
    let mut script = String::new();
    for (name, base) in ["normal", "bold"].iter().zip([0, 1]) {
        script.push_str(&format!("{name:<7}"));
        for colour in 0..8 {
            script.push_str(&format!("\x1b[{base};{}m {colour} \x1b[0m", 30 + colour));
        }
        script.push_str("\r\n");
    }
    script.push_str("reverse ");
    for colour in 40..48 {
        script.push_str(&format!("\x1b[{colour}m   \x1b[0m"));
    }
    script.push_str("\r\n256     ");
    for colour in (16..232).step_by(6) {
        script.push_str(&format!("\x1b[48;5;{colour}m \x1b[0m"));
    }
    script.push_str("\r\ntrue    ");
    for step in 0..36 {
        script.push_str(&format!(
            "\x1b[48;2;{};{};{}m \x1b[0m",
            step * 7,
            255 - step * 7,
            128
        ));
    }
    script.push_str(
        "\r\n\x1b[1mbold\x1b[0m \x1b[3mitalic\x1b[0m \x1b[4munderline\x1b[0m \x1b[9mstrike\x1b[0m \x1b[7mreverse\x1b[0m \x1b[2mdim\x1b[0m\r\n\
         wide: 日本語 and é + e\u{301}\r\n",
    );
    specimen(script)
}

/// A hundred and twenty lines: the history is kept, and the wheel scrolls it three lines a notch.
fn history() -> Element {
    specimen((1..=120).map(|line| format!("line {line}\r\n")).collect())
}

/// A backend whose program prints a line and ends, as a shell does when asked to exit.
struct Ends;

impl TerminalBackend for Ends {
    fn run(self: Box<Self>, io: BackendIo) {
        io.output.started(Some(4242));
        io.output.bytes(b"$ exit\r\nlogout\r\n".to_vec());
        std::thread::sleep(std::time::Duration::from_millis(700));
        io.output.exited(ExitInfo { code: 0 });
        for message in io.input {
            if matches!(message, BackendInput::Close) {
                break;
            }
        }
    }
}

/// The height of the lifecycle specimen's terminal.
const LIFECYCLE_HEIGHT: f32 = 110.0;

/// The session's state, as an owner shows it: running, then what became of the program.
fn lifecycle() -> Element {
    let session = use_hook(|| TerminalSession::with_backend(Ends, 80, 24, 100));
    let state = use_session_state(&session);
    let line = match state {
        SessionState::Starting => "Starting".to_owned(),
        SessionState::Running { pid } => format!("Running, process {}", pid.unwrap_or(0)),
        SessionState::Exited(info) => format!("Exited with code {}", info.code),
        SessionState::Failed(reason) => format!("Could not start: {reason}"),
    };
    vstack(S2)
        .child(caption(line))
        .child(
            rect()
                .width(Size::fill())
                .height(Size::px(LIFECYCLE_HEIGHT))
                .child(on_panel(terminal(session).label("Terminal"))),
        )
        .into_element()
}

pub const TERMINAL: &[Spec] = &[
    Spec::live("A shell: Click to give it the keyboard, then type", shell).page(180.0),
    Spec::live(
        "The scheme: the sixteen colours, the cube, attributes",
        colours,
    )
    .page(200.0),
    Spec::live("History: the wheel scrolls three lines a notch", history).page(180.0),
];

pub const SESSION: &[Spec] = &[Spec::live(
    "A program that ends: its last output stays and the state says so",
    lifecycle,
)];
