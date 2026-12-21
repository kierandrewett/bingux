//! The `switcher` program plugin: the entry point only. The plugin is [`bingux_shell_switcher`].

#[gnoblin::main]
fn main(g: &gnoblin::Gnoblin) -> gnoblin::Result<()> {
    bingux_shell_switcher::run(g)
}
