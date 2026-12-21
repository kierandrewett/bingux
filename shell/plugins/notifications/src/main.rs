//! The `notifications` program plugin: the entry point only. The plugin is [`bingux_shell_notifications`].

#[gnoblin::main]
fn main(g: &gnoblin::Gnoblin) -> gnoblin::Result<()> {
    bingux_shell_notifications::run(g)
}
