//! The window tools: what happens when the compositor asks for a window menu, a window stops answering, a display is to be
//! identified, a window is moved with the keys, or a person logs in for the first time.
//!
//! The rules (which rows, which window is asked about, which numbers) are the modules beside this one; this joins them with the
//! carriers (`crate::carrier`) and the cards (`crate::cards`) and holds the state of what is on screen.

use std::cell::{Cell, RefCell};
use std::process::{Command, Stdio};
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use bingux_shell_host::dock_edge::Edge;
use bingux_shell_host::panels::Dismissals;
use bingux_shell_host::{Caps, Handle, PopupId, Waker};
use bingux_ui::desktop::{
    desk_dialog, desk_dialog_switch_row, display_label, workspace_change_card,
};
use bingux_ui::embed::Shared;
use bingux_ui::embed::view::IntoElement;

use crate::cards::{self, Card, Kind, Place};
use crate::carrier::{Carriers, MenuRequest};
use crate::identify::{self, Labels};
use crate::intro::{self, Decision, Paths};
use crate::live::Desktop;
use crate::rows::{self, Action};
use crate::shortcuts::Requests;
use crate::unresponsive::{Hung, Queue};
use crate::workspace::{self, State as ChangeState, Workspace};

/// How far the move and resize hint is from its output's corner, in logical pixels.
const HINT_AT: f64 = 20.0;

/// The room between the dock's top and the workspace change card: `Theme.gap * 2`.
const CHANGE_ABOVE_DOCK: f64 = 16.0;

/// What the shortcut approval dialog says under its title.
const SHORTCUTS_BODY: &str = "Pressing an allowed shortcut sends it to this application, even when another window has focus.";
/// What the not-responding dialog says under its title (`NotRespondingDialog.qml:80`).
const DIALOG_BODY: &str = "You can wait for it to respond, or force it to quit. Unsaved work in this application is lost.";

/// The dialog on screen: which window it is about.
struct Shown {
    popup: PopupId,
    window: u64,
}

/// The labels on screen.
struct LabelsUp {
    popups: Vec<PopupId>,
}

/// The workspace change label on screen: its card, where it is and what it says.
struct ChangeUp {
    popup: PopupId,
    connector: String,
    said: Shared<Workspace>,
}

/// Runs a closure on the plugin's thread after a delay.
pub type After = Rc<dyn Fn(Duration, Box<dyn FnOnce()>)>;

/// What the tools ask of the plugin around them.
pub struct Callbacks {
    /// Tells the other plugins that this plugin's panel opened, so they close theirs.
    pub menu_opened: Rc<dyn Fn()>,
    /// What the renderer draws.
    pub caps: Rc<dyn Fn() -> Caps>,
    /// Runs a closure on the plugin's thread later.
    pub after: After,
    /// Says a problem in the session's log (a warning), without waiting for it.
    pub log: Rc<dyn Fn(&str)>,
}

/// The window tools.
pub struct Tools {
    me: Weak<Tools>,
    handle: Handle,
    waker: Waker,
    desktop: Rc<dyn Desktop>,
    carriers: Carriers,
    dismissals: Dismissals,
    /// Tells the other plugins the window menu opened: they put their popups away.
    menu_opened: Rc<dyn Fn()>,
    caps: Rc<dyn Fn() -> Caps>,
    after: After,
    log: Rc<dyn Fn(&str)>,
    queue: RefCell<Queue>,
    dialog: RefCell<Option<Shown>>,
    labels: RefCell<Labels>,
    labels_up: RefCell<Option<LabelsUp>>,
    label_generation: RefCell<u64>,
    hint: RefCell<Option<PopupId>>,
    intro: RefCell<Option<PopupId>>,
    intro_paths: Option<Paths>,
    shortcuts: RefCell<Requests>,
    shortcut_dialog: RefCell<Option<PopupId>>,
    change: RefCell<ChangeState>,
    change_up: RefCell<Option<ChangeUp>>,
    change_sequence: Cell<u64>,
    /// The room the workspace change label keeps under it: the dock's edge and its padding (`dockTopFromBottom + dockPadding`).
    dock_inset: Cell<f64>,
    settings: String,
}

impl Tools {
    /// The tools of a plugin, with what they ask of it in `callbacks`.
    pub fn new(
        handle: Handle,
        waker: Waker,
        desktop: Rc<dyn Desktop>,
        carriers: Carriers,
        dismissals: Dismissals,
        callbacks: Callbacks,
    ) -> Rc<Self> {
        let Callbacks {
            menu_opened,
            caps,
            after,
            log,
        } = callbacks;
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            handle,
            waker,
            desktop,
            carriers,
            dismissals,
            menu_opened,
            caps,
            after,
            log,
            queue: RefCell::new(Queue::new()),
            dialog: RefCell::new(None),
            labels: RefCell::new(Labels::new()),
            labels_up: RefCell::new(None),
            label_generation: RefCell::new(0),
            hint: RefCell::new(None),
            intro: RefCell::new(None),
            intro_paths: Paths::from_env(),
            shortcuts: RefCell::new(Requests::default()),
            shortcut_dialog: RefCell::new(None),
            change: RefCell::new(ChangeState::new()),
            change_up: RefCell::new(None),
            change_sequence: Cell::new(0),
            dock_inset: Cell::new(Edge::absent().card_inset()),
            settings: bingux_shell_host::install::program("BINGUX_SETTINGS_BIN", "bingux-settings"),
        })
    }

    /// The dock's edge changed (`bingux_shell_host::dock_edge`): the next workspace change label stands over it.
    pub fn follow_dock(&self, edge: &Edge) {
        self.dock_inset.set(edge.card_inset());
    }

    fn me(&self) -> Rc<Tools> {
        self.me
            .upgrade()
            .expect("the tools are alive while a callback of theirs runs")
    }

    /// What each card is told when it is gone, however it ended: [`Tools::card_gone`] on the tools, if they are still there.
    fn on_card_gone(&self) -> Rc<dyn Fn(PopupId)> {
        let me = self.me.clone();
        Rc::new(move |popup| {
            if let Some(tools) = me.upgrade() {
                tools.card_gone(popup);
            }
        })
    }

    /// A card is gone: closed by the tools, or its node taken out of the tree by the compositor. The tools let go of it, so a
    /// later request starts afresh. A person who did not answer is not recorded as having answered (the introduction stays unseen),
    /// and the not-responding dialog, which stays until it is answered, comes again if its window still has not.
    fn card_gone(&self, popup: PopupId) {
        if *self.hint.borrow() == Some(popup) {
            *self.hint.borrow_mut() = None;
        }
        if *self.intro.borrow() == Some(popup) {
            *self.intro.borrow_mut() = None;
        }
        if *self.shortcut_dialog.borrow() == Some(popup) {
            // The card went without an answer: that is a refusal.
            *self.shortcut_dialog.borrow_mut() = None;
            self.shortcuts.borrow_mut().deny(Instant::now());
        }
        if let Some(up) = self.labels_up.borrow_mut().as_mut() {
            up.popups.retain(|label| *label != popup);
        }
        let change_gone = self
            .change_up
            .borrow()
            .as_ref()
            .is_some_and(|up| up.popup == popup);
        if change_gone {
            *self.change_up.borrow_mut() = None;
        }
        let lost = self
            .dialog
            .borrow()
            .as_ref()
            .is_some_and(|shown| shown.popup == popup);
        if lost {
            *self.dialog.borrow_mut() = None;
            self.sync_dialog();
        }
    }

    /// The output holding the global point (`x`, `y`).
    fn output_holding(&self, x: f64, y: f64) -> Option<Rc<crate::carrier::Shared>> {
        self.carriers
            .borrow()
            .values()
            .find(|carrier| {
                let output = carrier.output();
                x >= output.x
                    && y >= output.y
                    && x < output.x + output.width
                    && y < output.y + output.height
            })
            .cloned()
    }

    /// The output holding the global point (`x`, `y`), else the first.
    fn output_at(&self, x: f64, y: f64) -> Option<Rc<crate::carrier::Shared>> {
        self.output_holding(x, y)
            .or_else(|| self.carriers.borrow().values().next().cloned())
    }

    // ---- the window menu ------------------------------------------------------------------------------------------------

    /// The compositor asked for the menu of `window` at the global point (`x`, `y`): a point off every output takes the first.
    pub fn open_menu(&self, window: u64, x: f64, y: f64) {
        let carrier = self
            .output_holding(x, y)
            .or_else(|| self.carriers.borrow().values().next().cloned());
        if let Some(carrier) = carrier {
            if let Err(why) = self.show_menu(window, x, y, &carrier) {
                crate::trace(&format!("window-menu: not opened: {why}"));
            }
        } else {
            crate::trace(&format!(
                "window-menu: the request for window {window} at ({x:.0}, {y:.0}) is dropped: no output carrier"
            ));
        }
    }

    /// Opens the menu of `window` at the global point (`x`, `y`) on `carrier`, or says why it cannot
    /// (`WindowMenu.openNativeRequest`).
    fn show_menu(
        &self,
        window: u64,
        x: f64,
        y: f64,
        carrier: &Rc<crate::carrier::Shared>,
    ) -> Result<(), &'static str> {
        let info = self
            .desktop
            .info(window)
            .ok_or("The requested window no longer exists")?;
        let rows = rows::rows(&info.facts, &info.outputs);
        let tools = self.me();
        let output = carrier.output();
        (self.menu_opened)();
        carrier.open(MenuRequest {
            at: ((x - output.x) as f32, (y - output.y) as f32),
            rows,
            choose: Rc::new(move |action| tools.chosen(window, action)),
        });
        Ok(())
    }

    /// `window-tools::menu PAYLOAD`: the window menu for a JSON request, as the compositor's own request is made
    /// (`WindowMenu.openNativeRequest`, `shell.qml:407`). The payload has `menu_type` (`wm`; `app` closes the menu and opens
    /// none), `window_id` (the compositor's id, as text), `x` and `y` (the global point) and, optionally, `menu_context`.
    /// Answers `{"ok":true}` or `{"ok":false,"error":TEXT}`.
    pub fn request_menu(&self, payload: &str) -> String {
        let fail = |error: &str| serde_json::json!({ "ok": false, "error": error }).to_string();
        let Ok(request) = serde_json::from_str::<serde_json::Value>(payload) else {
            return fail("The window-menu request is not JSON");
        };
        match request["menu_type"].as_str() {
            Some("app") => {
                // The compositor's own request for an application's menu: no window menu, and none stays open.
                self.close_menu();
                return serde_json::json!({ "ok": true }).to_string();
            }
            Some("wm") => {}
            _ => return fail("Invalid window-menu request"),
        }
        let window = request["window_id"]
            .as_str()
            .and_then(|id| id.parse::<u64>().ok());
        let (Some(window), Some(x), Some(y)) =
            (window, request["x"].as_f64(), request["y"].as_f64())
        else {
            return fail("Invalid window-menu request");
        };
        let Some(carrier) = self.output_holding(x, y) else {
            return fail("The requested window-menu screen is no longer available");
        };
        match self.show_menu(window, x, y, &carrier) {
            Ok(()) => serde_json::json!({ "ok": true }).to_string(),
            Err(error) => fail(error),
        }
    }

    /// Another plugin's panel opened: the window menu goes.
    pub fn close_menu(&self) {
        self.dismissals.ask();
    }

    fn chosen(&self, window: u64, action: Action) {
        let taken = self.desktop.act(window, action);
        if taken && matches!(action, Action::Move | Action::Resize) {
            self.show_hint(window, action == Action::Resize);
        }
    }

    /// `Alt+F7` or `Alt+F8`: starts the keyboard mode on `window`, with its hint.
    pub fn reposition(&self, window: u64, action: Action) {
        self.chosen(window, action);
    }

    // ---- the move and resize hint ----------------------------------------------------------------------------------------

    /// The keyboard mode of a move or a resize began for `window`: says what the keys do until it ends.
    pub fn show_hint(&self, window: u64, resize: bool) {
        self.hide_hint();
        let Some(info) = self.desktop.info(window) else {
            return;
        };
        let centre = info.outputs.get(info.facts.output.unwrap_or(0)).copied();
        let Some(carrier) = centre
            .and_then(|output| self.output_at(output.x + 1.0, output.y + 1.0))
            .or_else(|| self.carriers.borrow().values().next().cloned())
        else {
            return;
        };
        let (title, body) = if resize {
            (
                "Resize",
                "Arrow keys resize the window. Return keeps it, Escape puts it back.",
            )
        } else {
            (
                "Move",
                "Arrow keys move the window. Return keeps it, Escape puts it back.",
            )
        };
        let popup = cards::open(
            &self.handle,
            &(self.caps)(),
            &carrier.output(),
            Card {
                kind: Kind::Hint,
                place: Place::Corner(HINT_AT, HINT_AT),
                name: "bingux-move-hint",
            },
            self.on_card_gone(),
            move |size| {
                desk_dialog(title, body)
                    .on_size(move |measured: (f32, f32)| size(measured))
                    .into_element()
            },
        );
        *self.hint.borrow_mut() = Some(popup);
        self.waker.wake();
    }

    /// The keyboard mode ended.
    pub fn hide_hint(&self) {
        if let Some(popup) = self.hint.borrow_mut().take() {
            self.handle.close_popup(popup);
            self.waker.wake();
        }
    }

    // ---- not responding --------------------------------------------------------------------------------------------------

    /// A window's `unresponsive` changed.
    pub fn responsiveness(&self, window: u64, unresponsive: bool) {
        let info = self.desktop.info(window);
        let hung = Hung {
            id: window,
            title: info
                .as_ref()
                .map(|info| info.title.clone())
                .unwrap_or_default(),
            app_id: info.map(|info| info.app_id).unwrap_or_default(),
        };
        self.queue.borrow_mut().update(hung, unresponsive);
        self.sync_dialog();
    }

    /// A window is gone.
    pub fn closed(&self, window: u64) {
        self.queue.borrow_mut().remove(window);
        self.sync_dialog();
    }

    fn wait(&self) {
        self.queue.borrow_mut().wait();
        self.sync_dialog();
    }

    fn force_quit(&self, window: u64) {
        self.desktop.kill(window);
        self.closed(window);
    }

    /// Makes the dialog on screen the one the queue says: none, or one for the window that is next.
    fn sync_dialog(&self) {
        let wanted = self.queue.borrow().current().cloned();
        let shown = self.dialog.borrow().as_ref().map(|shown| shown.window);
        if shown == wanted.as_ref().map(|hung| hung.id) {
            return;
        }
        if let Some(old) = self.dialog.borrow_mut().take() {
            self.handle.close_popup(old.popup);
        }
        if let Some(hung) = wanted
            && let Some(carrier) = self.carriers.borrow().values().next().cloned()
        {
            let (tools, window) = (self.me(), hung.id);
            let heading = hung.heading();
            let popup = cards::open(
                &self.handle,
                &(self.caps)(),
                &carrier.output(),
                Card {
                    kind: Kind::Dialog,
                    place: Place::Middle,
                    name: "bingux-not-responding",
                },
                self.on_card_gone(),
                move |size| {
                    let (wait, quit, dismiss) =
                        (Rc::clone(&tools), Rc::clone(&tools), Rc::clone(&tools));
                    desk_dialog(heading.clone(), DIALOG_BODY)
                        .danger()
                        .secondary("Wait", move |()| wait.wait())
                        .primary("Force Quit", move |()| quit.force_quit(window))
                        .on_dismiss(move |()| dismiss.wait())
                        .on_size(move |measured: (f32, f32)| size(measured))
                        .into_element()
                },
            );
            *self.dialog.borrow_mut() = Some(Shown { popup, window });
        }
        self.waker.wake();
    }

    // ---- the display labels ----------------------------------------------------------------------------------------------

    /// The connectors of the outputs, in the order of the carriers.
    fn connectors(&self) -> Vec<String> {
        self.carriers
            .borrow()
            .values()
            .map(|carrier| carrier.output().connector)
            .collect()
    }

    /// An identify request: the answer is the JSON the QML's IPC gave.
    pub fn identify(&self, payload: &str) -> String {
        let Some(connectors) = identify::parse(payload) else {
            return identify::answer_invalid();
        };
        self.labels.borrow_mut().set(connectors);
        self.draw_labels();
        identify::answer_ok(&self.labels.borrow().labelled(&self.connectors()))
    }

    /// A hide request.
    pub fn identify_hide(&self) -> String {
        self.clear_labels();
        identify::answer_hidden()
    }

    fn draw_labels(&self) {
        self.take_labels_down();
        let generation = {
            let mut generation = self.label_generation.borrow_mut();
            *generation += 1;
            *generation
        };
        let outputs = self.connectors();
        let mut popups = Vec::new();
        let caps = (self.caps)();
        for carrier in self.carriers.borrow().values() {
            let output = carrier.output();
            let Some(number) = self.labels.borrow().number_for(&output.connector, &outputs) else {
                continue;
            };
            let name = output.connector.clone();
            popups.push(cards::open(
                &self.handle,
                &caps,
                &output,
                Card {
                    kind: Kind::Label,
                    place: Place::Middle,
                    name: "bingux-identify",
                },
                self.on_card_gone(),
                move |size| {
                    display_label(number, name.clone())
                        .accessible_name(format!("Display {number}: {name}"))
                        .on_size(move |measured: (f32, f32)| size(measured))
                        .into_element()
                },
            ));
        }
        *self.labels_up.borrow_mut() = Some(LabelsUp { popups });
        let tools = self.me();
        (self.after)(
            identify::HOLD,
            Box::new(move || {
                if tools.label_generation.borrow().eq(&generation) {
                    tools.clear_labels();
                }
            }),
        );
        self.waker.wake();
    }

    fn take_labels_down(&self) {
        if let Some(up) = self.labels_up.borrow_mut().take() {
            for popup in up.popups {
                self.handle.close_popup(popup);
            }
        }
    }

    fn clear_labels(&self) {
        *self.label_generation.borrow_mut() += 1;
        self.labels.borrow_mut().clear();
        self.take_labels_down();
        self.waker.wake();
    }

    /// The outputs changed: the labels go (`IdentifySurface.qml`: `onScreensChanged: hide()`).
    pub fn outputs_changed(&self) {
        if self.labels.borrow().shown() {
            self.clear_labels();
        }
    }

    // ---- the workspace change label --------------------------------------------------------------------------------------

    /// The connector of the output holding the global point (`x`, `y`), if there is one.
    fn connector_at(&self, x: f64, y: f64) -> Option<String> {
        self.carriers
            .borrow()
            .values()
            .map(|carrier| carrier.output())
            .find(|output| {
                x >= output.x
                    && y >= output.y
                    && x < output.x + output.width
                    && y < output.y + output.height
            })
            .map(|output| output.connector.clone())
    }

    /// A workspace was shown: the label names it. Changes are numbered as they arrive, so none is older than one before it.
    pub fn workspace_changed(&self, workspace: Workspace) {
        let sequence = self.change_sequence.get();
        self.change_sequence.set(sequence + 1);
        let focused = self
            .desktop
            .focused_centre()
            .and_then(|(x, y)| self.connector_at(x, y));
        let first = self
            .carriers
            .borrow()
            .values()
            .next()
            .map(|carrier| carrier.output().connector.clone());
        let shown = self
            .change
            .borrow_mut()
            .accept(
                workspace,
                Some(sequence),
                focused.as_deref(),
                first.as_deref(),
            )
            .cloned();
        let Some(shown) = shown else {
            return;
        };
        self.show_change(&shown.workspace, &shown.output);
        let tools = self.me();
        let generation = shown.generation;
        (self.after)(
            workspace::HOLD,
            Box::new(move || tools.change_expired(generation)),
        );
    }

    /// Puts the label's card on `connector`: the one that is up is told the new words if it is on that output, and goes otherwise.
    fn show_change(&self, workspace: &Workspace, connector: &str) {
        {
            let up = self.change_up.borrow();
            if let Some(up) = up.as_ref()
                && up.connector == connector
            {
                up.said.set(workspace.clone());
                self.waker.wake();
                return;
            }
        }
        self.take_change_down();
        let Some(carrier) = self
            .carriers
            .borrow()
            .values()
            .find(|carrier| carrier.output().connector == connector)
            .cloned()
        else {
            return;
        };
        let output = carrier.output().clone();
        let width = (output.width - f64::from(bingux_ui::desktop::CHANGE_MARGIN) * 2.0)
            .min(f64::from(bingux_ui::style::Dim::DeskOsd.px()))
            .max(0.0);
        let said = Shared::new(workspace.clone());
        let words = said.clone();
        let popup = cards::open(
            &self.handle,
            &(self.caps)(),
            &output,
            Card {
                kind: Kind::Change,
                place: Place::Bottom {
                    bottom: self.dock_inset.get() + CHANGE_ABOVE_DOCK,
                    width,
                },
                name: "bingux-workspace",
            },
            self.on_card_gone(),
            move |size| {
                let now = words.use_value();
                workspace_change_card(now.number, now.name)
                    .width(width as f32)
                    .on_size(move |measured: (f32, f32)| size(measured))
                    .into_element()
            },
        );
        *self.change_up.borrow_mut() = Some(ChangeUp {
            popup,
            connector: connector.to_owned(),
            said,
        });
        self.waker.wake();
    }

    /// The hold of change `generation` ran out.
    fn change_expired(&self, generation: u64) {
        if self.change.borrow_mut().expire(generation) {
            self.take_change_down();
            self.waker.wake();
        }
    }

    fn take_change_down(&self) {
        if let Some(up) = self.change_up.borrow_mut().take() {
            self.handle.close_popup(up.popup);
        }
    }

    // ---- the first-login introduction ------------------------------------------------------------------------------------

    /// The plugin started: shows the card when this is the first login.
    pub fn first_login(&self) {
        if let Some(paths) = &self.intro_paths
            && intro::decide(paths) == Decision::Show
        {
            self.show_intro();
        }
    }

    /// Shows the introduction, whether or not it has been seen.
    pub fn show_intro(&self) {
        if self.intro.borrow().is_some() {
            return;
        }
        let Some(carrier) = self.carriers.borrow().values().next().cloned() else {
            return;
        };
        let tools = self.me();
        let popup = cards::open(
            &self.handle,
            &(self.caps)(),
            &carrier.output(),
            Card {
                kind: Kind::Dialog,
                place: Place::Middle,
                name: "bingux-introduction",
            },
            self.on_card_gone(),
            move |size| {
                let (settings, dismiss, escape) =
                    (Rc::clone(&tools), Rc::clone(&tools), Rc::clone(&tools));
                desk_dialog(intro::TITLE, intro::BODY)
                    .width(intro::WIDTH)
                    .rows(intro::ENTRIES)
                    .secondary(intro::SETTINGS, move |()| settings.open_settings())
                    .primary(intro::DISMISS, move |()| dismiss.dismiss_intro())
                    .on_dismiss(move |()| escape.dismiss_intro())
                    .on_size(move |measured: (f32, f32)| size(measured))
                    .into_element()
            },
        );
        *self.intro.borrow_mut() = Some(popup);
        self.waker.wake();
    }

    /// "Open Settings": starts the Settings program, and finishes the introduction.
    fn open_settings(&self) {
        let started = Command::new(&self.settings)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        if let Err(error) = started {
            (self.log)(&format!(
                "window-tools: {} did not start: {error}",
                self.settings
            ));
        }
        self.dismiss_intro();
    }

    /// "Got it", Escape or "Open Settings": the card goes and is recorded as seen.
    pub fn dismiss_intro(&self) {
        let Some(popup) = self.intro.borrow_mut().take() else {
            return;
        };
        self.handle.close_popup(popup);
        self.waker.wake();
        if let Some(paths) = &self.intro_paths
            && let Err(error) = intro::complete(paths)
        {
            (self.log)(&format!(
                "window-tools: the introduction could not be recorded as seen: {error}"
            ));
        }
    }

    /// Whether the introduction is up.
    pub fn intro_open(&self) -> bool {
        self.intro.borrow().is_some()
    }

    // ---- the approval of global shortcuts --------------------------------------------------------------------------------

    /// `window-tools::shortcuts request ID JSON`: the dialog opens for the request, or the answer says why not.
    pub fn shortcuts_request(&self, id: &str, raw: &str) -> String {
        let answer = self.shortcuts.borrow_mut().begin(id, raw, Instant::now());
        self.sync_shortcut_dialog();
        answer.to_string()
    }

    /// `window-tools::shortcuts result ID`.
    pub fn shortcuts_result(&self, id: &str) -> String {
        self.shortcuts
            .borrow_mut()
            .result(id, Instant::now())
            .to_string()
    }

    /// `window-tools::shortcuts cancel ID`: the application that asked went away.
    pub fn shortcuts_cancel(&self, id: &str) -> String {
        let answer = self.shortcuts.borrow_mut().cancel(id, Instant::now());
        self.sync_shortcut_dialog();
        answer.to_string()
    }

    /// A row's switch moved: the request keeps the answer and the card shows it.
    fn set_shortcut_row(&self, index: usize, on: bool, shown: &Shared<Vec<bool>>) {
        let checked = {
            let mut requests = self.shortcuts.borrow_mut();
            requests.set_checked(index, on);
            requests.active().map(|request| request.checked.clone())
        };
        if let Some(checked) = checked {
            shown.set(checked);
        }
    }

    /// "Allow".
    fn allow_shortcuts(&self) {
        if self.shortcuts.borrow_mut().approve(Instant::now()) {
            self.sync_shortcut_dialog();
        }
    }

    /// "Deny" or Escape.
    fn deny_shortcuts(&self) {
        if self.shortcuts.borrow_mut().deny(Instant::now()) {
            self.sync_shortcut_dialog();
        }
    }

    /// Makes the dialog on screen the one the requests say: none, or one for the request that is pending.
    fn sync_shortcut_dialog(&self) {
        let pending = self.shortcuts.borrow().active().cloned();
        let Some(request) = pending else {
            if let Some(popup) = self.shortcut_dialog.borrow_mut().take() {
                self.handle.close_popup(popup);
                self.waker.wake();
            }
            return;
        };
        if self.shortcut_dialog.borrow().is_some() {
            return;
        }
        let Some(carrier) = self.carriers.borrow().values().next().cloned() else {
            // No output to show it on: the request is refused rather than left for ever.
            self.shortcuts.borrow_mut().deny(Instant::now());
            return;
        };
        let tools = self.me();
        // The rows' text, and which rows have keys: the card reads the switches from `checked`, which the model owns.
        let rows: Vec<(String, String, bool)> = request
            .shortcuts
            .iter()
            .map(|shortcut| {
                let has_keys = !shortcut.accelerator.is_empty();
                let detail = if has_keys {
                    shortcut.accelerator.clone()
                } else {
                    "No shortcut suggested".to_owned()
                };
                let text = if shortcut.description.is_empty() {
                    shortcut.id.clone()
                } else {
                    shortcut.description.clone()
                };
                (text, detail, has_keys)
            })
            .collect();
        let checked = Shared::new(request.checked.clone());
        let title = request.title();
        let popup = cards::open(
            &self.handle,
            &(self.caps)(),
            &carrier.output(),
            Card {
                kind: Kind::Dialog,
                place: Place::Middle,
                name: "bingux-shortcuts",
            },
            self.on_card_gone(),
            {
                let checked = checked.clone();
                move |size| {
                    let on = checked.use_value();
                    let (allow, deny, escape) =
                        (Rc::clone(&tools), Rc::clone(&tools), Rc::clone(&tools));
                    let approvable = rows
                        .iter()
                        .zip(&on)
                        .any(|((_, _, has_keys), on)| *on && *has_keys);
                    desk_dialog(title.clone(), SHORTCUTS_BODY)
                        .width(460.0)
                        .switch_rows(rows.iter().enumerate().map(
                            |(index, (text, detail, has_keys))| {
                                let (toggle, checked) = (Rc::clone(&tools), checked.clone());
                                desk_dialog_switch_row(
                                    text.clone(),
                                    detail.clone(),
                                    on.get(index).copied().unwrap_or(false),
                                    move |now: bool| toggle.set_shortcut_row(index, now, &checked),
                                )
                                .enabled(*has_keys)
                            },
                        ))
                        .secondary("Deny", move |()| deny.deny_shortcuts())
                        .primary("Allow", move |()| allow.allow_shortcuts())
                        .primary_enabled(approvable)
                        .on_dismiss(move |()| escape.deny_shortcuts())
                        .on_size(move |measured: (f32, f32)| size(measured))
                        .into_element()
                }
            },
        );
        *self.shortcut_dialog.borrow_mut() = Some(popup);
        self.waker.wake();
    }
}
