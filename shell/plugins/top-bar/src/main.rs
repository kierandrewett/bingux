//! The program plugin's entry point.

#[gnoblin::main]
fn main(g: &gnoblin::Gnoblin) -> gnoblin::Result<()> {
    bingux_shell_top_bar::run(g)
}
