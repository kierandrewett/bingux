//! The `control-centre` program plugin: the entry point only. The plugin is [`bingux_shell_control_centre`].

#[gnoblin::main]
fn main(g: &gnoblin::Gnoblin) -> gnoblin::Result<()> {
    bingux_shell_control_centre::run(g)
}
