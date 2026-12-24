//! The audio service as the OSD's producer: Gnoblin's `Audio`, read the way `bingux-statusd` read PipeWire.
//!
//! The default output and input are followed. Each change of a default device's volume or mute starts a 50 ms wait, which
//! gathers a burst (a held volume key) into one reading; after it the device is sampled and [`Watcher`] decides whether a
//! card is due. A change of the default device re-binds the listeners and shows nothing.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use bingux_shell_host::Say;
use bingux_ui::desktop::OsdReading;
use gnoblin::services::audio::{Audio, AudioDevice};
use gnoblin::services::prelude::*;
use gnoblin::{Host, LogLevel};

use crate::audio::{Direction, Sample, Watcher};

/// How long a burst of events is gathered (`EVENT_DEBOUNCE`).
pub const DEBOUNCE: Duration = Duration::from_millis(50);

/// What is done with a card that is due.
pub type Publish = Rc<dyn Fn(OsdReading)>;

/// Whether a burst is being gathered.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Debounce {
    Idle,
    Gathering,
}

struct Bound {
    device: Option<AudioDevice>,
    listeners: Vec<gnoblin::services::Listener>,
}

struct Inner {
    host: Host,
    audio: Audio,
    watcher: Watcher,
    output: Bound,
    input: Bound,
    debounce: Debounce,
    publish: Publish,
}

/// The running producer; dropping it ends the listeners.
pub struct AudioFeed {
    _inner: Rc<RefCell<Inner>>,
    _defaults: Vec<gnoblin::services::Listener>,
}

/// What `device` reads now: its name, its description, the highest channel (the whole volume when it reports none) and mute.
fn sample(device: &AudioDevice) -> Option<Sample> {
    let channels = device.channels().ok().unwrap_or_default();
    let volume = channels
        .iter()
        .copied()
        .reduce(f64::max)
        .map_or_else(|| device.volume().ok(), Some)?;
    Some(Sample {
        name: device.name().ok()?,
        description: device.description().ok()?,
        volume,
        muted: device.muted().ok()?,
    })
}

fn slot(inner: &mut Inner, direction: Direction) -> &mut Bound {
    match direction {
        Direction::Output => &mut inner.output,
        Direction::Input => &mut inner.input,
    }
}

/// Binds the listeners to the default device of `direction`, and takes its sample as the baseline.
fn bind(shared: &Rc<RefCell<Inner>>, direction: Direction) {
    let device = {
        let inner = shared.borrow();
        match direction {
            Direction::Output => inner.audio.default_output(),
            Direction::Input => inner.audio.default_input(),
        }
        .ok()
        .flatten()
    };
    let mut listeners = Vec::new();
    if let Some(device) = &device {
        let weak = Rc::downgrade(shared);
        let arm = |weak: std::rc::Weak<RefCell<Inner>>| {
            move |_: &gnoblin::objects::Gnoblin| {
                if let Some(shared) = weak.upgrade() {
                    schedule(&shared);
                }
            }
        };
        let (a, b) = (arm(weak.clone()), arm(weak.clone()));
        let c = arm(weak);
        for listener in [
            device.on_volume_changed(move |g, _| a(g)),
            device.on_muted_changed(move |g, _| b(g)),
            device.on_channels_changed(move |g, _| c(g)),
        ] {
            match listener {
                Ok(listener) => listeners.push(listener),
                Err(error) => shared.borrow().host.say(
                    LogLevel::Warn,
                    &format!("osd: a device could not be listened to: {error}"),
                ),
            }
        }
    }
    let baseline = device.as_ref().and_then(sample);
    let mut inner = shared.borrow_mut();
    // A new default device is a baseline, never a card.
    let _ = inner.watcher.observe(direction, baseline);
    let bound = slot(&mut inner, direction);
    bound.device = device;
    bound.listeners = listeners;
}

/// Starts the wait that gathers a burst, unless one is running.
fn schedule(shared: &Rc<RefCell<Inner>>) {
    let host = {
        let mut inner = shared.borrow_mut();
        if inner.debounce == Debounce::Gathering {
            return;
        }
        inner.debounce = Debounce::Gathering;
        inner.host.clone()
    };
    let weak = Rc::downgrade(shared);
    let ms = u32::try_from(DEBOUNCE.as_millis()).unwrap_or(50);
    let armed = host.after(ms, move |_| {
        if let Some(shared) = weak.upgrade() {
            flush(&shared);
        }
    });
    if let Err(error) = armed {
        let mut inner = shared.borrow_mut();
        inner.debounce = Debounce::Idle;
        inner.host.say(
            LogLevel::Warn,
            &format!("osd: the debounce timer could not be armed: {error}"),
        );
    }
}

fn flush(shared: &Rc<RefCell<Inner>>) {
    let (cards, publish) = {
        let mut inner = shared.borrow_mut();
        inner.debounce = Debounce::Idle;
        let mut cards = Vec::new();
        for direction in [Direction::Output, Direction::Input] {
            let now = slot(&mut inner, direction).device.as_ref().and_then(sample);
            if let Some(card) = inner.watcher.observe(direction, now) {
                cards.push(card);
            }
        }
        (cards, Rc::clone(&inner.publish))
    };
    for card in cards {
        publish(card);
    }
}

/// Starts following the default output and input. A host with no audio service gets a feed that never shows a card.
///
/// # Errors
///
/// The services library could not be reached.
pub fn start(g: &gnoblin::Gnoblin, publish: Publish) -> gnoblin::Result<AudioFeed> {
    let audio = Audio::get(&g.objects()?.services()?)?;
    let inner = Rc::new(RefCell::new(Inner {
        host: g.host().clone(),
        audio: audio.clone(),
        watcher: Watcher::new(),
        output: Bound {
            device: None,
            listeners: Vec::new(),
        },
        input: Bound {
            device: None,
            listeners: Vec::new(),
        },
        debounce: Debounce::Idle,
        publish,
    }));
    bind(&inner, Direction::Output);
    bind(&inner, Direction::Input);
    let mut defaults = Vec::new();
    let weak = Rc::downgrade(&inner);
    defaults.push(audio.on_default_output_changed(move |_, _| {
        if let Some(shared) = weak.upgrade() {
            bind(&shared, Direction::Output);
        }
    })?);
    let weak = Rc::downgrade(&inner);
    defaults.push(audio.on_default_input_changed(move |_, _| {
        if let Some(shared) = weak.upgrade() {
            bind(&shared, Direction::Input);
        }
    })?);
    // The service answers once PipeWire does: a device that was not there at start is bound when it becomes the default.
    Ok(AudioFeed {
        _inner: inner,
        _defaults: defaults,
    })
}
