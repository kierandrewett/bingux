//! The plugin: reads its block, makes the backdrop of every output and the card of the primary one, and runs the greeter.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

use bingux_shell_host::{
    Anchor, Attach, Band, Content, LateWaker, Nid, OutputInfo, Outputs, Say, Shell, Size, Stage,
    SurfaceSpec,
};
use gnoblin::config::Block;
use gnoblin::tree::schema::gnoblin::session;
use gnoblin::{Gnoblin, Host, LogLevel};

use crate::commands::Commands;
use crate::content::{BackdropContent, CardContent, card_look, place};
use crate::core::Core;
use crate::greeter::Msg;
use crate::link::Link;
use crate::ui::Bus;

/// What the block of the plugin says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    /// greetd's socket: the block's `socket`, else `$GREETD_SOCK`. None says that sign-in is not available.
    pub socket: Option<PathBuf>,
    /// The program that lists the accounts and the sessions and remembers the choice.
    pub session_program: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            socket: None,
            session_program: "bingux-session".to_owned(),
        }
    }
}

fn text(block: &Block, name: &str) -> Option<String> {
    block
        .get(name)
        .ok()
        .flatten()
        .and_then(|node| node.string().ok())
        .map(str::to_owned)
        .filter(|value| !value.is_empty())
}

impl Config {
    /// The settings of the block: `socket` and `session-program`. `greetd_sock` is `$GREETD_SOCK`, which the block's `socket` beats.
    pub fn read(block: &Block, greetd_sock: Option<String>) -> Self {
        Self {
            socket: text(block, "socket")
                .or(greetd_sock.filter(|path| !path.is_empty()))
                .map(PathBuf::from),
            session_program: text(block, "session-program")
                .unwrap_or_else(|| Self::default().session_program),
        }
    }
}

/// The outputs as the compositor has them now.
pub fn read_outputs(host: &Host) -> Vec<OutputInfo> {
    host.outputs()
        .map(|screens| {
            screens
                .iter()
                .map(|screen| OutputInfo {
                    id: Nid(screen.id().0),
                    connector: screen.get_text("connector").unwrap_or_default(),
                    x: screen.get_f64("x").unwrap_or(0.0),
                    y: screen.get_f64("y").unwrap_or(0.0),
                    width: screen.get_f64("width").unwrap_or(0.0),
                    height: screen.get_f64("height").unwrap_or(0.0),
                    scale: screen.get_f64("output_scale").unwrap_or(1.0),
                    enabled: screen.get_bool("enabled").unwrap_or(true),
                    primary: screen.get_bool("primary").unwrap_or(false),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The primary output, else the first one that is on, else a 1920 by 1080 one.
pub fn primary_of(outputs: &[OutputInfo]) -> OutputInfo {
    outputs
        .iter()
        .find(|output| output.enabled && output.primary)
        .or_else(|| outputs.iter().find(|output| output.enabled))
        .cloned()
        .unwrap_or(OutputInfo {
            id: Nid(0),
            connector: String::new(),
            x: 0.0,
            y: 0.0,
            width: 1920.0,
            height: 1080.0,
            scale: 1.0,
            enabled: true,
            primary: true,
        })
}

/// Puts the backdrop and the card on `shell`. `output` is the display the card is sized for until the host says which one it is
/// on.
pub fn install<S: Stage>(shell: &mut Shell<S>, core: &Rc<RefCell<Core>>, output: &OutputInfo) {
    // The picture, the tint and the scrim on every output, under everything (`KioskScreen.qml:48-95`). It takes no input.
    let mut backdrop = SurfaceSpec::new(
        "bingux-greeter-backdrop",
        Band::Bottom,
        Anchor {
            top: true,
            right: true,
            bottom: true,
            left: true,
        },
        Size::default(),
    );
    backdrop.input = false;
    backdrop.outputs = Outputs::All;
    let made = Rc::clone(core);
    shell.add_surface(
        backdrop,
        Box::new(move |attach: &Attach| -> Box<dyn Content> {
            Box::new(BackdropContent::new(&made, attach))
        }),
    );

    let (_, size, margin) = place(output, true);
    let mut spec = SurfaceSpec::new(
        "bingux-greeter",
        Band::Bottom,
        Anchor {
            top: true,
            right: false,
            bottom: false,
            left: true,
        },
        size,
    );
    spec.margin = margin;
    spec.outputs = Outputs::Primary;
    spec.look = card_look(
        &bingux_ui::embed::Appearance::default(),
        &bingux_shell_host::Caps::default(),
    );
    let surface = Rc::new(Cell::new(None));
    let (made, slot) = (Rc::clone(core), Rc::clone(&surface));
    let id = shell.add_surface(
        spec,
        Box::new(move |attach: &Attach| -> Box<dyn Content> {
            Box::new(CardContent::new(Rc::clone(&made), attach, Rc::clone(&slot)))
        }),
    );
    surface.set(Some(id));
}

/// Runs the plugin until the compositor stops it.
///
/// # Errors
///
/// A subscription to the compositor was refused.
pub fn run(g: &Gnoblin) -> gnoblin::Result<()> {
    let config = Config::read(&g.config()?, std::env::var("GREETD_SOCK").ok());
    let late = LateWaker::new();
    let output = primary_of(&read_outputs(g.host()));
    let (metrics, _, _) = place(&output, true);
    let host = g.host().clone();
    host.say(
        LogLevel::Info,
        &match &config.socket {
            Some(socket) => format!("greetd-greeter: greetd is at {}", socket.display()),
            None => "greetd-greeter: no greetd socket: sign-in is not available".to_owned(),
        },
    );
    let link = Link::open(config.socket.clone(), late.clone());
    let report_host = host.clone();
    let commands =
        Commands::new(config.session_program.clone(), late.clone()).reporting(move |text| {
            report_host.say(LogLevel::Warn, &format!("greetd-greeter: {text}"));
        });
    // greetd starts the person's session once the greeter ends: the greeter's session is the compositor, so it logs out.
    let end_host = host.clone();
    let end = move |bus: &Bus| {
        let refused = bus.clone();
        let refused_host = end_host.clone();
        let failed = move |why: String| {
            refused_host.say(
                LogLevel::Warn,
                &format!("greetd-greeter: the greeter's session did not end: {why}"),
            );
            refused.push(Msg::HandoverFailed);
        };
        let answered = failed.clone();
        let call = end_host.call_verb_with(
            session::CLASS,
            session::function::LOGOUT,
            &[],
            move |answer| {
                if let Some(error) = answer.error {
                    answered(error);
                }
            },
        );
        if let Err(error) = call {
            failed(error.to_string());
        }
    };
    let mut greeter = Core::new(link, commands, metrics, end);
    greeter.wake_on_messages(late.clone());
    let core = Rc::new(RefCell::new(greeter));
    let kept = Rc::clone(&core);
    bingux_shell_host::start(g, move |shell| {
        shell.bind(&late);
        install(shell, &kept, &output);
        kept.borrow_mut().start();
    })?;
    // The plugin's state lives in the closure above and in the contents; the shell holds them until the generation retires.
    drop(core);
    Ok(())
}
