//! A connection to a D-Bus bus whose calls block the calling thread, the
//! property helpers every backend uses, and [`Watch`]: a change notification
//! that needs no async runtime of its own.

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use zbus::connection::Builder;
use zbus::message::Type as MessageType;
use zbus::{Connection, MatchRule, MessageStream, block_on};
use zbus::{OwnedObjectPath, OwnedVariant};

use crate::error::{Error, Result};

/// How long a method call may take before it fails with a timeout. The
/// longest legitimate wait is a Bluetooth connection, which BlueZ ends itself
/// after about 45 seconds.
pub const METHOD_TIMEOUT: Duration = Duration::from_secs(60);

/// The properties of one D-Bus interface, as `GetAll` returns them.
#[derive(Clone, Debug, Default)]
pub struct Props(pub HashMap<String, OwnedVariant>);

impl Props {
    /// The property as `T`, or `None` when it is missing or has another type.
    pub fn get<T: TryFrom<OwnedVariant>>(&self, key: &str) -> Option<T> {
        T::try_from(self.0.get(key)?.try_clone().ok()?).ok()
    }

    pub fn string(&self, key: &str) -> String {
        self.get::<String>(key).unwrap_or_default()
    }

    pub fn boolean(&self, key: &str) -> bool {
        self.get::<bool>(key).unwrap_or(false)
    }

    pub fn u32(&self, key: &str) -> u32 {
        self.get::<u32>(key).unwrap_or(0)
    }

    pub fn path(&self, key: &str) -> String {
        self.get::<OwnedObjectPath>(key)
            .map(|path| path.to_string())
            .unwrap_or_default()
    }

    pub fn contains(&self, key: &str) -> bool {
        self.0.contains_key(key)
    }
}

/// The connection to the system bus this library has open, if any [`Bus`] still holds it.
static SYSTEM: Mutex<Weak<Connection>> = Mutex::new(Weak::new());
/// The connection to the session bus this library has open, if any [`Bus`] still holds it.
static SESSION: Mutex<Weak<Connection>> = Mutex::new(Weak::new());

/// The connection `slot` points at while a [`Bus`] holds it, made when none does and made again once the bus has closed it. Every
/// [`Bus::system`] and [`Bus::session`] of the library that is alive at one time is one connection: each connection is a thread that
/// drives its runtime (zbus' `zruntime`), and the top bar alone opens six backends, which were six connections and six threads to the
/// same bus, asleep until a signal. A connection serves any number of backends at once: a reply goes to the call that asked, and each
/// [`Watch`] has a stream of its own with its own match rule. The slot does not keep the connection: when the last backend lets go
/// the connection closes, and so does a name it owned, as it did when each backend had its own.
fn shared(slot: &Mutex<Weak<Connection>>, target: &Target) -> Result<Arc<Connection>> {
    let mut held = slot
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(connection) = held.upgrade().filter(|connection| !connection.is_closed()) {
        return Ok(connection);
    }
    let connection = Arc::new(block_on(target.builder().build())?);
    *held = Arc::downgrade(&connection);
    Ok(connection)
}

/// A connection to the system bus, the session bus or a bus at an address.
///
/// Cheap to clone: clones share the connection. [`Bus::system`] and [`Bus::session`] of one library share it too; [`Bus::serve`]
/// and [`Bus::at`] make connections of their own.
#[derive(Clone, Debug)]
pub struct Bus {
    connection: Arc<Connection>,
    target: Target,
}

/// Which bus a [`Bus`] connects to, so [`Bus::serve`] can open another
/// connection to the same one.
#[derive(Clone, Debug)]
enum Target {
    System,
    Session,
    Address(String),
}

impl Target {
    fn builder<'a>(&self) -> Builder<'a> {
        let builder = match self {
            Self::System => Builder::system(),
            Self::Session => Builder::session(),
            Self::Address(address) => Builder::address(address.as_str()),
        };
        builder.method_timeout(METHOD_TIMEOUT)
    }
}

impl Bus {
    pub fn system() -> Result<Self> {
        Self::open(Target::System)
    }

    pub fn session() -> Result<Self> {
        Self::open(Target::Session)
    }

    /// A bus at `address`, such as `unix:path=/tmp/bus`. The tests of every
    /// backend run on a private bus this way.
    pub fn at(address: &str) -> Result<Self> {
        Self::open(Target::Address(address.to_string()))
    }

    fn open(target: Target) -> Result<Self> {
        let connection = match &target {
            Target::System => shared(&SYSTEM, &target)?,
            Target::Session => shared(&SESSION, &target)?,
            Target::Address(_) => Arc::new(block_on(target.builder().build())?),
        };
        Ok(Self { connection, target })
    }

    /// A new connection to the same bus that serves `interface` at `path` and
    /// owns `name`, or `None` when another connection owns `name`.
    ///
    /// The connection answers method calls before it requests the name, so a
    /// caller that calls as soon as the name appears is answered. An object
    /// added later with `connection().object_server().at(..)` has no such
    /// promise: zbus starts that dispatcher without waiting for it, and a call
    /// that arrives first is dropped unanswered.
    ///
    /// The name is asked for as [`Bus::own_name`] asks: it does not take the
    /// name from its owner and lets no later connection take it (zbus asks
    /// with both of those by default).
    pub fn serve<I: zbus::object_server::Interface>(
        &self,
        path: &str,
        interface: I,
        name: &str,
    ) -> Result<Option<Self>> {
        let built = block_on(
            self.target
                .builder()
                .serve_at(path, interface)
                .name(name)
                .replace_existing_names(false)
                .allow_name_replacements(false)
                .build(),
        );
        match built {
            Ok(connection) => Ok(Some(Self {
                connection: Arc::new(connection),
                target: self.target.clone(),
            })),
            Err(zbus::Error::NameTaken) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    pub fn connection(&self) -> &Connection {
        &self.connection
    }

    /// Call a method and decode its reply. `args` is the whole body: a tuple
    /// for several arguments, `&()` for none.
    pub fn call<A, R>(
        &self,
        destination: &str,
        path: &str,
        interface: &str,
        method: &str,
        args: &A,
    ) -> Result<R>
    where
        A: serde::Serialize + zbus::DynamicType,
        R: for<'d> zbus::wire::DynamicDeserialize<'d>,
    {
        let reply = block_on(self.connection.call_method(
            Some(destination),
            path,
            Some(interface),
            method,
            args,
        ))?;
        Ok(reply.body().deserialize::<R>()?)
    }

    /// Like [`Bus::call`], without a reply body.
    pub fn call_unit<A>(
        &self,
        destination: &str,
        path: &str,
        interface: &str,
        method: &str,
        args: &A,
    ) -> Result<()>
    where
        A: serde::Serialize + zbus::DynamicType,
    {
        block_on(self.connection.call_method(
            Some(destination),
            path,
            Some(interface),
            method,
            args,
        ))?;
        Ok(())
    }

    pub fn get_all(&self, destination: &str, path: &str, interface: &str) -> Result<Props> {
        let all: HashMap<String, OwnedVariant> = self.call(
            destination,
            path,
            "org.freedesktop.DBus.Properties",
            "GetAll",
            &(interface,),
        )?;
        Ok(Props(all))
    }

    pub fn get_property<T: TryFrom<OwnedVariant>>(
        &self,
        destination: &str,
        path: &str,
        interface: &str,
        name: &str,
    ) -> Result<T> {
        let value: OwnedVariant = self.call(
            destination,
            path,
            "org.freedesktop.DBus.Properties",
            "Get",
            &(interface, name),
        )?;
        T::try_from(value)
            .map_err(|_| Error::invalid(format!("{interface}.{name} has another type")))
    }

    pub fn set_property<T>(
        &self,
        destination: &str,
        path: &str,
        interface: &str,
        name: &str,
        value: T,
    ) -> Result<()>
    where
        T: Into<zbus::Variant<'static>>,
    {
        let value: zbus::Variant<'static> = value.into();
        self.call_unit(
            destination,
            path,
            "org.freedesktop.DBus.Properties",
            "Set",
            &(interface, name, value),
        )
    }

    /// Whether some connection owns `name`.
    pub fn name_has_owner(&self, name: &str) -> bool {
        self.call::<_, bool>(
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "NameHasOwner",
            &(name,),
        )
        .unwrap_or(false)
    }

    /// Own `name` on the bus, without queueing behind another owner. `true`
    /// when this connection owns it now (or already did), `false` when
    /// another connection does.
    pub fn own_name(&self, name: &str) -> Result<bool> {
        use zbus::fdo::RequestNameFlags;
        let well_known = zbus::names::WellKnownName::try_from(name.to_string())
            .map_err(|error| Error::invalid(error.to_string()))?;
        let reply = block_on(async {
            zbus::fdo::DBusProxy::new(&self.connection)
                .await?
                .request_name(well_known, RequestNameFlags::DO_NOT_QUEUE)
                .await
        })?;
        Ok(matches!(
            reply,
            zbus::fdo::RequestNameReply::PrimaryOwner | zbus::fdo::RequestNameReply::AlreadyOwner
        ))
    }

    /// A [`Watch`] that fires on every signal matching one of `rules`.
    pub fn watch(&self, rules: &[SignalRule]) -> Result<Watch> {
        Watch::start(&[(&*self.connection, rules)], None)
    }

    /// [`Bus::watch`], and `notify` is called on the watch's thread for each signal as well: a reader that waits for other things too
    /// (a queue of commands) is woken by it, where it would otherwise look at the watch every few hundred milliseconds. `notify` only
    /// hands the news on; it does not call back into the bus.
    pub fn watch_notify(
        &self,
        rules: &[SignalRule],
        notify: impl Fn() + Send + 'static,
    ) -> Result<Watch> {
        Watch::start(&[(&*self.connection, rules)], Some(Box::new(notify)))
    }

    /// A [`Watch`] over several groups of rules, with one thread for all of them: [`Watch::wait_groups`] says which groups heard a
    /// signal.
    pub fn watch_groups(&self, groups: &[Vec<SignalRule>]) -> Result<Watch> {
        let groups: Vec<_> = groups
            .iter()
            .map(|rules| (&*self.connection, rules.as_slice()))
            .collect();
        Watch::start(&groups, None)
    }
}

/// Which signals a [`Watch`] listens to. `None` matches anything.
#[derive(Clone, Debug, Default)]
pub struct SignalRule {
    pub sender: Option<String>,
    pub path_namespace: Option<String>,
    pub path: Option<String>,
    pub interface: Option<String>,
    pub member: Option<String>,
    /// The first string argument of the signal. A `PropertiesChanged` for one
    /// interface only has the interface name here.
    pub arg0: Option<String>,
}

impl SignalRule {
    /// Every signal a service sends below `namespace`: property changes,
    /// objects added and removed, and its own signals.
    pub fn service(sender: &str, namespace: &str) -> Self {
        Self {
            sender: Some(sender.to_string()),
            path_namespace: Some(namespace.to_string()),
            ..Self::default()
        }
    }

    pub fn path(sender: &str, path: &str, interface: &str) -> Self {
        Self {
            sender: Some(sender.to_string()),
            path: Some(path.to_string()),
            interface: Some(interface.to_string()),
            ..Self::default()
        }
    }

    fn to_rule(&self) -> Result<MatchRule<'static>> {
        let mut builder = MatchRule::builder().msg_type(MessageType::Signal);
        if let Some(sender) = &self.sender {
            builder = builder.sender(sender.clone());
        }
        if let Some(namespace) = &self.path_namespace {
            builder = builder.path_namespace(namespace.clone());
        }
        if let Some(path) = &self.path {
            builder = builder.path(path.clone());
        }
        if let Some(interface) = &self.interface {
            builder = builder.interface(interface.clone());
        }
        if let Some(member) = &self.member {
            builder = builder.member(member.clone());
        }
        if let Some(arg0) = &self.arg0 {
            builder = builder.arg(0, arg0.clone());
        }
        Ok(builder.build()?)
    }
}

/// A change notification. [`Watch::wait`] returns `true` when something the
/// backend reads may have changed; read the snapshot again then. Dropping the
/// watch ends its thread.
///
/// A signal is a hint, not a diff: a burst of signals is one notification. A
/// watch made of several groups of rules ([`Bus::watch_groups`]) says which
/// groups heard something ([`Watch::wait_groups`]), so a reader that follows
/// several services with one thread reads only the one that changed.
pub struct Watch {
    changed: Receiver<u64>,
    _stop: async_channel::Sender<()>,
}

/// A [`Watch`] over groups of rules that may belong to different buses (the system bus's services and a signal of the session bus),
/// with one thread for all of them. Group `n` is `groups[n]`; [`Watch::wait_groups`] says which heard a signal.
pub fn watch_across(groups: &[(&Bus, Vec<SignalRule>)]) -> Result<Watch> {
    let groups: Vec<_> = groups
        .iter()
        .map(|(bus, rules)| (&*bus.connection, rules.as_slice()))
        .collect();
    Watch::start(&groups, None)
}

/// The most groups of rules one watch can tell apart.
pub const MOST_GROUPS: usize = 64;

impl Watch {
    fn start(groups: &[(&Connection, &[SignalRule])], notify: Option<Notify>) -> Result<Self> {
        if groups.len() > MOST_GROUPS {
            return Err(Error::invalid("a watch tells at most 64 groups apart"));
        }
        let (send, changed) = channel::<u64>();
        let (stop, stopped) = async_channel::bounded::<()>(1);
        let mut streams = Vec::new();
        for (group, (connection, rules)) in groups.iter().enumerate() {
            for rule in *rules {
                let rule = rule.to_rule()?;
                let stream = block_on(MessageStream::for_match_rule(rule, connection, None))?;
                streams.push((1_u64 << group, stream));
            }
        }
        std::thread::Builder::new()
            .name("bingux-system-watch".into())
            .spawn(move || forward(streams, send, stopped, notify))
            .map_err(Error::from)?;
        Ok(Self {
            changed,
            _stop: stop,
        })
    }

    /// A watch with no D-Bus behind it: a thread reads `read` every
    /// `interval` and signals when the value differs from the last one. Ends
    /// when the watch is dropped.
    pub fn polling<T: PartialEq + Send + 'static>(
        interval: Duration,
        mut read: impl FnMut() -> T + Send + 'static,
    ) -> Self {
        let (send, changed) = channel::<u64>();
        let (stop, stopped) = async_channel::bounded::<()>(1);
        std::thread::spawn(move || {
            let mut last = read();
            while stopped.try_recv() == Err(async_channel::TryRecvError::Empty) {
                std::thread::sleep(interval);
                let now = read();
                if now != last {
                    last = now;
                    if send.send(1).is_err() {
                        return;
                    }
                }
            }
        });
        Self {
            changed,
            _stop: stop,
        }
    }

    /// Wait up to `timeout` for a change. Everything that arrived meanwhile
    /// counts as one.
    pub fn wait(&self, timeout: Duration) -> bool {
        self.wait_groups(timeout) != 0
    }

    /// Wait up to `timeout` for a change, and answer which groups of rules
    /// heard one: bit `n` is the `n`th group of [`Bus::watch_groups`] (a
    /// watch of one group of rules is bit 0). 0 when the time ran out.
    pub fn wait_groups(&self, timeout: Duration) -> u64 {
        match self.changed.recv_timeout(timeout) {
            Ok(mut heard) => {
                while let Ok(more) = self.changed.try_recv() {
                    heard |= more;
                }
                heard
            }
            Err(RecvTimeoutError::Timeout) | Err(RecvTimeoutError::Disconnected) => 0,
        }
    }

    /// Whether a change has arrived since the last wait, without waiting.
    pub fn changed(&self) -> bool {
        self.wait(Duration::ZERO)
    }
}

/// What a watch calls for each signal besides telling its reader.
type Notify = Box<dyn Fn() + Send>;

type Tagged = std::pin::Pin<Box<dyn futures_lite::Stream<Item = u64> + Send>>;

fn forward(
    streams: Vec<(u64, MessageStream)>,
    send: Sender<u64>,
    stopped: async_channel::Receiver<()>,
    notify: Option<Notify>,
) {
    use futures_lite::StreamExt;
    use futures_lite::future::or;
    block_on(async move {
        let mut merged: Tagged = Box::pin(futures_lite::stream::pending());
        for (bit, stream) in streams {
            let mapped = stream.filter_map(move |message| message.ok().map(|_| bit));
            merged = Box::pin(futures_lite::stream::race(merged, mapped));
        }
        loop {
            let next = or(async { merged.next().await }, async {
                let _ = stopped.recv().await;
                None
            })
            .await;
            match next {
                Some(bit) => {
                    if send.send(bit).is_err() {
                        return;
                    }
                    if let Some(notify) = &notify {
                        notify();
                    }
                }
                None => return,
            }
        }
    });
}
