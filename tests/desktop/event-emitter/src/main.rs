//! `event-emitter`: a plugin that session tests use to send a plugin event that no shipped plugin of the branch sends.
//!
//! `gnoblinctl plugin call emit::event NAME ARG...` emits the plugin event `NAME` with the arguments as `gnoblinctl` read them
//! (a boolean, an integer, a decimal number or text). The top bar will send `bingux.panel.request` itself; until its plugin
//! ships, a test sends it the way the bar does, so the panel plugins are exercised through their event and not only through
//! their exports.

use gnoblin::Gnoblin;
use gnoblin::services::Val;

#[gnoblin::main]
fn main(g: &Gnoblin) -> gnoblin::Result<()> {
    let host = g.host().clone();
    let sender = host.clone();
    host.export("emit::event", move |args| {
        let Some((Val::Text(name), rest)) = args.split_first() else {
            return Ok(Val::Text("emit::event takes the event's name first".to_owned()));
        };
        sender.emit_event(name, rest)?;
        Ok(Val::Text(format!("emitted {name}")))
    })?;
    Ok(())
}
