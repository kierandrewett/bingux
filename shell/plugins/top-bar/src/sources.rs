//! The bar's data from Gnoblin's services: the battery, the sound output and the microphone, the privacy indicator, the workspaces
//! and the keyboard layouts.
//!
//! Each source reads its service once, writes what it found to the model and listens for changes. A listener that must follow
//! a default device (the sound output moves when a headset is plugged in) is bound again when the default changes.

use std::cell::RefCell;
use std::rc::Rc;

use bingux_shell_host::Say;
use bingux_ui::embed::view::WritableUtils;
use gnoblin::Gnoblin;
use gnoblin::services::Listener;
use gnoblin::services::audio::{Audio, AudioDevice, AudioDirection};
use gnoblin::services::power::{BatteryState, Power};
use gnoblin::services::prelude::*;
use gnoblin::services::privacy::Privacy;

use crate::model::{
    Battery, CaptureApp, Charge, Extra, Hub, Indicators, Keyboard, Privacy as PrivacyState, Sound,
    WorkspaceRow,
};
use crate::xkb::{self, Registry};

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

/// Reads the workspaces into the model (`WorkspaceState.qml`) and follows the list, and each workspace's showing and hiding.
fn follow_workspaces(g: &Gnoblin, hub: &Hub) -> gnoblin::Result<()> {
    use gnoblin::stdlib::prelude::*;
    let workspaces = g.workspaces()?;
    let refresh = {
        let (workspaces, hub) = (workspaces.clone(), hub.clone());
        move || {
            let rows: Vec<WorkspaceRow> = workspaces
                .list()
                .unwrap_or_default()
                .iter()
                .filter_map(|workspace| {
                    Some(WorkspaceRow {
                        id: workspace.id().ok()?,
                        number: u32::try_from(workspace.index().ok()?).ok()? + 1,
                        name: workspace.name().unwrap_or_default(),
                        active: workspace.active().unwrap_or(false),
                    })
                })
                .collect();
            let mut state = hub.model.workspaces;
            if rows != *state.peek() {
                state.set(rows);
                hub.wake();
            }
        }
    };
    refresh();
    let watch = {
        let refresh = refresh.clone();
        move |workspace: &gnoblin::stdlib::Workspace| -> gnoblin::Result<()> {
            let (shown, hidden) = (refresh.clone(), refresh.clone());
            workspace.on_shown(move |_, _| shown())?.keep();
            workspace.on_hidden(move |_| hidden())?.keep();
            Ok(())
        }
    };
    for workspace in workspaces.list()? {
        watch(&workspace)?;
    }
    let host = g.host();
    let (added, listed) = (refresh.clone(), refresh);
    workspaces
        .on_added(move |_, workspace| {
            if let Err(error) = watch(&workspace) {
                host.say(
                    gnoblin::LogLevel::Warn,
                    &format!("top-bar: a new workspace cannot be followed: {error}"),
                );
            }
            added();
        })?
        .keep();
    workspaces.on_list_changed(move |_, _| listed())?.keep();
    Ok(())
}

/// Reads the seat's layouts and the one in use into the model. A seat that tells its list has a selector, drawn `--` while the
/// list is empty and there is nothing to choose (`desktopStateAvailable`, `InputSourceSelector.qml:26-31`); a seat that cannot be
/// read leaves it undrawn. A selection under way and the failure of the last one stay, and the row Super+Space reached stays
/// on its layout (`reconcileSelection`, `InputSourceSelector.qml:46-70`).
fn read_keyboard(host: &gnoblin::Host, hub: &Hub, registry: &Registry) {
    let Ok(seat) = host.seat() else {
        return;
    };
    let Ok(items) = seat.input_sources() else {
        return;
    };
    let (sources, current) =
        xkb::layouts(&items, seat.active_input_source().unwrap_or(0), registry);
    let before = hub.model.keyboard.peek().clone();
    let selected = before
        .selected
        .and_then(|row| before.sources.get(row))
        .and_then(|old| {
            sources
                .iter()
                .position(|source| source.kind == old.kind && source.id == old.id)
        });
    hub.set_keyboard(Keyboard {
        available: true,
        sources,
        current,
        selected,
        ..before
    });
}

/// Follows the main seat's `input_sources` and `active_input_source` (Gnoblin PR 878): the active one moves when a layout is chosen
/// anywhere, and when focus goes to a window that remembers another.
fn follow_keyboard(g: &Gnoblin, hub: &Hub) -> gnoblin::Result<()> {
    let host = g.host().clone();
    let registry = Rc::new(Registry::open());
    let refresh = {
        let (host, hub) = (host.clone(), hub.clone());
        move || read_keyboard(&host, &hub, &registry)
    };
    refresh();
    for property in ["input_sources", "active_input_source"] {
        let again = refresh.clone();
        host.on_class_property_changed("seat", property, move |_, _, _| again())?;
    }
    Ok(())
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
    if let Err(error) = follow_workspaces(g, hub) {
        g.host().say(
            gnoblin::LogLevel::Warn,
            &format!("top-bar: the workspaces cannot be followed: {error}"),
        );
    }
    if let Err(error) = follow_keyboard(g, hub) {
        g.host().say(
            gnoblin::LogLevel::Warn,
            &format!("top-bar: the keyboard layouts cannot be followed: {error}"),
        );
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
