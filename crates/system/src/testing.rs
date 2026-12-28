//! Support for tests that need no real system services: a private
//! `dbus-daemon`, and [`Fake`], a D-Bus service whose objects, properties and
//! methods a test scripts.
//!
//! Enabled by the `testing` feature. Nothing here runs in the shell or in an
//! app.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures_lite::StreamExt;
use zbus::message::Type as MessageType;
use zbus::{Connection, DynamicType, MessageStream, OwnedVariant, Type, Variant, block_on};

use crate::Bus;

static NEXT: AtomicU32 = AtomicU32::new(0);

/// A `dbus-daemon` of its own. Every connection a test makes goes to it, so
/// nothing reaches the machine's real buses. Killed when dropped.
pub struct PrivateBus {
    child: Child,
    dir: PathBuf,
    pub address: String,
}

impl PrivateBus {
    pub fn start() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "bingux-system-bus-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).expect("a directory for the private bus");
        let socket = dir.join("bus");
        let address = format!("unix:path={}", socket.display());
        let config = dir.join("bus.conf");
        std::fs::write(
            &config,
            format!(
                "<!DOCTYPE busconfig PUBLIC \"-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN\" \
                 \"http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd\">\
                 <busconfig><type>session</type><listen>{address}</listen><auth>EXTERNAL</auth>\
                 <policy context=\"default\"><allow send_destination=\"*\" eavesdrop=\"true\"/>\
                 <allow eavesdrop=\"true\"/><allow own=\"*\"/></policy></busconfig>"
            ),
        )
        .expect("the private bus configuration");
        let child = Command::new("dbus-daemon")
            .arg("--nofork")
            .arg(format!("--config-file={}", config.display()))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("dbus-daemon is installed");
        // The socket file appears before the daemon accepts on it: wait for
        // a connection to succeed.
        let start = Instant::now();
        while Bus::at(&address).is_err() {
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "the private bus did not start"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        Self {
            child,
            dir,
            address,
        }
    }

    /// A new connection to the private bus.
    pub fn bus(&self) -> Bus {
        Bus::at(&self.address).expect("connect to the private bus")
    }
}

impl Drop for PrivateBus {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

type Interfaces = BTreeMap<String, BTreeMap<String, OwnedVariant>>;
type Handler =
    Arc<dyn Fn(&Fake, &str, &zbus::Message) -> Result<(), (String, String)> + Send + Sync>;
type SetHook = Arc<dyn Fn(&Fake, &str, &str, &OwnedVariant) + Send + Sync>;

struct Inner {
    connection: Connection,
    objects: Mutex<BTreeMap<String, Interfaces>>,
    methods: Mutex<HashMap<(String, String), Handler>>,
    set_hooks: Mutex<HashMap<String, SetHook>>,
    managers: Mutex<Vec<String>>,
    calls: Mutex<Vec<String>>,
}

/// A scriptable D-Bus service. It owns `name` on `bus`; objects, properties
/// and method handlers are set up by the test and may change while the code
/// under test runs.
#[derive(Clone)]
pub struct Fake {
    inner: Arc<Inner>,
}

fn owned(value: impl Into<Variant<'static>>) -> OwnedVariant {
    let value: Variant<'static> = value.into();
    value
        .try_to_owned()
        .expect("a value without file descriptors")
}

impl Fake {
    /// Start a service owning `name` (`None` for a service that only emits
    /// signals from its unique name).
    pub fn start(bus: &Bus, name: Option<&str>) -> Self {
        let connection = bus.connection().clone();
        let fake = Self {
            inner: Arc::new(Inner {
                connection: connection.clone(),
                objects: Mutex::default(),
                methods: Mutex::default(),
                set_hooks: Mutex::default(),
                managers: Mutex::default(),
                calls: Mutex::default(),
            }),
        };
        // The stream exists before the name is requested, so a call that
        // arrives at once is not lost.
        let mut messages = MessageStream::from(&fake.inner.connection);
        let serving = fake.clone();
        std::thread::spawn(move || {
            // Each message is awaited on its own: `dispatch` blocks on the
            // connection too, and a `block_on` cannot nest.
            while let Some(message) = block_on(messages.next()) {
                let Ok(message) = message else { continue };
                if message.message_type() != MessageType::MethodCall {
                    continue;
                }
                serving.dispatch(&message);
            }
        });
        if let Some(name) = name {
            block_on(connection.request_name(name)).expect("own the service name");
        }
        fake
    }

    fn reply<B>(&self, call: &zbus::message::Header<'_>, body: &B) -> zbus::Result<()>
    where
        B: serde::Serialize + DynamicType,
    {
        block_on(self.inner.connection.reply(call, body))
    }

    fn reply_error<'e, E>(
        &self,
        call: &zbus::message::Header<'_>,
        name: E,
        text: &str,
    ) -> zbus::Result<()>
    where
        E: TryInto<zbus::names::ErrorName<'e>>,
        E::Error: Into<zbus::Error>,
    {
        block_on(self.inner.connection.reply_error(call, name, &text))
    }

    fn emit_signal<B>(
        &self,
        path: &str,
        interface: &str,
        signal: &str,
        body: &B,
    ) -> zbus::Result<()>
    where
        B: serde::Serialize + DynamicType,
    {
        block_on(
            self.inner
                .connection
                .emit_signal(None::<&str>, path, interface, signal, body),
        )
    }

    /// The unique bus name of this service's connection.
    pub fn unique_name(&self) -> String {
        self.inner
            .connection
            .unique_name()
            .map(|name| name.to_string())
            .unwrap_or_default()
    }

    /// Every `interface.member` called so far, with its path, oldest first:
    /// `"/path interface.member"`.
    pub fn calls(&self) -> Vec<String> {
        self.inner.calls.lock().unwrap().clone()
    }

    /// Answer `GetManagedObjects` at `root` with every object below it.
    pub fn object_manager(&self, root: &str) {
        self.inner.managers.lock().unwrap().push(root.to_string());
    }

    /// Set a property without a signal. Creates the object and interface.
    pub fn set(&self, path: &str, interface: &str, name: &str, value: impl Into<Variant<'static>>) {
        let mut objects = self.inner.objects.lock().unwrap();
        objects
            .entry(path.to_string())
            .or_default()
            .entry(interface.to_string())
            .or_default()
            .insert(name.to_string(), owned(value));
    }

    /// Make sure the object has the interface, with no properties.
    pub fn interface(&self, path: &str, interface: &str) {
        let mut objects = self.inner.objects.lock().unwrap();
        objects
            .entry(path.to_string())
            .or_default()
            .entry(interface.to_string())
            .or_default();
    }

    /// Change a property and emit `PropertiesChanged`.
    pub fn update(
        &self,
        path: &str,
        interface: &str,
        name: &str,
        value: impl Into<Variant<'static>>,
    ) {
        let value: Variant<'static> = value.into();
        self.set(path, interface, name, value.clone());
        let mut changed: HashMap<String, Variant<'static>> = HashMap::new();
        changed.insert(name.to_string(), value);
        let invalidated: Vec<String> = Vec::new();
        self.emit_signal(
            path,
            "org.freedesktop.DBus.Properties",
            "PropertiesChanged",
            &(interface, changed, invalidated),
        )
        .expect("emit PropertiesChanged");
    }

    /// Remove an object. Under an object manager, emits `InterfacesRemoved`.
    pub fn remove(&self, path: &str) {
        let interfaces: Vec<String> = {
            let mut objects = self.inner.objects.lock().unwrap();
            objects
                .remove(path)
                .map(|object| object.keys().cloned().collect())
                .unwrap_or_default()
        };
        let managers = self.inner.managers.lock().unwrap().clone();
        for root in managers
            .iter()
            .filter(|root| path.starts_with(root.as_str()))
        {
            let object = zbus::ObjectPath::try_from(path).unwrap();
            self.emit_signal(
                root.as_str(),
                "org.freedesktop.DBus.ObjectManager",
                "InterfacesRemoved",
                &(object, interfaces.clone()),
            )
            .expect("emit InterfacesRemoved");
        }
    }

    /// Emit a signal from `path`.
    pub fn emit<B: serde::Serialize + DynamicType>(
        &self,
        path: &str,
        interface: &str,
        signal: &str,
        body: &B,
    ) {
        self.emit_signal(path, interface, signal, body)
            .expect("emit a signal");
    }

    /// Handle `interface.member` on every path. `handler` gets the object
    /// path and the arguments; an `Err((name, text))` is sent as a D-Bus error.
    pub fn method<A, R>(
        &self,
        interface: &str,
        member: &str,
        handler: impl Fn(&Fake, &str, A) -> Result<R, (String, String)> + Send + Sync + 'static,
    ) where
        A: serde::de::DeserializeOwned + Type,
        R: serde::Serialize + Type,
    {
        let wrapped: Handler = Arc::new(move |fake, path, message| {
            let args: A = message.body().deserialize().map_err(|error| {
                (
                    "org.freedesktop.DBus.Error.InvalidArgs".into(),
                    error.to_string(),
                )
            })?;
            let reply = handler(fake, path, args)?;
            fake.reply(&message.header(), &reply).map_err(|error| {
                (
                    "org.freedesktop.DBus.Error.Failed".into(),
                    error.to_string(),
                )
            })?;
            Ok(())
        });
        self.inner
            .methods
            .lock()
            .unwrap()
            .insert((interface.to_string(), member.to_string()), wrapped);
    }

    /// Run `hook(fake, path, property, value)` after a client sets a property
    /// of `interface`. The property is stored and announced first.
    pub fn on_set(
        &self,
        interface: &str,
        hook: impl Fn(&Fake, &str, &str, &OwnedVariant) + Send + Sync + 'static,
    ) {
        self.inner
            .set_hooks
            .lock()
            .unwrap()
            .insert(interface.to_string(), Arc::new(hook));
    }

    /// The current value of a property.
    pub fn value(&self, path: &str, interface: &str, name: &str) -> Option<OwnedVariant> {
        let objects = self.inner.objects.lock().unwrap();
        objects
            .get(path)?
            .get(interface)?
            .get(name)
            .and_then(|value| value.try_clone().ok())
    }

    fn managed(
        &self,
        root: &str,
    ) -> HashMap<zbus::OwnedObjectPath, HashMap<String, HashMap<String, OwnedVariant>>> {
        let objects = self.inner.objects.lock().unwrap();
        objects
            .iter()
            .filter(|(path, _)| path.starts_with(root) && path.as_str() != root)
            .map(|(path, interfaces)| {
                let interfaces = interfaces
                    .iter()
                    .map(|(name, props)| {
                        let props = props
                            .iter()
                            .filter_map(|(key, value)| Some((key.clone(), value.try_clone().ok()?)))
                            .collect();
                        (name.clone(), props)
                    })
                    .collect();
                (
                    zbus::OwnedObjectPath::try_from(path.as_str()).unwrap(),
                    interfaces,
                )
            })
            .collect()
    }

    fn dispatch(&self, message: &zbus::Message) {
        let header = message.header();
        let (Some(path), Some(member)) = (header.path(), header.member()) else {
            return;
        };
        let path = path.to_string();
        let member = member.to_string();
        let interface = header
            .interface()
            .map(|i| i.to_string())
            .unwrap_or_default();
        self.inner
            .calls
            .lock()
            .unwrap()
            .push(format!("{path} {interface}.{member}"));
        let result = self.handle(message, &path, &interface, &member);
        if let Err((name, text)) = result {
            let name = zbus::names::ErrorName::try_from(name.as_str()).unwrap_or_else(|_| {
                zbus::names::ErrorName::try_from("org.freedesktop.DBus.Error.Failed").unwrap()
            });
            let _ = self.reply_error(&header, name, &text);
        }
    }

    fn handle(
        &self,
        message: &zbus::Message,
        path: &str,
        interface: &str,
        member: &str,
    ) -> Result<(), (String, String)> {
        let failed = |error: zbus::Error| {
            (
                "org.freedesktop.DBus.Error.Failed".to_string(),
                error.to_string(),
            )
        };
        match (interface, member) {
            ("org.freedesktop.DBus.Properties", "GetAll") => {
                let (target,): (String,) = message.body().deserialize().map_err(|e| {
                    (
                        "org.freedesktop.DBus.Error.InvalidArgs".into(),
                        e.to_string(),
                    )
                })?;
                let objects = self.inner.objects.lock().unwrap();
                let props: HashMap<String, OwnedVariant> = objects
                    .get(path)
                    .and_then(|object| object.get(&target))
                    .map(|props| {
                        props
                            .iter()
                            .filter_map(|(key, value)| Some((key.clone(), value.try_clone().ok()?)))
                            .collect()
                    })
                    .ok_or_else(|| {
                        (
                            "org.freedesktop.DBus.Error.UnknownObject".to_string(),
                            path.to_string(),
                        )
                    })?;
                drop(objects);
                self.reply(&message.header(), &props).map_err(failed)?;
                Ok(())
            }
            ("org.freedesktop.DBus.Properties", "Get") => {
                let (target, name): (String, String) =
                    message.body().deserialize().map_err(|e| {
                        (
                            "org.freedesktop.DBus.Error.InvalidArgs".into(),
                            e.to_string(),
                        )
                    })?;
                let value = self.value(path, &target, &name).ok_or_else(|| {
                    (
                        "org.freedesktop.DBus.Error.UnknownProperty".to_string(),
                        name.clone(),
                    )
                })?;
                self.reply(&message.header(), &value).map_err(failed)?;
                Ok(())
            }
            ("org.freedesktop.DBus.Properties", "Set") => {
                let (target, name, value): (String, String, OwnedVariant) =
                    message.body().deserialize().map_err(|e| {
                        (
                            "org.freedesktop.DBus.Error.InvalidArgs".into(),
                            e.to_string(),
                        )
                    })?;
                let hook = self.inner.set_hooks.lock().unwrap().get(&target).cloned();
                let announced = value.try_clone().map_err(|e| {
                    (
                        "org.freedesktop.DBus.Error.Failed".to_string(),
                        e.to_string(),
                    )
                })?;
                self.update(path, &target, &name, Variant::from(announced));
                self.reply(&message.header(), &()).map_err(failed)?;
                if let Some(hook) = hook {
                    hook(self, path, &name, &value);
                }
                Ok(())
            }
            ("org.freedesktop.DBus.ObjectManager", "GetManagedObjects") => {
                let managed = self.managed(path);
                self.reply(&message.header(), &managed).map_err(failed)?;
                Ok(())
            }
            _ => {
                let handler = self
                    .inner
                    .methods
                    .lock()
                    .unwrap()
                    .get(&(interface.to_string(), member.to_string()))
                    .cloned();
                match handler {
                    Some(handler) => handler(self, path, message),
                    None => Err((
                        "org.freedesktop.DBus.Error.UnknownMethod".to_string(),
                        format!("{interface}.{member}"),
                    )),
                }
            }
        }
    }
}

/// Wait up to five seconds for `condition`. For tests that follow a change
/// made on another thread.
pub fn eventually(what: &str, mut condition: impl FnMut() -> bool) {
    let start = Instant::now();
    while !condition() {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "timed out waiting for {what}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// An `a{sv}` value from `entries`.
pub fn dict_sv(entries: Vec<(&str, Variant<'static>)>) -> Variant<'static> {
    use zbus::{Dict, Signature};
    let mut dict = Dict::new(&Signature::Str, &Signature::Variant);
    for (key, value) in entries {
        dict.append(
            Variant::from(key.to_string()),
            Variant::Variant(Box::new(value)),
        )
        .expect("a dictionary entry");
    }
    Variant::Dict(dict)
}

/// An array of `element` signature holding `items`.
pub fn array_of(element: &str, items: Vec<Variant<'static>>) -> Variant<'static> {
    use zbus::{Array, Signature};
    let mut array = Array::new(&element.parse::<Signature>().expect("an element signature"));
    for item in items {
        array.append(item).expect("an array element");
    }
    Variant::Array(array)
}

/// An object path value.
pub fn object_path(path: &str) -> Variant<'static> {
    Variant::from(zbus::ObjectPath::try_from(path.to_string()).expect("an object path"))
}
