//! `panel-peer`: a program plugin that plays the part of whichever plugin owns a panel, so a session test can check what a
//! surface asks of its peers and how it answers theirs (`design/shell.md`, "Plugin events").
//!
//! It exports four functions, called with `gnoblinctl plugin call`:
//!
//! * `peer::requests` answers every `bingux.panel.request` heard since the last call, one per line as
//!   `PANEL ACTION X Y WIDTH HEIGHT OUTPUT`, and forgets them.
//! * `peer::count NUMBER` emits `bingux.notifications.count`, as the notification history does when its unread number changes.
//! * `peer::opened PANEL` and `peer::closed PANEL` emit `bingux.panel.opened` and `bingux.panel.closed`.

use std::cell::RefCell;
use std::rc::Rc;

use gnoblin::Val;

const REQUEST: &str = "bingux.panel.request";
const OPENED: &str = "bingux.panel.opened";
const CLOSED: &str = "bingux.panel.closed";

fn show(value: &Val) -> String {
    match value {
        Val::Text(text) => text.clone(),
        Val::Int(number) => number.to_string(),
        Val::Uint(number) => number.to_string(),
        Val::Double(number) => format!("{number}"),
        Val::Bool(flag) => flag.to_string(),
        _ => "?".to_owned(),
    }
}

#[gnoblin::main]
fn main(g: &gnoblin::Gnoblin) -> gnoblin::Result<()> {
    let host = g.host();
    let heard: Rc<RefCell<Vec<String>>> = Rc::default();
    let record = Rc::clone(&heard);
    host.on_event(REQUEST, move |args| {
        record
            .borrow_mut()
            .push(args.iter().map(show).collect::<Vec<_>>().join(" "));
        Ok(())
    })?;
    let read = Rc::clone(&heard);
    host.export("peer::requests", move |_| {
        Ok(Val::Text(
            read.borrow_mut().drain(..).collect::<Vec<_>>().join("\n"),
        ))
    })?;
    let counter = host.clone();
    host.export("peer::count", move |args| {
        let Some(Ok(number)) = args.first().map(|value| show(value).parse::<i64>()) else {
            return Ok(Val::Text("peer::count takes a number".to_owned()));
        };
        counter.emit_event("bingux.notifications.count", &[Val::Int(number)])?;
        Ok(Val::Text("sent".to_owned()))
    })?;
    for (name, event) in [("peer::opened", OPENED), ("peer::closed", CLOSED)] {
        let emitter = host.clone();
        host.export(name, move |args| {
            let Some(Val::Text(panel)) = args.first() else {
                return Ok(Val::Text(format!("{name} takes a panel name")));
            };
            emitter.emit_event(event, &[Val::Text(panel.clone())])?;
            Ok(Val::Text("sent".to_owned()))
        })?;
    }
    Ok(())
}
