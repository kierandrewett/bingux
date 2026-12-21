//! The `search` program plugin: the entry point only. The plugin is [`bingux_shell_search`].

#[gnoblin::main]
fn main(g: &gnoblin::Gnoblin) -> gnoblin::Result<()> {
    bingux_shell_search::run(g)
}
