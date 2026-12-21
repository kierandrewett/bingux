//! The `window-tools` program plugin: the entry point only. The plugin is [`bingux_shell_window_tools`].

#[gnoblin::main]
fn main(g: &gnoblin::Gnoblin) -> gnoblin::Result<()> {
    bingux_shell_window_tools::run(g)
}
