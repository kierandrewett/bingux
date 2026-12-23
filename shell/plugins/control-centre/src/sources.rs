//! The data from Gnoblin's services: the sound devices, the media players and the battery.
//!
//! Each source reads its service whole and writes what it found to the model; a change in the service reads it again, so what
//! the card shows never differs from the service. A listener that must follow a default device (the output moves when a headset
//! is plugged in) is bound again when the default changes.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use gnoblin::Gnoblin;
use gnoblin::services::Listener;
use gnoblin::services::audio::{Audio, AudioDevice, AudioDirection};
use gnoblin::services::media::{Media, MediaPlayer, PlaybackState};
use gnoblin::services::power::{BatteryState, Power};
use gnoblin::services::prelude::*;

use crate::model::{Battery, Device, Hub, Level, Player};

/// The services the actions write to.
#[derive(Clone, Default)]
pub struct Services {
    pub audio: Option<Audio>,
    pub media: Option<Media>,
}

impl Services {
    /// The default device of one direction.
    pub fn default_device(&self, input: bool) -> Option<AudioDevice> {
        let audio = self.audio.as_ref()?;
        if input {
            audio.default_input().ok().flatten()
        } else {
            audio.default_output().ok().flatten()
        }
    }

    /// The device with `id`.
    pub fn device(&self, id: u64) -> Option<AudioDevice> {
        self.audio
            .as_ref()?
            .devices()
            .ok()?
            .into_iter()
            .find(|device| device.id().ok() == Some(id))
    }

    /// The player with `id` (its bus name).
    pub fn player(&self, id: &str) -> Option<MediaPlayer> {
        self.media
            .as_ref()?
            .players()
            .ok()?
            .into_iter()
            .find(|player| player.bus_name().as_deref().ok() == Some(id))
    }
}

fn level_of(device: Option<&AudioDevice>) -> Level {
    device.map_or_else(Level::default, |device| Level {
        ready: true,
        muted: device.muted().unwrap_or(false),
        volume: device.volume().unwrap_or(0.0).max(0.0),
    })
}

fn title_of(device: &AudioDevice) -> String {
    let description = device.description().unwrap_or_default();
    if description.is_empty() {
        device.name().unwrap_or_default()
    } else {
        description
    }
}

fn read_audio(audio: &Audio, hub: &Hub) {
    let output = audio.default_output().ok().flatten();
    let input = audio.default_input().ok().flatten();
    let output_id = output.as_ref().and_then(|device| device.id().ok());
    let input_id = input.as_ref().and_then(|device| device.id().ok());
    let mut outputs = Vec::new();
    let mut inputs = Vec::new();
    for device in audio.devices().unwrap_or_default() {
        let Ok(id) = device.id() else { continue };
        let listed = |default: Option<u64>| Device {
            id,
            title: title_of(&device),
            default: default == Some(id),
        };
        match device.direction() {
            Ok(AudioDirection::Output) => outputs.push(listed(output_id)),
            Ok(AudioDirection::Input) => inputs.push(listed(input_id)),
            Err(_) => {}
        }
    }
    let (out_level, in_level) = (level_of(output.as_ref()), level_of(input.as_ref()));
    hub.data(|data| {
        data.output = out_level;
        data.input = in_level;
        data.outputs = outputs;
        data.inputs = inputs;
    });
}

fn bind_audio(audio: &Audio, hub: &Hub, bound: &Rc<RefCell<Vec<Listener>>>) {
    bound.borrow_mut().clear();
    read_audio(audio, hub);
    let refresh = {
        let (audio, hub) = (audio.clone(), hub.clone());
        move || read_audio(&audio, &hub)
    };
    for device in [
        audio.default_output().ok().flatten(),
        audio.default_input().ok().flatten(),
    ]
    .into_iter()
    .flatten()
    {
        let (one, two) = (refresh.clone(), refresh.clone());
        if let Ok(listener) = device.on_volume_changed(move |_, _| one()) {
            bound.borrow_mut().push(listener);
        }
        if let Ok(listener) = device.on_muted_changed(move |_, _| two()) {
            bound.borrow_mut().push(listener);
        }
    }
}

/// The file an `art_url` names, when it is a local one.
pub fn art_path(url: &str) -> Option<PathBuf> {
    url.strip_prefix("file://").map(PathBuf::from)
}

fn player_of(player: &MediaPlayer) -> Player {
    let artists = player.artist().unwrap_or_default();
    Player {
        id: player.bus_name().unwrap_or_default(),
        identity: player.identity().unwrap_or_default(),
        title: player.title().unwrap_or_default(),
        artist: artists.join(", "),
        art: art_path(&player.art_url().unwrap_or_default()),
        playing: player.playback().ok() == Some(PlaybackState::Playing),
        position: player.position().unwrap_or(0.0),
        length: player.length().ok().flatten(),
        can_play: player.can_play().unwrap_or(false) || player.can_pause().unwrap_or(false),
        can_previous: player.can_go_previous().unwrap_or(false),
        can_next: player.can_go_next().unwrap_or(false),
        can_seek: player.can_seek().unwrap_or(false),
    }
}

/// Reads the media players again.
pub fn read_media(media: &Media, hub: &Hub) {
    let players: Vec<Player> = media
        .players()
        .unwrap_or_default()
        .iter()
        .map(player_of)
        .collect();
    hub.data(|data| data.players = players);
}

fn read_power(power: &Power, hub: &Hub) {
    let battery = if power.available().unwrap_or(false) && power.has_battery().unwrap_or(false) {
        let state = power.state().unwrap_or(BatteryState::Unknown);
        Battery {
            present: true,
            percentage: power.percentage().unwrap_or(0.0),
            charging: state == BatteryState::Charging,
            full: state == BatteryState::FullyCharged,
        }
    } else {
        Battery::default()
    };
    hub.data(|data| data.battery = battery);
}

/// What the sources keep alive.
pub struct Sources {
    pub services: Services,
    _bound: Rc<RefCell<Vec<Listener>>>,
}

/// Starts every source. A service that is missing leaves its part of the card empty.
///
/// # Errors
///
/// The compositor's object model cannot be reached.
pub fn start(g: &Gnoblin, hub: &Hub) -> gnoblin::Result<Sources> {
    let objects = g.objects()?.services()?;
    let bound = Rc::new(RefCell::new(Vec::new()));
    let mut services = Services::default();
    if let Ok(power) = Power::get(&objects) {
        read_power(&power, hub);
        let (again, hub) = (power.clone(), hub.clone());
        power.on_changed(move |_| read_power(&again, &hub))?.keep();
    }
    if let Ok(audio) = Audio::get(&objects) {
        bind_audio(&audio, hub, &bound);
        let (rebind, rebind_hub, rebind_bound) = (audio.clone(), hub.clone(), Rc::clone(&bound));
        audio
            .on_default_changed(move |_, _| bind_audio(&rebind, &rebind_hub, &rebind_bound))?
            .keep();
        let (again, again_hub) = (audio.clone(), hub.clone());
        audio
            .on_devices_changed(move |_, _| read_audio(&again, &again_hub))?
            .keep();
        services.audio = Some(audio);
    }
    if let Ok(media) = Media::get(&objects) {
        read_media(&media, hub);
        let (again, again_hub) = (media.clone(), hub.clone());
        media
            .on_players_changed(move |_, _| read_media(&again, &again_hub))?
            .keep();
        let (again, again_hub) = (media.clone(), hub.clone());
        media
            .on_active_changed(move |_, _| read_media(&again, &again_hub))?
            .keep();
        services.media = Some(media);
    }
    Ok(Sources {
        services,
        _bound: bound,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_local_picture_is_a_file() {
        assert_eq!(
            art_path("file:///tmp/a.png"),
            Some(PathBuf::from("/tmp/a.png"))
        );
        assert_eq!(art_path("https://example.com/a.png"), None);
    }
}
