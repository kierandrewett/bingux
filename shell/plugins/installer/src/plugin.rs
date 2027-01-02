//! The plugin: reads its block, makes the card's surface and the scrim under it, and runs the wizard.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

use bingux_shell_host::{
    Anchor, Attach, Band, Content, LateWaker, Look, Nid, OutputInfo, Outputs, Rgba, Say, Shell,
    Size, Stage, SurfaceSpec,
};
use gnoblin::config::Block;
use gnoblin::{Gnoblin, Host};

use crate::client::Client;
use crate::content::{CardContent, Nothing, card_look, place};
use crate::core::Core;
use crate::exec::{Commands, Programs};

/// What the block of the plugin says.
#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    /// The daemon's socket.
    pub socket: PathBuf,
    /// The height the top bar reserves: the card sits that much lower than the middle (`KioskScreen.qml:148`).
    pub bar_height: f64,
    pub programs: Programs,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            socket: Client::default_socket(),
            bar_height: 32.0,
            programs: Programs::default(),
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
    /// The settings of the block: `socket`, `bar-height`, `nmcli`, `live-switch` and `reboot`.
    pub fn read(block: &Block) -> Self {
        let mut config = Self::default();
        if let Some(socket) = text(block, "socket") {
            config.socket = PathBuf::from(socket);
        }
        if let Some(height) = block
            .get("bar-height")
            .ok()
            .flatten()
            .and_then(|node| node.int().ok())
            .and_then(|number| u32::try_from(number).ok())
        {
            config.bar_height = f64::from(height);
        }
        if let Some(nmcli) = text(block, "nmcli") {
            config.programs.nmcli = nmcli;
        }
        if let Some(program) = text(block, "live-switch") {
            config.programs.live_switch[0] = program;
        }
        if let Some(program) = text(block, "reboot") {
            config.programs.reboot[0] = program;
        }
        config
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

/// Puts the scrim and the card on `shell`. `output` is the display the card is sized for until the host says which one it is on.
pub fn install<S: Stage>(
    shell: &mut Shell<S>,
    core: &Rc<RefCell<Core>>,
    config: &Config,
    output: &OutputInfo,
) {
    // The scrim: black at 0.18 over the whole output, a node effect on a node that draws nothing (`KioskScreen.qml:88-93`).
    let mut scrim = SurfaceSpec::new(
        "bingux-installer-scrim",
        Band::Bottom,
        Anchor {
            top: true,
            right: true,
            bottom: true,
            left: true,
        },
        Size::default(),
    );
    scrim.input = false;
    scrim.draws = false;
    scrim.outputs = Outputs::All;
    scrim.look = Look {
        background: Some(Rgba::new(0, 0, 0, 46)),
        ..Look::default()
    };
    shell.add_surface(
        scrim,
        Box::new(|_: &Attach| -> Box<dyn Content> { Box::new(Nothing) }),
    );

    let (_, size, margin) = place(output, config.bar_height);
    let mut spec = SurfaceSpec::new(
        "bingux-installer",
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
    let (made, slot, bar) = (Rc::clone(core), Rc::clone(&surface), config.bar_height);
    let id = shell.add_surface(
        spec,
        Box::new(move |attach: &Attach| -> Box<dyn Content> {
            Box::new(CardContent::new(
                Rc::clone(&made),
                attach,
                Rc::clone(&slot),
                bar,
            ))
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
    let config = Config::read(&g.config()?);
    let late = LateWaker::new();
    let output = primary_of(&read_outputs(g.host()));
    let (metrics, _, _) = place(&output, config.bar_height);
    let client = Client::new(config.socket.clone(), late.clone());
    let commands = Commands::new(
        config.programs.clone(),
        late.clone(),
        Box::new(g.host().clone()),
    );
    let mut card = Core::new(client, commands, metrics);
    card.wake_on_messages(late.clone());
    let core = Rc::new(RefCell::new(card));
    let kept = Rc::clone(&core);
    let socket = config.socket.clone();
    bingux_shell_host::start(g, move |shell| {
        shell.bind(&late);
        install(shell, &kept, &config, &output);
        kept.borrow_mut().start();
    })?;
    // After the start, which makes the queue that a line of the plugin thread goes into (`Say`): a line written from here to the
    // compositor's log would wait for the log's reader.
    g.note(&format!("installer: the daemon is at {}", socket.display()));
    // The plugin's state lives in the closure above and in the card's content; the shell holds them until the generation retires.
    drop(core);
    Ok(())
}
