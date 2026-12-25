//! What the plugin is told: its `config.kdl` block and the environment variables the QML shell read.
//!
//! ```kdl
//! top-bar {
//!     path "/path/to/bingux-shell-top-bar"
//!     clock-seconds false         // show seconds in the clock (desktop.clockSeconds)
//!     metrics true                // the CPU and memory readout (desktop.metrics)
//! }
//! ```

use crate::layout::{Control, RIGHT_ORDER};
use bingux_shell_panes::monitor::{DEFAULT_MONITORS, Monitor};
use gnoblin::config::Block;

/// The plugin's settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    /// `desktop.clockSeconds`: the clock shows seconds and ticks every second.
    pub clock_seconds: bool,
    /// `desktop.metrics`: the metrics pill is in the bar.
    pub metrics: bool,
    /// The optional status indicators shown (`vpn`, `dnd`, `night-light`, `power`): the Control Centre's "show in bar" choices.
    pub controls: Vec<String>,
    /// The monitors the pill shows, in `Monitor::ALL` order.
    pub monitors: Vec<Monitor>,
    /// The controls of the right zone in the order the bar draws them: from `desktop.layout` (`top-right`), or the order saved in
    /// `top-bar.ini` (`StatusBar.qml:58-61`, `shell.qml:866-875`); the default order until the plugin reads them.
    pub right_order: Vec<Control>,
    /// `BINGUX_REDUCED_MOTION=1`.
    pub reduced_motion: bool,
    /// `BINGUX_SOFTWARE_RENDERING=1`: the flat palette; unset, the renderer decides.
    pub flat: Option<bool>,
    /// `BINGUX_CONTINUING=1`: a session that continues one already showing the bar: it does not slide in.
    pub continuing: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            clock_seconds: false,
            metrics: true,
            controls: vec!["vpn".to_owned(), "dnd".to_owned()],
            monitors: DEFAULT_MONITORS.to_vec(),
            right_order: RIGHT_ORDER.to_vec(),
            reduced_motion: false,
            flat: None,
            continuing: false,
        }
    }
}

/// The keys the block takes.
const KNOWN: [&str; 5] = ["path", "prefix", "clock-seconds", "metrics", "controls"];

impl Config {
    /// The settings of `block`, with `env` read for the variables. A key that is wrong is ignored and its problem returned, so
    /// the plugin starts with what it can read and says what it could not.
    pub fn from_block(block: &Block, env: &dyn Fn(&str) -> Option<String>) -> (Self, Vec<String>) {
        let mut config = Config::default();
        let mut problems = Vec::new();
        for problem in block.unknown(&KNOWN) {
            problems.push(problem.to_string());
        }
        let mut read = |name: &str,
                        apply: &mut dyn FnMut(
            &gnoblin::config::Node,
        ) -> Result<(), gnoblin::config::Problem>| {
            match block.get(name) {
                Ok(Some(node)) => {
                    if let Err(problem) = apply(node) {
                        problems.push(problem.to_string());
                    }
                }
                Ok(None) => {}
                Err(problem) => problems.push(problem.to_string()),
            }
        };
        read("clock-seconds", &mut |node| {
            config.clock_seconds = node.bool()?;
            Ok(())
        });
        read("metrics", &mut |node| {
            config.metrics = node.bool()?;
            Ok(())
        });
        read("controls", &mut |node| {
            config.controls = node.strings()?;
            Ok(())
        });
        let flag = |name: &str| env(name).map(|value| value == "1");
        config.reduced_motion = flag("BINGUX_REDUCED_MOTION").unwrap_or(false);
        config.flat = flag("BINGUX_SOFTWARE_RENDERING");
        config.continuing = flag("BINGUX_CONTINUING").unwrap_or(false);
        (config, problems)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str, env: &[(&str, &str)]) -> (Config, Vec<String>) {
        let block = Block::from_records(text).expect("a block");
        let env: Vec<(String, String)> = env
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        Config::from_block(&block, &|name| {
            env.iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.clone())
        })
    }

    #[test]
    fn the_defaults_are_the_qml_s() {
        let (config, problems) = parse("", &[]);
        assert_eq!(config, Config::default());
        assert!(problems.is_empty());
        assert_eq!(config.monitors, [Monitor::Cpu, Monitor::Memory]);
        assert!(config.metrics && !config.clock_seconds);
    }

    #[test]
    fn the_environment_switches_the_flat_look_motion_and_the_enter_slide() {
        let (config, _) = parse(
            "",
            &[
                ("BINGUX_REDUCED_MOTION", "1"),
                ("BINGUX_SOFTWARE_RENDERING", "0"),
                ("BINGUX_CONTINUING", "1"),
            ],
        );
        assert!(config.reduced_motion && config.continuing);
        assert_eq!(config.flat, Some(false));
    }
}
