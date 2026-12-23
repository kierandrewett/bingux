//! The selector's session: which output is active, the region, the window under the pointer, and what a press, a drag, a key and a
//! shortcut do to them (`CaptureTool.qml:24-66,165-219,657-1002,1042-1059`).
//!
//! It holds no screen. The outputs and the windows are given to it as plain rectangles in global logical pixels, and every result
//! is a change of its own fields, which the surface reads and draws. That is what the tests of this file run on.

use crate::options::{Kind, Options, Target};
use crate::region::{Extent, Handle, Hit, Region};
use crate::state::{Escape, Press, State, escape, shortcut};

/// An output, in global logical pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct Screen {
    /// The connector's name.
    pub name: String,
    /// Left edge.
    pub x: f64,
    /// Top edge.
    pub y: f64,
    /// Width.
    pub width: f64,
    /// Height.
    pub height: f64,
}

impl Screen {
    /// The output's size, for the region's rules.
    pub fn extent(&self) -> Extent {
        Extent {
            width: self.width,
            height: self.height,
        }
    }
}

/// A window the window target can choose, in global logical pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    /// Its node in the compositor's tree.
    pub id: u64,
    /// Left edge.
    pub x: f64,
    /// Top edge.
    pub y: f64,
    /// Width.
    pub width: f64,
    /// Height.
    pub height: f64,
    /// Its title, possibly empty.
    pub title: String,
    /// Its application's id, possibly empty.
    pub app_id: String,
    /// The identifier it has on the compositor's toplevel list (`gnoblin-` and sixteen hex digits), which names it to a capture;
    /// empty when the compositor did not say.
    pub toplevel_id: String,
}

impl Window {
    /// Whether a capture can be asked for this window: it has an identifier on the toplevel list to name it by.
    pub fn pickable(&self) -> bool {
        !self.toplevel_id.is_empty()
    }
}

/// What the compositor and the system can do for a capture (`capabilities`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Capabilities {
    /// Whether a screenshot or a recording can be made at all: the recorder is there (`ready`).
    pub ready: bool,
    /// Whether the window target can be captured.
    pub window: bool,
    /// Whether the windows can be listed and chosen with the pointer (`windowPicker`).
    pub window_picker: bool,
    /// Whether sound can be recorded.
    pub audio: bool,
    /// Whether the end of a recording that the stop itself made can be cut (`cleanStop`).
    pub clean_stop: bool,
}

/// What a capture is asked to take (`capture` command of the worker: `kind`, `target`, `screen`, `region`, `windowId` and the settings).
#[derive(Clone, Debug, PartialEq)]
pub struct TakeRequest {
    /// The preferences the capture follows.
    pub options: Options,
    /// The output it is on.
    pub screen: String,
    /// The region, in global logical pixels: the selection, or the whole output for the screen target.
    pub region: Option<Region>,
    /// The window, for the window target.
    pub window: Option<u64>,
}

/// What a press that is held does until it is released.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Drag {
    None,
    /// Drawing a new region from this corner.
    Draw((f64, f64)),
    /// Moving the region, grabbed at this point.
    Move((f64, f64), Region),
    /// Resizing by a handle, grabbed at this point.
    Resize(usize, (f64, f64), Region),
}

/// What the pointer looks like over the selector (`cursorShape`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pointer {
    /// The arrow.
    Arrow,
    /// The cross: a press draws a region.
    Crosshair,
    /// The open hand: a press moves the region.
    Grab,
    /// The closed hand: the region is being moved.
    Grabbing,
    /// A handle's resize arrow, by the handle's index in [`Handle::ALL`].
    Resize(usize),
}

/// Which page of the selector is up (`opened` and `optionsOpen`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Panel {
    /// Nothing is shown.
    Closed,
    /// The selector and the compact toolbar.
    Toolbar,
    /// The selector and the settings page.
    Settings,
}

/// The tool.
#[derive(Clone, Debug)]
pub struct Tool {
    /// The preferences.
    pub options: Options,
    /// What the system can do.
    pub capabilities: Capabilities,
    state: State,
    panel: Panel,
    advanced: bool,
    screens: Vec<Screen>,
    /// The index in `screens` of the output the toolbar is on (`activeScreen`).
    active: usize,
    region: Option<Region>,
    drag: Drag,
    hover: Option<usize>,
    message: String,
    windows: Vec<Window>,
    selected: Option<u64>,
    /// Whether a button of the toolbar holds the keyboard, which stops the arrows from moving the region (the QML's arrows reach the
    /// region only while the toolbar's root item has the focus).
    button_focus: bool,
    /// Whether a request of the portal backend is being served (`requesting`): the tool then shows a screenshot of a region or a
    /// screen whatever the preferences say, and does not change them.
    requesting: bool,
    /// Whether the settings page was asked for while the pictures were being taken: the selector then opens on it.
    settings_wanted: bool,
}

impl Tool {
    /// A tool with `options`, closed, that can do nothing yet.
    pub fn new(options: Options) -> Self {
        Self {
            options,
            capabilities: Capabilities::default(),
            state: State::Idle,
            panel: Panel::Closed,
            advanced: false,
            screens: Vec::new(),
            active: 0,
            region: None,
            drag: Drag::None,
            hover: None,
            message: String::new(),
            windows: Vec::new(),
            selected: None,
            button_focus: false,
            requesting: false,
            settings_wanted: false,
        }
    }

    /// `opened`.
    pub fn opened(&self) -> bool {
        self.panel != Panel::Closed
    }

    /// `state`.
    pub fn state(&self) -> State {
        self.state
    }

    /// `optionsOpen`: the settings page is up.
    pub fn options_open(&self) -> bool {
        self.panel == Panel::Settings
    }

    /// Whether the Advanced row of the settings page is open.
    pub fn advanced(&self) -> bool {
        self.advanced
    }

    /// Opens or closes the Advanced row.
    pub fn toggle_advanced(&mut self) {
        self.advanced = !self.advanced;
    }

    /// `message`: the line at the top of the selector.
    pub fn message(&self) -> &str {
        &self.message
    }

    /// Sets the line at the top.
    pub fn set_message(&mut self, message: impl Into<String>) {
        self.message = message.into();
    }

    /// `regionDragging`: a press is held on the region.
    pub fn dragging(&self) -> bool {
        !matches!(self.drag, Drag::None)
    }

    /// The handle the pointer is on or holds, in [`Handle::ALL`]'s order.
    pub fn hover_handle(&self) -> Option<usize> {
        match self.drag {
            Drag::Resize(index, ..) => Some(index),
            _ => self.hover,
        }
    }

    /// The outputs, in the order the compositor lists them. The active one stays active while it is there.
    pub fn set_screens(&mut self, screens: Vec<Screen>) {
        let name = self.screens.get(self.active).map(|s| s.name.clone());
        self.screens = screens;
        self.active = name
            .and_then(|name| self.screens.iter().position(|s| s.name == name))
            .unwrap_or(0);
        if let (Some(region), Some(screen)) = (self.region, self.screens.get(self.active))
            && !region.valid_in(screen.extent())
        {
            self.region = Some(Region::initial(screen.extent()));
        }
    }

    /// The outputs.
    pub fn screens(&self) -> &[Screen] {
        &self.screens
    }

    /// The index of the active output.
    pub fn active(&self) -> usize {
        self.active
    }

    /// The target as the tool treats it (`captureTarget`): the preference, but a region for a window while a request is served,
    /// which a request has no use for. The preference itself is left as it is.
    pub fn target(&self) -> Target {
        if self.requesting && self.options.target == Target::Window {
            Target::Region
        } else {
            self.options.target
        }
    }

    /// The kind as the tool treats it (`captureKind`): the preference, but a screenshot while a request is served.
    pub fn kind(&self) -> Kind {
        if self.requesting {
            Kind::Screenshot
        } else {
            self.options.kind
        }
    }

    /// Whether a request of the portal backend is being served.
    pub fn requesting(&self) -> bool {
        self.requesting
    }

    /// A request began (`activeRequest` set) or ended.
    pub fn set_requesting(&mut self, requesting: bool) {
        self.requesting = requesting;
    }

    /// The region, in the active output's own pixels.
    pub fn region(&self) -> Option<Region> {
        self.region
    }

    /// Puts the region back to its first place on the active output (`resetRegion`).
    pub fn reset_region(&mut self) {
        if let Some(screen) = self.screens.get(self.active) {
            self.region = Some(Region::initial(screen.extent()));
        }
    }

    /// Replaces the region when it fits the active output (`configure`'s region). Returns whether it did.
    pub fn set_region(&mut self, region: Region) -> bool {
        let fits = self
            .screens
            .get(self.active)
            .is_some_and(|screen| region.valid_in(screen.extent()));
        if fits {
            self.region = Some(region);
        }
        fits
    }

    /// The windows the window target lists, in the order the compositor gave them.
    pub fn set_windows(&mut self, windows: Vec<Window>) {
        if let Some(id) = self.selected
            && !windows.iter().any(|w| w.id == id)
        {
            self.selected = None;
        }
        self.windows = windows;
    }

    /// The listed windows.
    pub fn windows(&self) -> &[Window] {
        &self.windows
    }

    /// The window the pointer is over or Tab chose.
    pub fn selected_window(&self) -> Option<&Window> {
        self.selected
            .and_then(|id| self.windows.iter().find(|w| w.id == id))
    }

    /// `directWindowPicker`: windows are chosen on the selector with the pointer.
    pub fn direct_window_picker(&self) -> bool {
        self.capabilities.window_picker
    }

    /// Whether the window target can be chosen on the toolbar: the QML disables it while a request is served, and when the
    /// recorder is up and cannot capture windows (`CaptureTool.qml:1186`).
    pub fn window_enabled(&self) -> bool {
        !self.requesting && (!self.capabilities.ready || self.capabilities.window)
    }

    /// Whether the mode can be chosen on the toolbar: not while a request is served (`CaptureTool.qml:1245`).
    pub fn kind_enabled(&self) -> bool {
        !self.requesting
    }

    /// Whether the shutter can be pressed (`CaptureTool.qml:1281`).
    pub fn shutter_enabled(&self) -> bool {
        self.capabilities.ready
            && !self.state.busy()
            && (self.target() != Target::Window
                || (self.capabilities.window
                    && (!self.direct_window_picker() || self.selected.is_some())))
    }

    /// What the shortcut does now.
    pub fn shortcut(&self) -> Press {
        shortcut(self.state, self.opened())
    }

    /// The shortcut was pressed to open the selector and the frozen pictures are being taken (`open`, `state = "preparing"`).
    pub fn begin_prepare(&mut self) {
        self.message.clear();
        self.selected = None;
        self.windows.clear();
        self.settings_wanted = false;
        self.state = State::Preparing;
    }

    /// The tool's phase, as the worker's events move it (`handle`).
    pub fn set_state(&mut self, state: State) {
        self.state = state;
    }

    /// Opens the selector on the first output (`open`, past the part that stops, cancels or closes): the window list and the choice
    /// of a window are cleared, and the region goes back to its first place when it was never set.
    pub fn open(&mut self) {
        self.message.clear();
        self.selected = None;
        self.windows.clear();
        self.drag = Drag::None;
        self.hover = None;
        self.button_focus = false;
        self.active = 0;
        if self.region.is_none() {
            self.reset_region();
        }
        self.state = State::Selecting;
        self.panel = if std::mem::take(&mut self.settings_wanted) {
            Panel::Settings
        } else {
            Panel::Toolbar
        };
    }

    /// Closes the selector (`close`). A recording or a countdown goes on.
    pub fn close(&mut self) {
        self.panel = Panel::Closed;
        self.settings_wanted = false;
        self.drag = Drag::None;
        self.hover = None;
        if self.state == State::Selecting || self.state == State::Preparing {
            self.state = State::Idle;
        }
    }

    /// Escape (`backOrClose`): the settings page goes back, the toolbar closes.
    pub fn escape(&mut self) -> Escape {
        let what = escape(self.options_open());
        match what {
            Escape::BackToToolbar => self.panel = Panel::Toolbar,
            Escape::Close => self.close(),
        }
        what
    }

    /// The settings toggle, and the page's back button. While the pictures are being taken nothing is up to show a page on, so the
    /// wish is kept for the selector that comes up then (`openOptions` while `preparing`).
    pub fn set_options_open(&mut self, open: bool) {
        if self.opened() {
            self.panel = if open {
                Panel::Settings
            } else {
                Panel::Toolbar
            };
        } else if self.state == State::Preparing {
            self.settings_wanted = open;
        }
    }

    /// Whether Return is the shutter's: the toolbar page is up and no press is held on the region (`CaptureTool.qml:711`). Elsewhere
    /// it is the focused control's.
    pub fn return_takes(&self) -> bool {
        self.panel == Panel::Toolbar && !self.dragging()
    }

    /// The shutter or Return (`take`): what to capture, when a capture can be made now. It is `None` while the recorder is not ready,
    /// a capture is under way, the settings page is up or a press is held on the region.
    pub fn take(&mut self) -> Option<TakeRequest> {
        if !(self.shutter_enabled() && self.panel == Panel::Toolbar && !self.dragging()) {
            return None;
        }
        let screen = self.screens.get(self.active)?;
        let region = match self.target() {
            Target::Region => self
                .region
                .map(|r| Region::new(screen.x + r.x, screen.y + r.y, r.width, r.height)),
            Target::Screen => Some(Region::new(screen.x, screen.y, screen.width, screen.height)),
            Target::Window => None,
        };
        let mut options = self.options.clone();
        options.kind = self.kind();
        options.target = self.target();
        let request = TakeRequest {
            options,
            screen: screen.name.clone(),
            region,
            window: (self.target() == Target::Window)
                .then_some(self.selected)
                .flatten(),
        };
        self.panel = Panel::Closed;
        self.state = State::Countdown;
        Some(request)
    }

    /// Records that a toolbar button holds the keyboard (or no longer does).
    pub fn set_button_focus(&mut self, focused: bool) {
        self.button_focus = focused;
    }

    /// An arrow key (`Keys.onPressed`): the region moves by 1 px, or 10 with Shift, when the target is a region and the toolbar's root
    /// item has the keyboard. Returns whether it moved.
    pub fn nudge(&mut self, dx: f64, dy: f64) -> bool {
        if self.target() != Target::Region || self.button_focus || !self.opened() {
            return false;
        }
        let (Some(region), Some(screen)) = (self.region, self.screens.get(self.active)) else {
            return false;
        };
        self.region = Some(region.nudged(screen.extent(), dx, dy));
        true
    }

    /// A press on the selector of output `screen` at `(x, y)` of that output (`selectionDrag` and the handles).
    pub fn press(&mut self, screen: usize, x: f64, y: f64) {
        if screen >= self.screens.len() {
            return;
        }
        self.button_focus = false;
        // A press on any output makes it the active one, and the toolbar follows.
        let was = self.active;
        self.active = screen;
        match self.target() {
            Target::Region => {
                let extent = self.screens[screen].extent();
                let current = (screen == was).then_some(self.region).flatten();
                match current.map_or(Hit::Outside, |region| region.hit(x, y)) {
                    Hit::Handle(index) => {
                        let region = current.unwrap_or_default();
                        self.drag = Drag::Resize(index, (x, y), region);
                    }
                    Hit::Body => {
                        let region = current.unwrap_or_default();
                        self.drag = Drag::Move((x, y), region);
                    }
                    Hit::Outside => {
                        let (region, origin) = Region::press(extent, x, y);
                        self.region = Some(region);
                        self.drag = Drag::Draw(origin);
                    }
                }
            }
            Target::Window => {
                self.hover_window(screen, x, y);
            }
            Target::Screen => {}
        }
    }

    /// The pointer moved on the selector of output `screen` (`onPositionChanged`).
    pub fn moved(&mut self, screen: usize, x: f64, y: f64) {
        if screen >= self.screens.len() {
            return;
        }
        let extent = self.screens[screen].extent();
        match self.drag {
            Drag::Draw(origin) if screen == self.active => {
                self.region = Some(Region::draw(extent, origin, x, y));
            }
            Drag::Move(origin, initial) if screen == self.active => {
                self.region = Some(initial.moved(extent, origin, (x, y)));
            }
            Drag::Resize(index, origin, initial) if screen == self.active => {
                self.region = Some(initial.resized(extent, Handle::ALL[index], origin, (x, y)));
            }
            Drag::None => {
                if self.target() == Target::Region && screen == self.active {
                    self.hover = self.region.and_then(|region| match region.hit(x, y) {
                        Hit::Handle(index) => Some(index),
                        _ => None,
                    });
                } else {
                    self.hover = None;
                }
                self.hover_window(screen, x, y);
            }
            _ => {}
        }
    }

    /// The pointer's shape at `(x, y)` of output `screen`.
    pub fn pointer(&self, screen: usize, x: f64, y: f64) -> Pointer {
        match self.drag {
            Drag::Move(..) => return Pointer::Grabbing,
            Drag::Resize(index, ..) => return Pointer::Resize(index),
            Drag::Draw(..) => return Pointer::Crosshair,
            Drag::None => {}
        }
        if self.target() != Target::Region {
            return Pointer::Arrow;
        }
        match self
            .region
            .filter(|_| screen == self.active)
            .map_or(Hit::Outside, |region| region.hit(x, y))
        {
            Hit::Handle(index) => Pointer::Resize(index),
            Hit::Body => Pointer::Grab,
            Hit::Outside => Pointer::Crosshair,
        }
    }

    /// The press ended or was taken back.
    pub fn release(&mut self) {
        self.drag = Drag::None;
    }

    /// A press on the selector ended where it began, over output `screen` at `(x, y)` (`selectionDrag.onClicked`): with the window
    /// target and the direct picker the window under the pointer is chosen. Returns whether there is one, which is the capture the
    /// click asks for.
    pub fn click(&mut self, screen: usize, x: f64, y: f64) -> bool {
        if self.target() != Target::Window || !self.direct_window_picker() {
            return false;
        }
        self.hover_window(screen, x, y);
        self.selected.is_some()
    }

    /// The pointer left the selector of an output.
    pub fn left(&mut self) {
        if self.drag == Drag::None {
            self.hover = None;
        }
    }

    /// `hoverWindow`: with the window target and the direct picker, the window under the pointer is the chosen one. A window that has
    /// no identifier yet is under the pointer all the same, so it hides the windows beneath it; it just cannot be chosen, and nothing is
    /// until the pointer leaves it.
    pub fn hover_window(&mut self, screen: usize, x: f64, y: f64) {
        if self.target() != Target::Window || !self.direct_window_picker() {
            return;
        }
        let Some(output) = self.screens.get(screen) else {
            return;
        };
        let (gx, gy) = (output.x + x, output.y + y);
        self.active = screen;
        self.selected = self
            .windows
            .iter()
            .find(|w| gx >= w.x && gy >= w.y && gx < w.x + w.width && gy < w.y + w.height)
            .filter(|w| w.pickable())
            .map(|w| w.id);
    }

    /// `cycleWindow`: Tab and Shift+Tab choose the next or the previous window, wrapping, and move the active output to the one the
    /// window is on. A window with no identifier yet is passed over.
    pub fn cycle_window(&mut self, direction: i64) {
        let pickable: Vec<&Window> = self.windows.iter().filter(|w| w.pickable()).collect();
        if pickable.is_empty() {
            return;
        }
        let count = pickable.len() as i64;
        let index = self
            .selected
            .and_then(|id| pickable.iter().position(|w| w.id == id))
            .map_or(-1, |index| index as i64);
        let next = (index + direction).rem_euclid(count) as usize;
        let window = pickable[next].clone();
        self.selected = Some(window.id);
        if let Some(screen) = self.screens.iter().position(|s| {
            window.x < s.x + s.width
                && window.x + window.width > s.x
                && window.y < s.y + s.height
                && window.y + window.height > s.y
        }) {
            self.active = screen;
        }
    }

    /// Tab and Shift+Tab are the tool's while the window target with the direct picker is up and the settings are not.
    pub fn tab_cycles_windows(&self) -> bool {
        self.panel == Panel::Toolbar
            && self.target() == Target::Window
            && self.direct_window_picker()
    }

    /// Whether the kind of capture is a recording.
    pub fn recording(&self) -> bool {
        self.kind() == Kind::Recording
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screens() -> Vec<Screen> {
        vec![
            Screen {
                name: "A".to_owned(),
                x: 0.0,
                y: 0.0,
                width: 1920.0,
                height: 1080.0,
            },
            Screen {
                name: "B".to_owned(),
                x: 1920.0,
                y: 0.0,
                width: 1280.0,
                height: 720.0,
            },
        ]
    }

    fn window(id: u64, x: f64, y: f64, width: f64, height: f64) -> Window {
        Window {
            id,
            x,
            y,
            width,
            height,
            title: format!("w{id}"),
            app_id: String::new(),
            toplevel_id: format!("gnoblin-{id:016x}"),
        }
    }

    fn tool() -> Tool {
        let mut tool = Tool::new(Options::default());
        tool.set_screens(screens());
        tool.open();
        tool
    }

    #[test]
    fn opening_puts_the_default_region_on_the_first_output_and_keeps_it_after() {
        let mut tool = tool();
        assert_eq!(
            tool.region(),
            Some(Region::new(384.0, 216.0, 1152.0, 540.0))
        );
        assert_eq!(tool.state(), State::Selecting);
        tool.press(0, 10.0, 10.0);
        tool.moved(0, 100.0, 100.0);
        tool.release();
        let drawn = tool.region();
        tool.close();
        tool.open();
        assert_eq!(tool.region(), drawn, "the region is remembered");
    }

    #[test]
    fn a_press_outside_draws_inside_moves_and_on_a_handle_resizes() {
        let mut tool = tool();
        tool.press(0, 100.0, 100.0);
        assert!(tool.dragging());
        tool.moved(0, 300.0, 250.0);
        assert_eq!(tool.region(), Some(Region::new(100.0, 100.0, 200.0, 150.0)));
        tool.release();
        assert!(!tool.dragging());
        tool.press(0, 200.0, 170.0);
        tool.moved(0, 230.0, 190.0);
        assert_eq!(tool.region(), Some(Region::new(130.0, 120.0, 200.0, 150.0)));
        tool.release();
        // the bottom right corner
        tool.press(0, 330.0, 270.0);
        tool.moved(0, 400.0, 300.0);
        assert_eq!(tool.region(), Some(Region::new(130.0, 120.0, 270.0, 180.0)));
        assert_eq!(tool.hover_handle(), Some(3));
        tool.release();
    }

    #[test]
    fn the_pointer_is_a_cross_outside_a_hand_inside_and_an_arrow_on_a_handle() {
        let mut tool = tool();
        let region = tool.region().unwrap();
        assert_eq!(tool.pointer(0, 10.0, 10.0), Pointer::Crosshair);
        assert_eq!(
            tool.pointer(0, region.x + 100.0, region.y + 100.0),
            Pointer::Grab
        );
        assert_eq!(tool.pointer(0, region.x, region.y), Pointer::Resize(0));
        assert_eq!(
            tool.pointer(1, 100.0, 100.0),
            Pointer::Crosshair,
            "another output has no region yet"
        );
        tool.press(0, region.x + 100.0, region.y + 100.0);
        assert_eq!(tool.pointer(0, 0.0, 0.0), Pointer::Grabbing);
        tool.release();
        tool.options.target = Target::Screen;
        assert_eq!(tool.pointer(0, 10.0, 10.0), Pointer::Arrow);
    }

    #[test]
    fn the_pointer_on_a_handle_lights_it_until_it_leaves() {
        let mut tool = tool();
        let region = tool.region().unwrap();
        tool.moved(0, region.x, region.y);
        assert_eq!(tool.hover_handle(), Some(0));
        tool.moved(0, region.x + 200.0, region.y + 100.0);
        assert_eq!(tool.hover_handle(), None);
        tool.moved(0, region.x + region.width / 2.0, region.y);
        assert_eq!(tool.hover_handle(), Some(4));
        tool.left();
        assert_eq!(tool.hover_handle(), None);
    }

    #[test]
    fn a_press_on_another_output_makes_it_active_with_a_new_region() {
        let mut tool = tool();
        tool.press(1, 40.0, 50.0);
        assert_eq!(tool.active(), 1);
        assert_eq!(tool.region(), Some(Region::new(40.0, 50.0, 2.0, 2.0)));
        tool.moved(1, 140.0, 150.0);
        assert_eq!(tool.region(), Some(Region::new(40.0, 50.0, 100.0, 100.0)));
    }

    #[test]
    fn the_arrows_nudge_a_region_until_a_button_has_the_keyboard() {
        let mut tool = tool();
        assert!(tool.nudge(10.0, 0.0));
        assert_eq!(tool.region().unwrap().x, 394.0);
        tool.set_button_focus(true);
        assert!(!tool.nudge(10.0, 0.0));
        tool.set_button_focus(false);
        tool.options.target = Target::Screen;
        assert!(!tool.nudge(10.0, 0.0), "only a region moves");
    }

    #[test]
    fn escape_leaves_the_settings_and_then_closes() {
        let mut tool = tool();
        tool.set_options_open(true);
        assert_eq!(tool.escape(), Escape::BackToToolbar);
        assert!(tool.opened());
        assert_eq!(tool.escape(), Escape::Close);
        assert!(!tool.opened());
        assert_eq!(tool.state(), State::Idle);
    }

    #[test]
    fn the_window_under_the_pointer_is_chosen_with_the_direct_picker() {
        let mut tool = tool();
        tool.options.target = Target::Window;
        tool.capabilities.window_picker = true;
        tool.set_windows(vec![
            window(1, 100.0, 100.0, 400.0, 300.0),
            window(2, 2000.0, 50.0, 500.0, 400.0),
        ]);
        tool.moved(0, 150.0, 150.0);
        assert_eq!(tool.selected_window().map(|w| w.id), Some(1));
        tool.moved(1, 100.0, 100.0);
        assert_eq!(
            tool.selected_window().map(|w| w.id),
            Some(2),
            "output B starts at 1920"
        );
        assert_eq!(tool.active(), 1);
        tool.moved(1, 900.0, 600.0);
        assert_eq!(tool.selected_window(), None);
    }

    #[test]
    fn a_click_chooses_the_window_under_it_and_asks_for_the_capture_only_over_one() {
        let mut tool = tool();
        tool.options.target = Target::Window;
        tool.capabilities.window_picker = true;
        tool.set_windows(vec![window(1, 100.0, 100.0, 400.0, 300.0)]);
        assert!(tool.click(0, 150.0, 150.0), "a window is under the pointer");
        assert_eq!(tool.selected_window().map(|w| w.id), Some(1));
        assert!(!tool.click(0, 900.0, 600.0), "no window there: no capture");
        assert_eq!(tool.selected_window(), None);
        tool.options.target = Target::Region;
        assert!(
            !tool.click(0, 150.0, 150.0),
            "only the window target takes a click"
        );
        tool.options.target = Target::Window;
        tool.capabilities.window_picker = false;
        assert!(
            !tool.click(0, 150.0, 150.0),
            "and only with the direct picker"
        );
    }

    #[test]
    fn a_window_with_no_identifier_hides_what_is_under_it_and_cannot_be_chosen() {
        let mut tool = tool();
        tool.options.target = Target::Window;
        tool.capabilities.window_picker = true;
        let mut top = window(2, 100.0, 100.0, 200.0, 200.0);
        top.toplevel_id = String::new();
        // The stacking order puts the topmost first.
        tool.set_windows(vec![top, window(1, 50.0, 50.0, 600.0, 500.0)]);
        assert!(
            !tool.click(0, 150.0, 150.0),
            "the window on top has no name yet: the pointer is over it, not over the one beneath"
        );
        assert_eq!(tool.selected_window(), None);
        assert!(
            tool.click(0, 400.0, 400.0),
            "beside it the window beneath is chosen"
        );
        assert_eq!(tool.selected_window().map(|w| w.id), Some(1));
        tool.cycle_window(1);
        assert_eq!(
            tool.selected_window().map(|w| w.id),
            Some(1),
            "Tab passes it over"
        );
    }

    #[test]
    fn a_request_is_a_screenshot_of_a_region_or_a_screen_and_leaves_the_preferences_alone() {
        let mut tool = tool();
        tool.capabilities = Capabilities {
            ready: true,
            window: true,
            window_picker: true,
            ..Capabilities::default()
        };
        tool.options.kind = Kind::Recording;
        tool.options.target = Target::Window;
        assert!(tool.window_enabled() && tool.kind_enabled());
        assert_eq!(tool.kind(), Kind::Recording);
        tool.set_requesting(true);
        assert_eq!(tool.kind(), Kind::Screenshot);
        assert_eq!(tool.target(), Target::Region, "a window is a region here");
        assert!(
            !tool.window_enabled() && !tool.kind_enabled(),
            "the toolbar cannot choose the window or the mode meanwhile"
        );
        assert_eq!(
            (tool.options.kind, tool.options.target),
            (Kind::Recording, Target::Window),
            "the preferences are not touched"
        );
        // A press draws a region, which the window target would not have.
        tool.press(0, 100.0, 100.0);
        tool.moved(0, 300.0, 250.0);
        tool.release();
        assert_eq!(tool.region(), Some(Region::new(100.0, 100.0, 200.0, 150.0)));
        let request = tool.take().expect("a region on a ready recorder");
        assert_eq!(request.options.kind, Kind::Screenshot);
        assert_eq!(request.options.target, Target::Region);
        assert_eq!(request.window, None);
        assert_eq!(
            (tool.options.kind, tool.options.target),
            (Kind::Recording, Target::Window)
        );
        tool.set_requesting(false);
        assert_eq!(
            (tool.kind(), tool.target()),
            (Kind::Recording, Target::Window)
        );
        // A screen stays a screen.
        tool.options.target = Target::Screen;
        tool.set_requesting(true);
        assert_eq!(tool.target(), Target::Screen);
    }

    #[test]
    fn tab_cycles_the_windows_round_and_moves_to_the_output_of_the_chosen_one() {
        let mut tool = tool();
        tool.options.target = Target::Window;
        tool.capabilities.window_picker = true;
        assert!(tool.tab_cycles_windows());
        tool.set_windows(vec![
            window(1, 100.0, 100.0, 400.0, 300.0),
            window(2, 2000.0, 50.0, 500.0, 400.0),
        ]);
        tool.cycle_window(1);
        assert_eq!(tool.selected_window().map(|w| w.id), Some(1));
        tool.cycle_window(1);
        assert_eq!(tool.selected_window().map(|w| w.id), Some(2));
        assert_eq!(tool.active(), 1);
        tool.cycle_window(1);
        assert_eq!(tool.selected_window().map(|w| w.id), Some(1), "wraps");
        tool.cycle_window(-1);
        assert_eq!(tool.selected_window().map(|w| w.id), Some(2));
        tool.set_options_open(true);
        assert!(!tool.tab_cycles_windows());
    }

    #[test]
    fn nothing_can_be_taken_until_the_worker_says_it_can_capture() {
        let mut tool = tool();
        assert!(!tool.shutter_enabled());
        assert!(
            tool.window_enabled(),
            "the window target can be chosen until the worker says it cannot"
        );
        assert_eq!(tool.take(), None);
        tool.capabilities.ready = true;
        assert!(tool.shutter_enabled());
        tool.options.target = Target::Window;
        assert!(
            !tool.shutter_enabled(),
            "a window needs the window capability"
        );
        tool.capabilities.window = true;
        assert!(tool.shutter_enabled());
        tool.capabilities.window_picker = true;
        assert!(
            !tool.shutter_enabled(),
            "and a chosen window with the direct picker"
        );
    }

    #[test]
    fn a_take_names_the_region_in_global_pixels_and_closes_the_selector() {
        let mut tool = tool();
        tool.capabilities.ready = true;
        tool.press(1, 100.0, 100.0);
        tool.moved(1, 300.0, 250.0);
        assert_eq!(tool.take(), None, "not while the press is held");
        tool.release();
        let request = tool.take().expect("a region on a ready recorder");
        assert_eq!(request.screen, "B");
        assert_eq!(
            request.region,
            Some(Region::new(2020.0, 100.0, 200.0, 150.0))
        );
        assert!(!tool.opened());
        assert_eq!(tool.state(), State::Countdown);
        assert_eq!(tool.take(), None, "nothing is taken twice");
    }

    #[test]
    fn preparing_clears_the_last_choice_and_closing_it_goes_idle() {
        let mut tool = tool();
        tool.set_message("old");
        tool.close();
        tool.begin_prepare();
        assert_eq!(tool.state(), State::Preparing);
        assert_eq!(tool.message(), "");
        assert!(
            !tool.opened(),
            "the selector is not up while the pictures are taken"
        );
        tool.close();
        assert_eq!(tool.state(), State::Idle);
        tool.set_state(State::Saved);
        tool.close();
        assert_eq!(
            tool.state(),
            State::Saved,
            "a finished capture is not undone by closing"
        );
    }

    #[test]
    fn a_region_that_does_not_fit_a_changed_output_goes_back_to_the_start() {
        let mut tool = tool();
        tool.press(0, 1800.0, 1000.0);
        tool.moved(0, 1900.0, 1070.0);
        tool.release();
        let mut smaller = screens();
        smaller[0].width = 1280.0;
        smaller[0].height = 720.0;
        tool.set_screens(smaller);
        assert_eq!(tool.region(), Some(Region::new(256.0, 144.0, 768.0, 360.0)));
    }
}
