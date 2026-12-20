//! The `wallpaper` program plugin: the entry point only. The plugin is [`bingux_shell_wallpaper`].

#[gnoblin::main]
fn main(g: &gnoblin::Gnoblin) -> gnoblin::Result<()> {
    bingux_shell_wallpaper::run(g)
}
