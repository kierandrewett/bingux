//! The bar's data from Gnoblin's services: the battery, the sound output and the microphone, and the privacy indicator.
//!
//! Each source reads its service once, writes what it found to the model and listens for changes. A listener that must follow
//! a default device (the sound output moves when a headset is plugged in) is bound again when the default changes.

use std::cell::RefCell;
use std::rc::Rc;

use bingux_ui::embed::view::WritableUtils;
use gnoblin::Gnoblin;
use gnoblin::services::Listener;
use gnoblin::services::audio::{Audio, AudioDevice, AudioDirection};
use gnoblin::services::power::{BatteryState, Power};
use gnoblin::services::prelude::*;
use gnoblin::services::privacy::Privacy;

use crate::model::{
    Battery, CaptureApp, Charge, Extra, Hub, Indicators, Privacy as PrivacyState, Sound,
};

/// What the sources keep alive: dropping it ends nothing (a listener lives for the generation), it only owns the bindings that
/// follow a default device.
pub struct Sources {
    _bound: Rc<RefCell<Vec<Listener>>>,
}

/// Changes the indicators in place and repaints only if something differs.
fn indicators(hub: &Hub, change: impl FnOnce(&mut Indicators)) {
    let mut state = hub.model.indicators;
    let mut next = state.peek().clone();
    change(&mut next);
    if next != *state.peek() {
        state.set(next);
        hub.wake();
    }
}

/// What the battery looks like now.
fn battery_of(power: &Power) -> Battery {
    if !power.available().unwrap_or(false) || !power.has_battery().unwrap_or(false) {
        return Battery::default();
    }
    let charge = match power.state().unwrap_or(BatteryState::Unknown) {
        BatteryState::Charging => Charge::Charging,
        BatteryState::Discharging => Charge::Discharging,
        BatteryState::FullyCharged => Charge::Full,
        _ => Charge::Other,
    };
    Battery {
        present: true,
        percentage: power.percentage().unwrap_or(0.0),
        charge,
    }
}

/// The sound output's volume and mute.
fn sound_of(device: Option<&AudioDevice>) -> Sound {
    let Some(device) = device else {
        return Sound::default();
    };
    Sound {
        available: true,
        muted: device.muted().unwrap_or(false),
        volume: device.volume().unwrap_or(0.0).clamp(0.0, 1.0),
    }
}

/// The microphone muted indicator (`microphoneMuted`).
fn microphone_of(device: Option<&AudioDevice>) -> Extra {
    let muted = device.is_some_and(|device| device.muted().unwrap_or(false));
    Extra {
        icon: "audio-input-microphone-muted-symbolic".to_owned(),
        active: muted,
        label: "Microphone muted".to_owned(),
    }
}

/// Reads the sound and the microphone and binds the listeners that follow the two default devices.
fn bind_audio(audio: &Audio, hub: &Hub, bound: &Rc<RefCell<Vec<Listener>>>) {
    bound.borrow_mut().clear();
    let output = audio.default_output().ok().flatten();
    let input = audio.default_input().ok().flatten();
    let refresh = {
        let (audio, hub) = (audio.clone(), hub.clone());
        move || {
            let output = audio.default_output().ok().flatten();
            let input = audio.default_input().ok().flatten();
            indicators(&hub, |state| {
                state.sound = sound_of(output.as_ref());
                state.microphone = microphone_of(input.as_ref());
            });
        }
    };
    refresh();
    for device in [output, input].into_iter().flatten() {
        let (one, two) = (refresh.clone(), refresh.clone());
        if let Ok(listener) = device.on_volume_changed(move |_, _| one()) {
            bound.borrow_mut().push(listener);
        }
        if let Ok(listener) = device.on_muted_changed(move |_, _| two()) {
            bound.borrow_mut().push(listener);
        }
    }
}

/// The applications recording from a microphone.
fn microphone_apps(audio: &Audio) -> Vec<CaptureApp> {
    audio
        .streams()
        .unwrap_or_default()
        .into_iter()
        .filter(|stream| stream.direction().ok() == Some(AudioDirection::Input))
        .map(|stream| CaptureApp {
            name: stream.app_name().unwrap_or_default(),
            icon: stream.icon_name().unwrap_or_default(),
            detail: String::new(),
        })
        .collect()
}

/// Starts every source. A service that is missing leaves its part of the bar empty.
///
/// # Errors
///
/// The compositor's object model cannot be reached.
pub fn start(g: &Gnoblin, hub: &Hub) -> gnoblin::Result<Sources> {
    let services = g.objects()?.services()?;
    let bound = Rc::new(RefCell::new(Vec::new()));

    if let Ok(power) = Power::get(&services) {
        let refresh = {
            let (power, hub) = (power.clone(), hub.clone());
            move || {
                let battery = battery_of(&power);
                indicators(&hub, |state| state.battery = battery);
            }
        };
        refresh();
        let again = refresh.clone();
        power.on_changed(move |_| again())?.keep();
    }

    if let Ok(audio) = Audio::get(&services) {
        bind_audio(&audio, hub, &bound);
        let (rebind_audio, rebind_hub, rebind_bound) =
            (audio.clone(), hub.clone(), Rc::clone(&bound));
        audio
            .on_default_changed(move |_, _| bind_audio(&rebind_audio, &rebind_hub, &rebind_bound))?
            .keep();
        let privacy_refresh = refresh_privacy(&services, &audio, hub);
        let again = privacy_refresh.clone();
        audio.on_streams_changed(move |_, _| again())?.keep();
        if let Ok(privacy) = Privacy::get(&services) {
            privacy.on_changed(move |_| privacy_refresh())?.keep();
        }
    }
    Ok(Sources { _bound: bound })
}

/// Makes the function that reads the privacy indicator and the capturing applications into the model.
fn refresh_privacy(
    services: &gnoblin::services::Objects,
    audio: &Audio,
    hub: &Hub,
) -> impl Fn() + Clone + 'static {
    let privacy = Privacy::get(services).ok();
    let (audio, hub) = (audio.clone(), hub.clone());
    move || {
        let mut state = hub.model.privacy;
        let next = PrivacyState {
            available: privacy
                .as_ref()
                .is_some_and(|p| p.available().unwrap_or(false)),
            microphone: privacy
                .as_ref()
                .is_some_and(|p| p.microphone_in_use().unwrap_or(false)),
            camera: privacy
                .as_ref()
                .is_some_and(|p| p.camera_in_use().unwrap_or(false)),
            microphone_apps: microphone_apps(&audio),
        };
        if next != *state.peek() {
            state.set(next);
            hub.wake();
        }
    }
}

/// Writes what the system worker read into the model.
pub fn apply(hub: &Hub, update: crate::system::Update) {
    use crate::system::{self, Update};
    indicators(hub, |state| match update {
        Update::Network(link) => state.link = link,
        Update::Bluetooth(count) => state.bluetooth = count,
        Update::Vpn(rows) => {
            state.vpn = if rows.is_empty() {
                Extra::default()
            } else {
                system::vpn_extra(&rows)
            }
        }
        Update::DoNotDisturb(on) => state.dnd = system::dnd_extra(on),
        Update::NightLight(night) => state.night_light = system::night_light_extra(night),
        Update::Power(profile) => state.power = system::power_extra(profile.as_deref()),
    });
}

/// What the plugin keeps between metrics records.
#[derive(Default)]
pub struct MetricsIngest {
    last_sampled: Option<i64>,
}

impl MetricsIngest {
    /// Writes a message of the metrics worker into the model (`Metrics.qml`: `ingest`, `armFreshnessTimeout`).
    pub fn apply(&mut self, hub: &Hub, message: crate::metrics::Message, now_ms: i64) {
        use crate::metrics::{self, Message};
        let mut state = hub.model.metrics;
        let mut next = state.peek().clone();
        match message {
            Message::Down => next.available = false,
            Message::Record(record) => {
                let fresh = record.sampled_at.is_none() || record.sampled_at != self.last_sampled;
                if fresh {
                    self.last_sampled = record.sampled_at;
                    let point = metrics::point_of(&record.sample, now_ms);
                    next.history = metrics::append(&next.history, point);
                    next.sample = Some(record.sample.clone());
                }
                next.available = true;
                next.chart_time = now_ms;
                if record.hardware.is_some() {
                    next.hardware = record.hardware.clone();
                }
                if let Some((sources, current)) = record.input.clone() {
                    let mut keyboard = hub.model.keyboard;
                    let mut kb = keyboard.peek().clone();
                    kb.available = true;
                    kb.sources = sources;
                    kb.current = current;
                    if kb != *keyboard.peek() {
                        keyboard.set(kb);
                    }
                }
            }
        }
        if next != *state.peek() {
            state.set(next);
        }
        hub.wake();
    }

    /// The two second tick that moves the chart's end (`SystemMetrics.qml`).
    pub fn tick(&self, hub: &Hub, now_ms: i64) {
        let mut state = hub.model.metrics;
        let mut next = state.peek().clone();
        if next.sample.is_some() {
            next.chart_time = now_ms;
            state.set(next);
            hub.wake();
        }
    }
}
