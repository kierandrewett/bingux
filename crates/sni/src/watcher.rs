//! The `org.kde.StatusNotifierWatcher` service: the list of items and hosts
//! that applications register with.

use std::sync::mpsc::{Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bingux_system::{Bus, Result, SignalRule};
use zbus::fdo;
use zbus::message::Header;
use zbus::object_server::SignalEmitter;

use crate::{WATCHER_NAME, WATCHER_PATH};

const INTERFACE: &str = "org.kde.StatusNotifierWatcher";

#[derive(Default)]
struct State {
    /// `service/path` of every registered item.
    items: Vec<String>,
    /// Bus names of the registered hosts.
    hosts: Vec<String>,
}

struct Interface {
    state: Arc<Mutex<State>>,
}

#[zbus::interface(name = "org.kde.StatusNotifierWatcher")]
impl Interface {
    async fn register_status_notifier_item(
        &self,
        service: &str,
        #[zbus(header)] header: Header<'_>,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> fdo::Result<()> {
        // An item may register a path (and be found at the sender's unique
        // name), or a bus name (and be found at the default path).
        let item = if service.starts_with('/') {
            let sender = header
                .sender()
                .ok_or_else(|| fdo::Error::InvalidArgs("no sender".into()))?;
            format!("{sender}{service}")
        } else if service.contains('/') {
            service.to_string()
        } else {
            format!("{service}/StatusNotifierItem")
        };
        {
            let mut state = self.state.lock().unwrap();
            if state.items.contains(&item) {
                return Ok(());
            }
            state.items.push(item.clone());
        }
        Self::status_notifier_item_registered(&emitter, &item).await?;
        self.registered_status_notifier_items_changed(&emitter)
            .await?;
        Ok(())
    }

    async fn register_status_notifier_host(
        &self,
        service: &str,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> fdo::Result<()> {
        let first = {
            let mut state = self.state.lock().unwrap();
            if state.hosts.iter().any(|host| host == service) {
                return Ok(());
            }
            state.hosts.push(service.to_string());
            state.hosts.len() == 1
        };
        Self::status_notifier_host_registered(&emitter).await?;
        if first {
            self.is_status_notifier_host_registered_changed(&emitter)
                .await?;
        }
        Ok(())
    }

    #[zbus(property)]
    async fn registered_status_notifier_items(&self) -> Vec<String> {
        self.state.lock().unwrap().items.clone()
    }

    #[zbus(property)]
    async fn is_status_notifier_host_registered(&self) -> bool {
        // No call to the bus here: this runs on the connection's executor, and
        // a blocking call from it would wait for itself.
        !self.state.lock().unwrap().hosts.is_empty()
    }

    #[zbus(property)]
    async fn protocol_version(&self) -> i32 {
        0
    }

    #[zbus(signal)]
    async fn status_notifier_item_registered(
        emitter: &SignalEmitter<'_>,
        service: &str,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn status_notifier_item_unregistered(
        emitter: &SignalEmitter<'_>,
        service: &str,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn status_notifier_host_registered(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
}

/// How long the thread that prunes the list waits for a signal before it looks at whether it was asked to end: a thread that
/// looked four times a second was most of what the tray cost when nothing happened.
const PRUNE_LOOK: Duration = Duration::from_secs(5);

/// The watcher this process serves. Dropping it ends the thread that prunes
/// the list and closes the watcher's connection, which gives the name up.
pub(crate) struct Watcher {
    _bus: Bus,
    _stop: Sender<()>,
}

/// Serve the watcher on a connection of its own if the name is free, or
/// `None` when another watcher owns the name (this process is a plain host).
pub(crate) fn serve(bus: &Bus) -> Result<Option<Watcher>> {
    let state = Arc::new(Mutex::new(State::default()));
    let interface = Interface {
        state: state.clone(),
    };
    let Some(served) = bus.serve(WATCHER_PATH, interface, WATCHER_NAME)? else {
        return Ok(None);
    };
    let stop = prune_when_names_vanish(served.clone(), state)?;
    Ok(Some(Watcher {
        _bus: served,
        _stop: stop,
    }))
}

/// An item whose application has gone is dropped from the list, as the
/// specification asks of a watcher. The thread ends when the returned sender
/// is dropped.
fn prune_when_names_vanish(bus: Bus, state: Arc<Mutex<State>>) -> Result<Sender<()>> {
    let watch = bus.watch(&[SignalRule {
        sender: Some("org.freedesktop.DBus".into()),
        interface: Some("org.freedesktop.DBus".into()),
        member: Some("NameOwnerChanged".into()),
        ..SignalRule::default()
    }])?;
    let (stop, stopped) = channel::<()>();
    std::thread::Builder::new()
        .name("bingux-sni-prune".into())
        .spawn(move || {
            while stopped.try_recv() == Err(TryRecvError::Empty) {
                if !watch.wait(PRUNE_LOOK) {
                    continue;
                }
                let items = state.lock().unwrap().items.clone();
                for item in items {
                    let service = crate::item::split_key(&item).0;
                    if bus.name_has_owner(service) {
                        continue;
                    }
                    state.lock().unwrap().items.retain(|other| *other != item);
                    let connection = bus.connection();
                    let _ = zbus::block_on(connection.emit_signal(
                        None::<&str>,
                        WATCHER_PATH,
                        INTERFACE,
                        "StatusNotifierItemUnregistered",
                        &(item.as_str(),),
                    ));
                    let remaining: Vec<String> = state.lock().unwrap().items.clone();
                    let changed: std::collections::HashMap<&str, zbus::Variant<'_>> = [(
                        "RegisteredStatusNotifierItems",
                        zbus::Variant::from(remaining),
                    )]
                    .into_iter()
                    .collect();
                    let invalidated: Vec<&str> = Vec::new();
                    let _ = zbus::block_on(connection.emit_signal(
                        None::<&str>,
                        WATCHER_PATH,
                        "org.freedesktop.DBus.Properties",
                        "PropertiesChanged",
                        &(INTERFACE, changed, invalidated),
                    ));
                }
            }
        })
        .map_err(bingux_system::Error::from)?;
    Ok(stop)
}
