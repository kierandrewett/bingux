//! `bingux-bsm-greeter`: the bsm greeter. It shows the login screen at boot, after a logout and while a session starts, and the
//! lock screen while one is locked, until bsm moves it away or ends it.

use std::path::PathBuf;

use bingux_greeter::app::{Greeter, NAMESPACE, Settings};
use bingux_ui::embed::Appearance;
use bingux_ui::layer_surface::run;
use bsm_proto::paths::{GREETER_CACHE_DIR, GREETER_CONTROL_SOCKET};

/// The value of an environment variable that is set and not empty.
fn variable(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.is_empty())
}

fn main() {
    // `BINGUX_SOFTWARE_RENDERING=1` draws the flat look with no motion, as the shell does on a renderer without effects.
    let flat = variable("BINGUX_SOFTWARE_RENDERING").is_some_and(|value| value == "1");
    let mut appearance = Appearance::default();
    appearance.reduced_motion |=
        flat || variable("BINGUX_REDUCED_MOTION").is_some_and(|value| value == "1");
    let greeter = Greeter::new(Settings {
        flat,
        socket: variable("BSM_CONTROL_SOCKET")
            .map_or_else(|| PathBuf::from(GREETER_CONTROL_SOCKET), PathBuf::from),
        cache: variable("BSM_GREETER_CACHE")
            .map_or_else(|| PathBuf::from(GREETER_CACHE_DIR), PathBuf::from),
        runtime: variable("XDG_RUNTIME_DIR").map(PathBuf::from),
    });
    if let Err(error) = run(greeter, appearance, NAMESPACE) {
        eprintln!("bingux-bsm-greeter: {error}");
        std::process::exit(1);
    }
}
