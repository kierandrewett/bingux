//! The plugin's working part: the greeter's model, the connection to greetd, the programs, and what the tree shows. The content of
//! the card calls [`Core::pump`] in each turn: messages from the tree and what the worker threads queued go to the greeter, its
//! effects go out, and the tree gets a new view when anything changed.

use std::collections::VecDeque;
use std::rc::Rc;
use std::time::Duration;

use bingux_shell_host::LateWaker;
use bingux_ui::desktop::KioskMetrics;
use bingux_ui::embed::Shared;

use crate::auth::Effect;
use crate::commands::{Commands, Done};
use crate::greeter::{Greeter, Msg};
use crate::link::Link;
use crate::ui::{Backdrop, Bus, View};

/// How long the screen waits between the credentials being taken and the session starting: `Theme.sessionExitMotion`.
pub const EXIT_MOTION: Duration = Duration::from_millis(360);

pub struct Core {
    greeter: Greeter,
    link: Link,
    commands: Commands,
    pub bus: Bus,
    pub view: Shared<View>,
    pub backdrop: Shared<Backdrop>,
    serial: u64,
    metrics: KioskMetrics,
    flat: bool,
    reduced: bool,
    /// Ends the greeter's own session once greetd took the person's.
    end: Box<dyn FnMut(&Bus)>,
}

impl Core {
    /// A core over `link` and `commands`, drawn at `metrics`. `end` runs when greetd has accepted the session to start; it gets the bus so that a refusal that comes later can be sent back as
    /// [`Msg::HandoverFailed`].
    pub fn new(
        link: Link,
        commands: Commands,
        metrics: KioskMetrics,
        end: impl FnMut(&Bus) + 'static,
    ) -> Self {
        let greeter = Greeter::new(link.configured());
        let view = Shared::new(View {
            serial: 0,
            greeter: Rc::new(greeter.clone()),
            metrics,
            flat: false,
        });
        let backdrop = Shared::new(Backdrop {
            picture: None,
            pre_blurred: false,
            flat: false,
        });
        Self {
            greeter,
            link,
            commands,
            bus: Bus::default(),
            view,
            backdrop,
            serial: 0,
            metrics,
            flat: false,
            reduced: false,
            end: Box::new(end),
        }
    }

    /// Reads the accounts, the sessions and the remembered choice.
    pub fn start(&mut self) {
        self.commands.load();
    }

    /// The tree's messages ask the shell for a turn through `waker` from now on.
    pub fn wake_on_messages(&mut self, waker: LateWaker) {
        self.bus = Bus::waking(waker);
    }

    pub fn greeter(&self) -> &Greeter {
        &self.greeter
    }

    pub fn metrics(&self) -> KioskMetrics {
        self.metrics
    }

    /// The card's size or the renderer changed. `reduced` is whether motion is reduced.
    pub fn set_look(&mut self, metrics: KioskMetrics, flat: bool, reduced: bool) {
        self.reduced = reduced;
        let metrics = metrics.with_footer(self.greeter.footer_shown());
        if metrics != self.metrics || flat != self.flat {
            self.metrics = metrics;
            self.flat = flat;
            self.publish();
        }
    }

    fn run(&mut self, effects: Vec<Effect>, inbox: &mut VecDeque<Msg>) {
        for effect in effects {
            match effect {
                Effect::Send(request) => self.link.send(request),
                Effect::Biometrics(user) => self.commands.biometrics(user),
                Effect::Remember { user, session } => self.commands.remember(user, session),
                // Reduced motion (a flat renderer is one) plays no exit: nothing waits for a motion that does not play.
                Effect::ExitTimer if self.reduced => inbox.push_back(Msg::Done(Done::Exited)),
                Effect::ExitTimer => self.commands.exit_after(EXIT_MOTION),
                Effect::EndSession => (self.end)(&self.bus),
                Effect::Warn(text) => self.commands.say(&text),
            }
        }
    }

    fn publish(&mut self) {
        self.metrics = self.metrics.with_footer(self.greeter.footer_shown());
        self.serial += 1;
        self.view.set(View {
            serial: self.serial,
            greeter: Rc::new(self.greeter.clone()),
            metrics: self.metrics,
            flat: self.flat,
        });
        let wallpaper = self.greeter.wallpaper();
        self.backdrop.set(Backdrop {
            picture: wallpaper.as_ref().map(|wallpaper| wallpaper.path.clone()),
            pre_blurred: wallpaper.is_some_and(|wallpaper| wallpaper.pre_blurred),
            flat: self.flat,
        });
    }

    /// Takes everything that waits: the tree's messages, greetd's replies and the programs' answers. Answers whether any of it
    /// changed what the card shows.
    pub fn pump(&mut self) -> bool {
        let mut inbox: VecDeque<Msg> = VecDeque::new();
        inbox.extend(self.bus.take());
        inbox.extend(self.link.take().into_iter().map(Msg::Link));
        inbox.extend(self.commands.take().into_iter().map(Msg::Done));
        let changed = !inbox.is_empty();
        while let Some(message) = inbox.pop_front() {
            let effects = self.greeter.update(message);
            self.run(effects, &mut inbox);
        }
        if changed {
            self.publish();
        }
        changed
    }
}
