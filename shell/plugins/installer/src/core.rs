//! The plugin's working part: the wizard, the daemon's connection, the programs, and what the tree shows. The card's content calls
//! [`Core::pump`] in each turn: messages from the tree and what the worker threads queued go to the wizard, its effects go out,
//! and the tree gets a new view when anything changed.

use std::rc::Rc;

use bingux_shell_host::LateWaker;
use bingux_ui::desktop::KioskMetrics;
use bingux_ui::embed::Shared;

use crate::client::Client;
use crate::exec::{Commands, Done};
use crate::ui::{Bus, View};
use crate::wizard::{Effect, Wizard};

pub struct Core {
    wizard: Wizard,
    client: Client,
    commands: Commands,
    pub bus: Bus,
    pub view: Shared<View>,
    serial: u64,
    metrics: KioskMetrics,
    flat: bool,
}

impl Core {
    pub fn new(client: Client, commands: Commands, metrics: KioskMetrics) -> Self {
        let wizard = Wizard::new();
        let view = Shared::new(View {
            serial: 0,
            wizard: Rc::new(wizard.clone()),
            metrics,
            flat: false,
        });
        Self {
            wizard,
            client,
            commands,
            bus: Bus::default(),
            view,
            serial: 0,
            metrics,
            flat: false,
        }
    }

    /// The first probe, as the QML sends it when it starts, and the time zone list read ahead.
    pub fn start(&mut self) {
        // The time zone list is parsed once, on first use: do it here, off the plugin thread, so the page's first draw finds it.
        let _ = std::thread::Builder::new()
            .name("installer-zones".to_owned())
            .spawn(|| {
                let _ = crate::timezones::zones();
            });
        let effects = self.wizard.start();
        self.run(effects);
        self.publish();
    }

    /// The tree's messages ask the shell for a turn through `waker` from now on.
    pub fn wake_on_messages(&mut self, waker: LateWaker) {
        self.bus = Bus::waking(waker);
    }

    pub fn wizard(&self) -> &Wizard {
        &self.wizard
    }

    pub fn metrics(&self) -> KioskMetrics {
        self.metrics
    }

    /// The card's size or the renderer changed.
    pub fn set_look(&mut self, metrics: KioskMetrics, flat: bool) {
        if metrics != self.metrics || flat != self.flat {
            self.metrics = metrics;
            self.flat = flat;
            self.publish();
        }
    }

    fn run(&mut self, effects: Vec<Effect>) {
        for effect in effects {
            match effect {
                Effect::Probe => self.client.probe(),
                Effect::Install(plan) => self.client.install(plan),
                Effect::Cancel => self.client.cancel(),
                Effect::Start(program) => self.commands.start(program),
                Effect::Scan => self.commands.scan(),
                Effect::Join { ssid, password } => self.commands.join(ssid, password),
                Effect::SaveLog { text } => self.commands.save_log(text),
            }
        }
    }

    fn publish(&mut self) {
        self.serial += 1;
        self.view.set(View {
            serial: self.serial,
            wizard: Rc::new(self.wizard.clone()),
            metrics: self.metrics,
            flat: self.flat,
        });
    }

    /// Takes everything that waits: the tree's messages, the daemon's events and the programs' answers. Answers whether any of it
    /// changed what the card shows.
    pub fn pump(&mut self) -> bool {
        let mut changed = false;
        for message in self.bus.take() {
            let effects = self.wizard.update(message);
            self.run(effects);
            changed = true;
        }
        for event in self.client.take() {
            let effects = self.wizard.on_event(event);
            self.run(effects);
            changed = true;
        }
        for done in self.commands.take() {
            let effects = match done {
                Done::Scanned(scanned) => {
                    self.wizard.on_scanned(scanned);
                    Vec::new()
                }
                Done::Joined { ok, error } => self.wizard.on_joined(ok, error),
                Done::Saved { path, error } => {
                    self.wizard.on_saved(path, error);
                    Vec::new()
                }
                Done::Started { program, error } => {
                    self.wizard.on_started(program, error);
                    Vec::new()
                }
            };
            self.run(effects);
            changed = true;
        }
        if changed {
            self.publish();
        }
        changed
    }
}
