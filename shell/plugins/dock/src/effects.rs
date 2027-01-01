//! What the dock's model asks of the plugin around it.
//!
//! The model decides and never touches the compositor, the disk or a program. Each of those is an [`Effect`] the plugin carries out
//! after the call that made it, so a test drives the model with a made-up clock and reads what it asked for.

use crate::folders::Layout;
use crate::launch::Notice;
use crate::state::DockState;
use crate::windows::Act;

/// A point or a rectangle of the output, in global logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Place {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Place {
    pub fn centre(&self) -> f64 {
        self.x + self.width / 2.0
    }
}

/// What a folder's card is opened for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Intent {
    #[default]
    Plain,
    /// A folder just made: its name is selected to be typed over.
    Rename,
    /// The menu's "Change colour": the colours show.
    Colour,
    /// Opened from the keyboard: the first app is focused.
    Keyboard,
}

/// What the plugin carries out.
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    /// Something to do to a window.
    Window(Act),
    /// Start the app of `desktop_id` (`launch-application`). `group` and `serial` identify the attempt a failure is for.
    Launch {
        group: String,
        serial: u64,
        desktop_id: String,
        new_window: bool,
    },
    /// Start one of the app's desktop actions.
    LaunchAction { desktop_id: String, action: String },
    /// Tell the compositor a launch is on its way: the cursor and the window that follows know it.
    BeginFeedback { group: String, desktop_id: String },
    /// The launch is over.
    EndFeedback { group: String },
    /// The icon of the tile grows and fades where the app starts (`SearchLaunchEffect`).
    LaunchGrowth { group: String },
    /// Write the layout: `patch` is what changes in `bingux.toml`, `state` what the dock's own state file holds from now on
    /// (the layout is not in the preferences yet). Either is `None` when nothing in that file changes.
    Save {
        layout: Layout,
        patch: Option<serde_json::Value>,
        state: Option<DockState>,
    },
    /// "Could not open <app>", with a Retry.
    Notify(Notice),
    /// A tile was used: the search panel, if it is up, closes.
    Interacted,
    /// An app was carried up out of the dock and let go over the desktop: `at` is where, in global logical pixels.
    DropOnDesktop { desktop_id: String, at: (f64, f64) },
    /// Open the app's menu over the tile; `tile` is what it hangs from ([`Dock::menu_anchor`](crate::dock::Dock::menu_anchor)).
    AppMenu { group: String, tile: Place },
    /// Close the app menu.
    CloseAppMenu,
    /// Open a folder's menu at the top centre of its tile.
    FolderMenu { folder: String, at: (f64, f64) },
    /// Show a folder's card, or take it away.
    Folder(FolderCard),
    /// The tooltip over a tile.
    Tooltip(TooltipCard),
    /// Take the pointer so the drag goes on outside the surface; or give it back.
    GrabPointer(bool),
}

/// What a folder's card is asked to do.
#[derive(Clone, Debug, PartialEq)]
pub enum FolderCard {
    Open { folder: String, intent: Intent },
    Close,
    Page(usize),
}

/// What the tooltip card is asked to do.
#[derive(Clone, Debug, PartialEq)]
pub enum TooltipCard {
    Show { text: String, tile: Place },
    Move { text: String, tile: Place },
    Hide,
}
