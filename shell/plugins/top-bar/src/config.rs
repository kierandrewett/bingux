//! What the plugin is told: its `config.kdl` block and the environment variables the QML shell read.
//!
//! ```kdl
//! top-bar {
//!     path "/path/to/bingux-shell-top-bar"
//!     clock-seconds false         // show seconds in the clock (desktop.clockSeconds)
//!     metrics true                // the CPU and memory readout (desktop.metrics)
//! }
//! ```

use crate::layout::Arrangement;
use bingux_statusd_client::monitor::{DEFAULT_MONITORS, Monitor};
use gnoblin::config::Block;

/// The plugin's settings.
#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    /// `desktop.clockSeconds`: the clock shows seconds and ticks every second.
    pub clock_seconds: bool,
    /// `desktop.metrics`: the metrics pill is in the bar.
    pub metrics: bool,
    /// The optional status indicators shown (`vpn`, `dnd`, `night-light`, `power`): the Control Centre's "show in bar" choices.
    pub controls: Vec<String>,
    /// The monitors the pill shows, in `Monitor::ALL` order.
    pub monitors: Vec<Monitor>,
    /// What stands in each zone of the bar: from `desktop.layout`, or the order saved in `top-bar.ini` (`StatusBar.qml:58-61`,
    /// `shell.qml:795-875`); the default until the plugin reads them. The plugin keeps it up to date in the model.
    pub arrangement: Arrangement,
    /// `BINGUX_REDUCED_MOTION=1`.
    pub reduced_motion: bool,
    /// `BINGUX_SOFTWARE_RENDERING=1`: the flat palette; unset, the renderer decides.
    pub flat: Option<bool>,
    /// `BINGUX_CONTINUING=1`: a session that continues one already showing the bar: it does not slide in.
    pub continuing: bool,
    /// Where the bar runs: which widgets it draws and which are live.
    pub context: Context,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            clock_seconds: false,
            metrics: true,
            controls: vec!["vpn".to_owned(), "dnd".to_owned()],
            monitors: DEFAULT_MONITORS.to_vec(),
            arrangement: Arrangement::default(),
            reduced_motion: false,
            flat: None,
            continuing: false,
            context: Context::default(),
        }
    }
}

/// Where the bar runs (`SessionContext.qml`): the desktop, the lock screen, the greeter, or a host that comes before a login, such
/// as the installer. It says which widgets the bar draws and which it only shows, as `DesktopLayout.js` does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Context {
    #[default]
    Desktop,
    Locked,
    Greeter,
    Kiosk,
}

/// A widget of the bar that some contexts leave out or only show (`DesktopLayout.js`, `widgets`). The clock, the controls pill, the
/// metrics pill and the keyboard selector are in every context and are not listed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Widget {
    /// The search button.
    Search,
    /// The bell.
    Notifications,
    /// The tray.
    Tray,
    /// The More button.
    Overflow,
    /// The microphone and camera marks.
    Privacy,
    /// The recording indicator.
    Capture,
}

impl Context {
    /// The words of the `context` setting.
    pub const WORDS: [&str; 4] = ["desktop", "locked", "greeter", "kiosk"];

    /// The context a word of the `context` setting names.
    pub fn parse(word: &str) -> Option<Self> {
        Some(match word {
            "desktop" => Context::Desktop,
            "locked" => Context::Locked,
            "greeter" => Context::Greeter,
            "kiosk" => Context::Kiosk,
            _ => return None,
        })
    }

    /// Whether the context is one `widget` is live in (`DesktopLayout.allowed`). The search button and the bell are drawn in every
    /// context and dimmed and inert where this is false; the others are left out.
    pub fn allows(self, widget: Widget) -> bool {
        match self {
            Context::Desktop => true,
            Context::Locked => matches!(widget, Widget::Notifications | Widget::Privacy),
            Context::Greeter | Context::Kiosk => false,
        }
    }

    /// Whether the bar draws its own glass and divider. The kiosk screen's bar (`KioskScreen.qml`, `chrome: false`) is the
    /// greeter's and the installer's, and it leaves both out: the picture behind shows through.
    pub fn chrome(self) -> bool {
        matches!(self, Context::Desktop | Context::Locked)
    }

    /// Whether the bar hangs tooltips on its controls. The kiosk's `StatusBar.qml`, which is the greeter's bar and the installer's,
    /// has none; the `BarTooltip`s are in `shell.qml`, the desktop's and the lock screen's.
    pub fn tooltips(self) -> bool {
        matches!(self, Context::Desktop | Context::Locked)
    }
}

/// The keys the block takes.
const KNOWN: [&str; 6] = [
    "path",
    "prefix",
    "clock-seconds",
    "metrics",
    "controls",
    "context",
];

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
        read("context", &mut |node| {
            let word = node.string()?;
            config.context = Context::parse(word).ok_or_else(|| {
                node.problem(format!(
                    "`context` is one of {}, not `{word}`",
                    Context::WORDS.join(", ")
                ))
            })?;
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

    /// The block `top-bar { context "<word>" }` in the records the host gives a plugin.
    fn context_block(word: &str) -> String {
        format!("N\t0\tcontext\t\t0\n@\t1\tconfig.kdl\nA\t\ts{word}\n")
    }

    #[test]
    fn the_context_is_read_from_the_block_and_a_wrong_one_is_reported() {
        let (config, problems) = parse(&context_block("kiosk"), &[]);
        assert_eq!(config.context, Context::Kiosk);
        assert!(problems.is_empty(), "{problems:?}");
        for (word, context) in [
            ("desktop", Context::Desktop),
            ("locked", Context::Locked),
            ("greeter", Context::Greeter),
        ] {
            let (config, problems) = parse(&context_block(word), &[]);
            assert_eq!((config.context, problems.len()), (context, 0));
        }
        let (config, problems) = parse(&context_block("installer"), &[]);
        assert_eq!(
            config.context,
            Context::Desktop,
            "a wrong one changes nothing"
        );
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains("desktop"), "{problems:?}");
    }

    /// `DesktopLayout.allowed`: the table of what each context may show.
    #[test]
    fn each_context_allows_what_the_qml_layout_allows_it() {
        use Widget::*;
        let all = [Search, Notifications, Tray, Overflow, Privacy, Capture];
        assert!(all.iter().all(|widget| Context::Desktop.allows(*widget)));
        let allowed = |context: Context| -> Vec<Widget> {
            all.iter()
                .copied()
                .filter(|widget| context.allows(*widget))
                .collect()
        };
        assert_eq!(allowed(Context::Locked), [Notifications, Privacy]);
        assert!(allowed(Context::Greeter).is_empty());
        assert!(allowed(Context::Kiosk).is_empty());
    }

    /// `StatusBar.qml` has no tooltips; `shell.qml`'s bar does.
    #[test]
    fn only_the_desktop_and_the_lock_screen_hang_tooltips() {
        assert!(Context::Desktop.tooltips());
        assert!(Context::Locked.tooltips());
        assert!(!Context::Greeter.tooltips());
        assert!(!Context::Kiosk.tooltips());
    }
}
