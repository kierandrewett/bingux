//! What a person does with the tabs of a window, put on screen: open, select,
//! close, duplicate, reopen, reorder, tear off, and the keys and menu items
//! that say the same.
//!
//! [`Tabs`] is the handle every handler of a window takes: the window's
//! [`TabSet`] and what closing the last tab needs. It is `Copy`, so each
//! closure gets its own. The rules (where a new tab opens, who is selected
//! after a close) are the set's and are tested there; this file only decides
//! what the *window* does about them: closing the last tab closes the window,
//! and asks first when the application says closing would lose something.
//!
//! Files is the first user (`apps/files`); an editor with a tab per document is
//! the second. It brings its own [`TabContent`](super::TabContent) and reuses
//! everything here.

use freya::prelude::*;

use super::set::{Closed, Tab, TabContent, TabSet};
#[cfg(feature = "winit")]
use super::tearoff;
#[cfg(feature = "winit")]
use super::windows;
use super::windows::TabWindow;
#[cfg(feature = "winit")]
use crate::controls::Detach;
use crate::controls::{TabItem, TabStrip, tab_strip};
use crate::shell::{CANCEL_ID, DialogIcon, Overlays, ResponseKind, dialog};
use crate::window::{Window, WindowLike};

/// Why closing the window now would lose something: an application's answer
/// to [`Tabs::guard`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloseWarning {
    /// The dialog's question, such as "Close Files?".
    pub title: String,
    /// What would be lost.
    pub message: String,
}

/// The tabs of a window. Every field is `Copy`, so every handler takes its
/// own.
pub struct Tabs<P: TabContent> {
    set: State<TabSet<P>>,
    window: Window,
    overlays: Overlays,
    guard: fn() -> Option<CloseWarning>,
    /// A tab whose content this says has unsaved work is not closed: its id
    /// goes to the list, for the application to ask about.
    tab_guard: Option<(fn(&P) -> bool, State<Vec<u64>>)>,
}

impl<P: TabContent> Clone for Tabs<P> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<P: TabContent> Copy for Tabs<P> {}

fn nothing_to_lose() -> Option<CloseWarning> {
    None
}

/// Takes a key the tab set answers: stops it bubbling and cancels the
/// window's command router, which would otherwise answer the same key again
/// (Ctrl+T opened two tabs). A key the set does not answer is left alone.
fn take_key(event: &Event<KeyboardEventData>) {
    event.stop_propagation();
    event.prevent_default();
}

impl<P: TabContent> Tabs<P> {
    /// The tabs of `set` in `window`, which the dialogs of `overlays` ask
    /// through.
    pub fn new(set: State<TabSet<P>>, window: Window, overlays: Overlays) -> Self {
        Self {
            set,
            window,
            overlays,
            guard: nothing_to_lose,
            tab_guard: None,
        }
    }

    /// Ask `guard` before the window closes: a warning it returns is put to
    /// the person, with *Keep open* as the default answer.
    pub fn guard(mut self, guard: fn() -> Option<CloseWarning>) -> Self {
        self.guard = guard;
        self
    }

    /// Ask before a tab with unsaved work closes. When `unsaved` says a tab
    /// has some, closing it (its close button, a middle click, Ctrl+W, Close
    /// other tabs) adds its id to `asks` instead. The application shows its
    /// question for the ids there ("Save changes to “Notes”?"), removes them,
    /// and closes the tabs it may with [`Tabs::close_now`]. A text editor
    /// uses it; Files does not, as a folder has nothing to save.
    pub fn guard_tabs(mut self, unsaved: fn(&P) -> bool, asks: State<Vec<u64>>) -> Self {
        self.tab_guard = Some((unsaved, asks));
        self
    }

    /// Whether closing tab `id` must ask first; if so, its id is added to
    /// the guard's list.
    fn held_back(self, id: u64) -> bool {
        let Some((unsaved, mut asks)) = self.tab_guard else {
            return false;
        };
        let held = self.set.peek().content(id).is_some_and(unsaved);
        if held && !asks.peek().contains(&id) {
            asks.write().push(id);
        }
        held
    }

    /// The tabs.
    pub fn set(self) -> State<TabSet<P>> {
        self.set
    }

    /// Open `content` in a new tab beside the one on show and go to it.
    /// Returns the new tab's id.
    pub fn open(mut self, content: P) -> u64 {
        self.set.write().open(content)
    }

    pub fn select(mut self, id: u64) {
        let known = {
            let set = self.set.peek();
            set.active() != id && set.ids().contains(&id)
        };
        if known {
            self.set.write().select(id);
        }
    }

    /// Close a tab. The tab that takes the selection is the neighbour to its
    /// right, else the one to its left; the last tab closes the window. A tab
    /// the guard of [`Tabs::guard_tabs`] holds back is asked about instead.
    pub fn close(self, id: u64) {
        if self.held_back(id) {
            return;
        }
        self.close_now(id);
    }

    /// Close a tab without asking the guard: after the person answered.
    pub fn close_now(mut self, id: u64) {
        let closed = {
            let set = self.set.peek();
            set.ids().contains(&id).then_some(set.len() == 1)
        };
        match closed {
            Some(true) => self.close_window(),
            Some(false) => {
                if self.set.write().close(id) == Closed::Window {
                    self.close_window();
                }
            }
            None => {}
        }
    }

    /// Close the tab on show.
    pub fn close_active(self) {
        let active = self.set.peek().active();
        self.close(active);
    }

    /// Close the window, after asking if the application's guard says closing
    /// would lose something.
    pub fn close_window(self) {
        let window = self.window;
        match (self.guard)() {
            Some(warning) => self.overlays.show_dialog(
                dialog(warning.title, warning.message)
                    .cancel(crate::tr!("ui-window-keep-open"))
                    .default_action(CANCEL_ID)
                    .icon(DialogIcon::Warning)
                    .response(
                        crate::tr!("ui-window-close"),
                        ResponseKind::Destructive,
                        move |_: ()| window.close(),
                    ),
            ),
            None => window.close(),
        }
    }

    /// Close the tabs of a menu's *Close other tabs* or *Close tabs to the
    /// right*.
    pub fn close_many(mut self, ids: &[u64]) {
        let free: Vec<u64> = ids
            .iter()
            .copied()
            .filter(|id| !self.held_back(*id))
            .collect();
        self.set.write().close_many(&free);
    }

    /// Open a copy of a tab beside it.
    pub fn duplicate(mut self, id: u64) {
        self.set.write().duplicate(id);
    }

    /// Bring back the tab closed last.
    pub fn reopen(mut self) {
        if self.set.peek().can_reopen() {
            self.set.write().reopen();
        }
    }

    /// Go `by` tabs along, wrapping at either end.
    pub fn step(mut self, by: isize) {
        self.set.write().step(by);
    }

    /// Go to the tab at `index` from the start, or the last for `usize::MAX`.
    pub fn nth(mut self, index: usize) {
        self.set.write().nth(index);
    }

    /// A tab was dragged (or moved by its menu) to place `to` in the list.
    pub fn reorder(mut self, id: u64, to: usize) {
        self.set.write().reorder(id, to);
    }

    /// Change what tab `id` shows, when `differs` says it is not what it
    /// should be already: a tab that went to another folder, a document that
    /// was renamed. An unchanged tab is not written, so it does not redraw.
    pub fn update_if(
        mut self,
        id: u64,
        differs: impl FnOnce(&P) -> bool,
        edit: impl FnOnce(&mut P),
    ) {
        let changed = self.set.peek().content(id).is_some_and(differs);
        if changed {
            self.set.write().update(id, edit);
        }
    }

    /// A tab was torn off the strip (see [`super::tearoff`]). Let go beyond
    /// the strip, it opens a window of its own and this window keeps the
    /// rest. Still held, this window is what follows the pointer, so it keeps
    /// only that tab and the others go to a window of their own.
    #[cfg(feature = "winit")]
    pub fn tear(mut self, detach: Detach) {
        let Some(entry) = windows::find(crate::host::window_id()) else {
            return;
        };
        let size = entry.size.get();
        if detach.released {
            let moved = self.set.write().detach(detach.id);
            if let Some(moved) = moved {
                windows::open(vec![moved], 0, size);
            }
            return;
        }
        let others = self.set.write().detach_others(detach.id);
        if let Some((others, on_show)) = others {
            windows::open(others, on_show, size);
        }
        tearoff::begin(&entry, detach.pointer, detach.press);
    }

    /// Open a window of its own for one tab showing `content`, as big as
    /// this window: Files' New window (Ctrl+N), an editor's new window. The
    /// window is one of the application's windows like any other, so its tab
    /// can be dragged back onto this one.
    #[cfg(feature = "winit")]
    pub fn open_window(self, content: P) {
        let size =
            windows::find(crate::host::window_id()).map_or((0.0, 0.0), |entry| entry.size.get());
        windows::open(vec![super::set::Moved { content }], 0, size);
    }

    /// The tab strip of the window, wired to every action above. `items`
    /// are the tabs as the strip draws them, `window` is what
    /// [`use_tab_window`](super::use_tab_window) returned and `new_tab` opens a
    /// tab from the strip's New tab button. The caller may add what is its own
    /// (`on_hover` and `drop_target` for something dragged onto a tab).
    pub fn strip(
        self,
        items: Vec<TabItem>,
        window: &TabWindow,
        new_tab: impl Into<EventHandler<()>>,
    ) -> TabStrip {
        let (current, can_reopen) = {
            let set = self.set.read();
            (set.active(), set.can_reopen())
        };
        let strip = tab_strip(items, current).on_select(move |id: u64| self.select(id));
        // A tab torn off the strip opens a window of its own: only where there are windows.
        #[cfg(feature = "winit")]
        let strip = strip.on_detach(move |detach: Detach| self.tear(detach));
        strip
            .probe(window.probe())
            .insertion(window.insertion())
            .on_close(move |id: u64| self.close(id))
            .on_close_many(move |ids: Vec<u64>| self.close_many(&ids))
            .on_duplicate(move |id: u64| self.duplicate(id))
            .on_reopen(can_reopen, move |_: ()| self.reopen())
            .on_new(new_tab)
            .on_reorder(move |(id, to): (u64, usize)| self.reorder(id, to))
    }

    /// The window's tab keys. `new_tab` opens a tab for Ctrl+T.
    ///
    /// | Key | Does |
    /// | --- | ---- |
    /// | Ctrl+T | a new tab |
    /// | Ctrl+Shift+T | reopen the tab closed last |
    /// | Ctrl+W | close the tab |
    /// | Ctrl+Tab, Ctrl+Shift+Tab, Ctrl+Page Down, Ctrl+Page Up | the next or previous tab |
    /// | Alt+1 to Alt+9 | the tab at that place (9 is the last) |
    ///
    /// The handler takes the key it uses (see [`take_key`]) and leaves the
    /// rest to the view and the window's commands.
    pub fn shortcuts(
        self,
        new_tab: impl Into<EventHandler<()>>,
    ) -> impl Fn(Event<KeyboardEventData>) {
        let new_tab = new_tab.into();
        move |event: Event<KeyboardEventData>| {
            let ctrl = event.modifiers.contains(Modifiers::CONTROL);
            let alt = event.modifiers.contains(Modifiers::ALT);
            let shift = event.modifiers.contains(Modifiers::SHIFT);
            match &event.key {
                Key::Character(text)
                    if ctrl && !alt && !shift && text.eq_ignore_ascii_case("t") =>
                {
                    take_key(&event);
                    new_tab.call(());
                }
                Key::Character(text) if ctrl && !alt && shift && text.eq_ignore_ascii_case("t") => {
                    take_key(&event);
                    self.reopen();
                }
                Key::Character(text)
                    if ctrl && !alt && !shift && text.eq_ignore_ascii_case("w") =>
                {
                    take_key(&event);
                    self.close_active();
                }
                Key::Named(NamedKey::Tab) if ctrl && !alt => {
                    take_key(&event);
                    self.step(if shift { -1 } else { 1 });
                }
                Key::Named(NamedKey::PageDown) if ctrl && !alt => {
                    take_key(&event);
                    self.step(1);
                }
                Key::Named(NamedKey::PageUp) if ctrl && !alt => {
                    take_key(&event);
                    self.step(-1);
                }
                Key::Character(text) if alt && !ctrl && !shift => {
                    if let Some(digit) = text.chars().next().and_then(|c| c.to_digit(10))
                        && digit >= 1
                    {
                        take_key(&event);
                        self.nth(if digit == 9 {
                            usize::MAX
                        } else {
                            digit as usize - 1
                        });
                    }
                }
                _ => {}
            }
        }
    }

    /// The tab commands of the window: New tab, Close tab and Reopen closed
    /// tab (disabled when there is none) in the File menu, Next and Previous
    /// tab in the Window menu, and Alt+1 to 9 in the shortcuts sheet. Give
    /// them to [`use_window_commands`](crate::commands::use_window_commands)
    /// with the application's own; the main menu, the palette and the
    /// shortcuts sheet then list them. [`Tabs::shortcuts`] still answers the
    /// keys first, where the tab strip's window has the focus.
    pub fn commands(self, new_tab: impl Into<EventHandler<()>>) -> Vec<crate::commands::Command> {
        use crate::commands::{Command, CommandGroup};
        let new_tab = new_tab.into();
        let can_reopen = self.set.read().can_reopen();
        vec![
            Command::new("tabs.new", crate::tr!("ui-tab-cmd-new"), move |_| {
                new_tab.call(())
            })
            .shortcut("Ctrl+T")
            .group(CommandGroup::File)
            .section("tabs"),
            Command::new("tabs.close", crate::tr!("ui-tab-close"), move |_| {
                self.close_active()
            })
            .shortcut("Ctrl+W")
            .group(CommandGroup::File)
            .section("tabs"),
            Command::new("tabs.reopen", crate::tr!("ui-tab-reopen"), move |_| {
                self.reopen()
            })
            .shortcut("Ctrl+Shift+T")
            .enabled(can_reopen)
            .group(CommandGroup::File)
            .section("tabs"),
            Command::new("tabs.next", crate::tr!("ui-tab-cmd-next"), move |_| {
                self.step(1)
            })
            .shortcut("Ctrl+Tab")
            .shortcut("Ctrl+Page Down")
            .group(CommandGroup::Window)
            .section("tabs"),
            Command::new(
                "tabs.previous",
                crate::tr!("ui-tab-cmd-previous"),
                move |_| self.step(-1),
            )
            .shortcut("Ctrl+Shift+Tab")
            .shortcut("Ctrl+Page Up")
            .group(CommandGroup::Window)
            .section("tabs"),
            Command::key_hint(
                "tabs.go-to",
                crate::tr!("ui-tab-cmd-go-to"),
                crate::tr!("ui-tab-cmd-go-to.keys"),
            )
            .group(CommandGroup::Window)
            .section("tabs"),
        ]
    }
}

/// The tab strip's items for `tabs`: one per tab, with the title the host
/// made for it (`titles`, in the same order) and the icon `icon` says.
pub fn tab_items<P: TabContent>(
    tabs: &[Tab<P>],
    titles: Vec<String>,
    icon: impl Fn(&P) -> crate::icons::Icon,
) -> Vec<TabItem> {
    tabs.iter()
        .zip(titles)
        .map(|(tab, title)| TabItem::new(tab.id, title).icon(icon(&tab.content)))
        .collect()
}
