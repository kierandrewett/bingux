//! The outputs as the compositor has them now, for the code that needs them and has no surface of its own on each: a plugin that
//! places a card on an output, or a tool that covers every output, asks here instead of keeping a surface on each output only to
//! be told about them.

use std::cell::RefCell;
use std::rc::Rc;

use gnoblin::{Host, Result};

use crate::stage::{Nid, OutputInfo};

/// The screen properties that change what a surface places or draws.
const SCREEN_PROPERTIES: [&str; 7] = [
    "x",
    "y",
    "width",
    "height",
    "effective_scale",
    "enabled",
    "primary",
];

/// Reads the outputs from the compositor's tree.
///
/// # Errors
///
/// The compositor refused to list its outputs.
pub fn read(host: &Host) -> Result<Vec<OutputInfo>> {
    Ok(host
        .outputs()?
        .iter()
        .map(|screen| OutputInfo {
            id: Nid(screen.id().0),
            connector: screen.get_text("connector").unwrap_or_default(),
            x: screen.get_f64("x").unwrap_or(0.0),
            y: screen.get_f64("y").unwrap_or(0.0),
            width: screen.get_f64("width").unwrap_or(0.0),
            height: screen.get_f64("height").unwrap_or(0.0),
            scale: screen.get_f64("effective_scale").unwrap_or(1.0),
            enabled: screen.get_bool("enabled").unwrap_or(true),
            primary: screen.get_bool("primary").unwrap_or(false),
        })
        .collect())
}

/// The outputs as the compositor has them now: none when it cannot say.
pub fn outputs(host: &Host) -> Vec<OutputInfo> {
    read(host).unwrap_or_default()
}

/// Calls `changed` when an output comes or goes, or one of its properties that a surface places or draws by changes. It only says
/// so: reading the outputs again is for the code that wants them, at its own time.
///
/// # Errors
///
/// A subscription was refused.
pub fn on_change(host: &Host, changed: &Rc<dyn Fn()>) -> Result<()> {
    {
        let changed = Rc::clone(changed);
        host.on_output_created(move |_, _| changed())?;
    }
    {
        let changed = Rc::clone(changed);
        host.on_output_destroyed(move |_, _| changed())?;
    }
    for property in SCREEN_PROPERTIES {
        let changed = Rc::clone(changed);
        host.on_class_property_changed("screen", property, move |_, _, _| changed())?;
    }
    Ok(())
}

/// The outputs a code that reads them in many places asks for, read from the compositor when they are first needed and again only
/// after [`stale`](Self::stale) or [`refresh`](Self::refresh): a pointer move that asks for them forty times in a second does not
/// read the compositor's tree forty times.
pub struct OutputCache {
    read: Box<dyn Fn() -> Vec<OutputInfo>>,
    known: RefCell<Option<Rc<Vec<OutputInfo>>>>,
}

impl OutputCache {
    /// A cache over `read`, which asks the compositor.
    pub fn new(read: Box<dyn Fn() -> Vec<OutputInfo>>) -> Self {
        Self {
            read,
            known: RefCell::new(None),
        }
    }

    /// The outputs as they were when last read.
    pub fn get(&self) -> Rc<Vec<OutputInfo>> {
        if let Some(known) = self.known.borrow().as_ref() {
            return Rc::clone(known);
        }
        let read = Rc::new((self.read)());
        *self.known.borrow_mut() = Some(Rc::clone(&read));
        read
    }

    /// Reads the outputs now.
    pub fn refresh(&self) -> Rc<Vec<OutputInfo>> {
        self.stale();
        self.get()
    }

    /// Says the outputs changed: the next [`get`](Self::get) reads them again.
    pub fn stale(&self) {
        self.known.borrow_mut().take();
    }
}
