//! `panel-emitter::announce PANEL opened|closed`: sends `bingux.panel.opened` or `bingux.panel.closed` as the plugin that owns
//! the panel does, for a session test that needs a panel's state without that panel's plugin (the toasts hide while `capture`
//! is open).
//!
//! `panel-emitter::request PANEL [ACTION]`: sends the event `bingux.panel.request` as the top bar's bell does (`design/shell.md`).
//!
//! The session tests that open a panel through the event, not through the panel's own export, load this plugin next to the one
//! under test and call `gnoblinctl plugin call panel-emitter::request notifications toggle`. It is not shipped; the bar plugin
//! replaces it when the bar is ported. The event's arguments are the panel's name, the action (`toggle` by default, `open` or
//! `close`), then the bell's rectangle (x, y, width, height) and the output's name, here a rectangle in the top right corner of
//! the primary output as the bell would have, and no output name.

use gnoblin::Val;

#[gnoblin::main]
fn main(g: &gnoblin::Gnoblin) -> gnoblin::Result<()> {
    let host = g.host().clone();
    g.host().export("panel-emitter::request", move |args| {
        let text = |at: usize, otherwise: &str| match args.get(at) {
            Some(Val::Text(text)) if !text.is_empty() => text.clone(),
            _ => otherwise.to_owned(),
        };
        let panel = text(0, "notifications");
        let action = text(1, "toggle");
        host.emit_event(
            "bingux.panel.request",
            &[
                Val::Text(panel.clone()),
                Val::Text(action.clone()),
                Val::Int(1860),
                Val::Int(0),
                Val::Int(60),
                Val::Int(32),
                Val::Text(String::new()),
            ],
        )?;
        Ok(Val::Text(format!("sent {panel} {action}")))
    })?;
    let host = g.host().clone();
    g.host().export("panel-emitter::announce", move |args| {
        let text = |at: usize| match args.get(at) {
            Some(Val::Text(text)) => text.clone(),
            _ => String::new(),
        };
        let (panel, what) = (text(0), text(1));
        let event = match what.as_str() {
            "opened" => "bingux.panel.opened",
            "closed" => "bingux.panel.closed",
            _ => {
                return Ok(Val::Text(
                    "the second argument is opened or closed".to_owned(),
                ));
            }
        };
        host.emit_event(event, &[Val::Text(panel.clone())])?;
        Ok(Val::Text(format!("sent {event} {panel}")))
    })?;
    Ok(())
}
