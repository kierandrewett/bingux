//! What each panel shows: the six bodies, made the first time their panel is shown and kept after.

use std::cell::RefCell;
use std::rc::Rc;

use bingux_shell_host::LateWaker;
use bingux_shell_host::Say;
use bingux_ui::embed::Shared;
use bingux_ui::embed::view::{Element, IntoElement};
use gnoblin::Gnoblin;

use crate::face::{Face, SharedActions};
use crate::ini::Ini;
use crate::media::{Media, MediaPane};
use crate::notes::{self, NotesPane};
use crate::panel::Panel;
use crate::panes::{CalendarPane, MonitorPane, Panes};
use crate::store::Store;
use crate::tasks::{Tasks, TasksPane};
use crate::terminal::TerminalPane;
use crate::ui::Bodies;

/// The bodies, and what the panels that need a worker start when they are first shown.
pub struct PaneBodies {
    g: Gnoblin,
    wake: LateWaker,
    tasks: Shared<Tasks>,
    note: Rc<str>,
    save_note: Rc<dyn Fn(String)>,
    panes: Rc<Panes>,
    media: RefCell<Option<Rc<Media>>>,
}

impl PaneBodies {
    pub fn new(g: &Gnoblin, wake: LateWaker, store: Rc<Store>, tasks: Shared<Tasks>) -> Self {
        let base = Ini::load(&notes::file());
        let note: Rc<str> = Rc::from(notes::load(&base));
        let writer = Rc::clone(&store);
        let save_note: Rc<dyn Fn(String)> = Rc::new(move |text| {
            let mut ini = base.clone();
            ini.set("note", text);
            writer.write(notes::file(), ini);
        });
        Self {
            panes: Panes::new(g.host(), &wake, store),
            g: g.clone(),
            wake,
            tasks,
            note,
            save_note,
            media: RefCell::new(None),
        }
    }

    /// Reads the media players, now and every second after.
    fn start_media(&self) {
        let mut slot = self.media.borrow_mut();
        if slot.is_some() {
            return;
        }
        let media = Media::start(&self.g, self.wake.clone());
        let again = Rc::downgrade(&media);
        if let Err(error) = self.g.host().every(crate::media::POLL_MS, move |_| {
            if let Some(media) = again.upgrade() {
                media.refresh();
            }
        }) {
            self.g.host().say(
                gnoblin::LogLevel::Warn,
                &format!("sidebar: the media timer could not be armed: {error}"),
            );
        }
        *slot = Some(media);
    }
}

impl Bodies for PaneBodies {
    fn body(&self, panel: Panel, actions: &SharedActions, face: &Face) -> Option<Element> {
        let shown = face.content == Some(panel);
        Some(match panel {
            Panel::Terminal => TerminalPane {
                stamp: face.focus_stamp,
                shown,
            }
            .into_element(),
            Panel::Notes => NotesPane {
                text: Rc::clone(&self.note),
                save: Rc::clone(&self.save_note),
                stamp: face.focus_stamp,
                shown,
            }
            .into_element(),
            Panel::Monitor => MonitorPane {
                ctx: self.panes.ctx().clone(),
            }
            .into_element(),
            Panel::Calendar => CalendarPane {
                ctx: self.panes.ctx().clone(),
            }
            .into_element(),
            Panel::Media => MediaPane {
                media: self.media.borrow().clone()?,
            }
            .into_element(),
            Panel::Tasks => TasksPane {
                tasks: self.tasks.clone(),
                actions: Rc::clone(actions),
            }
            .into_element(),
        })
    }

    fn loaded(&self, panel: Panel) {
        match panel {
            Panel::Monitor | Panel::Calendar => self.panes.ensure(),
            Panel::Media => self.start_media(),
            Panel::Terminal | Panel::Notes | Panel::Tasks => {}
        }
    }

    fn drain(&self) {
        self.panes.drain();
    }

    fn attached(&self, place: bingux_shell_panes::tooltip::Place, parts: Rc<crate::core::Parts>) {
        self.panes.attached(place, parts);
    }

    fn rows_gone(&self) {
        self.panes.rows_gone();
    }
}
