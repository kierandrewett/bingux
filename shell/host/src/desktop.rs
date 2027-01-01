//! The desktop events the plugins of the shell speak with each other (`design/shell.md`, "Decisions").
//!
//! The wallpaper owns the bare desktop and its menu; the desktop-items plugin draws the files on it; the dock owns the apps a
//! person carries out of it. They do not reach into one another: each says what happened as an event.
//!
//! | Event                  | From          | To           | Arguments                                         |
//! | ---------------------- | ------------- | ------------ | ------------------------------------------------- |
//! | `bingux.desktop.menu`  | desktop-items | wallpaper    | the output's connector, then x and y on that output |
//! | `bingux.desktop.drop-app` | dock       | desktop-items | the desktop file's id, then x and y in global pixels |

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use gnoblin::Val;

use crate::Waker;

/// A right press landed on the empty desktop of an output, where the files are: the wallpaper opens the desktop menu there.
pub const MENU: &str = "bingux.desktop.menu";
/// An application was carried out of the dock and dropped on the desktop: the desktop-items plugin writes its launcher there.
pub const DROP_APP: &str = "bingux.desktop.drop-app";

/// Where the desktop menu is asked for: on `connector`, at (`x`, `y`) in that output's own logical pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct MenuAt {
    /// The output's connector.
    pub connector: String,
    /// Horizontal position on the output.
    pub x: f64,
    /// Vertical position on the output.
    pub y: f64,
}

/// The arguments of [`MENU`].
pub fn menu_args(at: &MenuAt) -> Vec<Val> {
    vec![
        Val::Text(at.connector.clone()),
        Val::Double(at.x),
        Val::Double(at.y),
    ]
}

/// What the arguments of [`MENU`] say.
pub fn menu_of(args: &[Val]) -> Option<MenuAt> {
    match args {
        [Val::Text(connector), Val::Double(x), Val::Double(y)] => Some(MenuAt {
            connector: connector.clone(),
            x: *x,
            y: *y,
        }),
        _ => None,
    }
}

/// An application dropped on the desktop: its desktop file's id (`org.example.App.desktop`) and where, in global logical pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct Dropped {
    /// The desktop file's id, with `.desktop`.
    pub desktop_id: String,
    /// Horizontal position, global.
    pub x: f64,
    /// Vertical position, global.
    pub y: f64,
}

/// The arguments of [`DROP_APP`].
pub fn drop_args(dropped: &Dropped) -> Vec<Val> {
    vec![
        Val::Text(dropped.desktop_id.clone()),
        Val::Double(dropped.x),
        Val::Double(dropped.y),
    ]
}

/// What the arguments of [`DROP_APP`] say.
pub fn dropped_of(args: &[Val]) -> Option<Dropped> {
    match args {
        [Val::Text(desktop_id), Val::Double(x), Val::Double(y)] if !desktop_id.is_empty() => {
            Some(Dropped {
                desktop_id: desktop_id.clone(),
                x: *x,
                y: *y,
            })
        }
        _ => None,
    }
}

/// A content's mailbox for [`MENU`]: an event handler cannot reach a content, so the handler leaves the place here and wakes the
/// content, which takes it in its next turn.
pub struct MenuAsk {
    connector: String,
    pending: Cell<Option<(f64, f64)>>,
    waker: RefCell<Option<Waker>>,
}

impl MenuAsk {
    /// The host's waker for the content, so an ask makes the content take a turn.
    pub fn set_waker(&self, waker: Waker) {
        *self.waker.borrow_mut() = Some(waker);
    }

    /// Whether an ask is waiting: the content has a turn due.
    pub fn pending(&self) -> bool {
        self.pending.get().is_some()
    }

    /// Takes the ask: where on the output the menu is wanted.
    pub fn take(&self) -> Option<(f64, f64)> {
        self.pending.take()
    }
}

/// Every [`MenuAsk`] of a plugin, so one event reaches the content of the output it names.
#[derive(Clone, Default)]
pub struct MenuAsks {
    all: Rc<RefCell<Vec<Weak<MenuAsk>>>>,
}

impl MenuAsks {
    /// A mailbox for the content of the output `connector`; it is forgotten when the content drops it.
    pub fn register(&self, connector: &str) -> Rc<MenuAsk> {
        let made = Rc::new(MenuAsk {
            connector: connector.to_owned(),
            pending: Cell::new(None),
            waker: RefCell::new(None),
        });
        let mut all = self.all.borrow_mut();
        all.retain(|one| one.strong_count() > 0);
        all.push(Rc::downgrade(&made));
        made
    }

    /// Leaves `at` in the mailbox of the output it names and wakes its content.
    pub fn ask(&self, at: &MenuAt) {
        let all: Vec<Rc<MenuAsk>> = self.all.borrow().iter().filter_map(Weak::upgrade).collect();
        for one in all.iter().filter(|one| one.connector == at.connector) {
            one.pending.set(Some((at.x, at.y)));
            if let Some(waker) = one.waker.borrow().as_ref() {
                waker.wake();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_menu_request_survives_its_arguments() {
        let at = MenuAt {
            connector: "HDMI-A-1".to_owned(),
            x: 12.5,
            y: 40.0,
        };
        assert_eq!(menu_of(&menu_args(&at)), Some(at));
        assert_eq!(menu_of(&[Val::Text("x".to_owned())]), None);
    }

    #[test]
    fn an_ask_reaches_the_content_of_the_output_it_names_and_only_that() {
        let asks = MenuAsks::default();
        let (a, b) = (asks.register("DP-1"), asks.register("DP-2"));
        asks.ask(&MenuAt {
            connector: "DP-2".to_owned(),
            x: 3.0,
            y: 4.0,
        });
        assert!(!a.pending());
        assert_eq!(b.take(), Some((3.0, 4.0)));
        assert_eq!(b.take(), None, "an ask is taken once");
    }

    #[test]
    fn a_dropped_app_survives_its_arguments() {
        let dropped = Dropped {
            desktop_id: "a.desktop".to_owned(),
            x: 700.0,
            y: 300.25,
        };
        assert_eq!(dropped_of(&drop_args(&dropped)), Some(dropped));
        assert_eq!(
            dropped_of(&[Val::Text(String::new()), Val::Double(1.0), Val::Double(2.0)]),
            None,
            "no id, no launcher"
        );
    }
}
