//! The dock's popups: the app menu, the folder menu and the folder's card.

use std::rc::Rc;

use crate::effects::Effect;
use crate::plugin::Plugin;

/// Carries out what the model asked of a popup.
pub fn carry_out(_plugin: &Rc<Plugin>, _effect: Effect) {}
