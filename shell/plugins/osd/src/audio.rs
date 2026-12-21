//! Volume and microphone feedback: what `bingux-statusd` sent the QML OSD for the default output and input.
//!
//! The rule, unchanged: a card is made when the default device kept its name and its level moved by more than
//! [`LEVEL_EPSILON`] or its mute flag flipped, whichever program made the change (a key binding, the Sound settings
//! page, an application). A different default device shows nothing, because a different device has a different level. A
//! default input that is the monitor of an output is not a microphone, and the audio service leaves monitors out.
//!
//! [`Watcher`] is that rule over [`Sample`]s, with no service in it. [`crate::service`] feeds it from Gnoblin's audio
//! service.

use bingux_ui::desktop::OsdReading;

/// A step below one raw unit in a hundred is rounding, not a user change.
pub const LEVEL_EPSILON: f64 = 0.004;

/// Which way a device goes: sound to speakers, or from a microphone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    /// A sink: the default output.
    Output,
    /// A source: the default input.
    Input,
}

/// What a default device reads at one moment.
#[derive(Clone, Debug, PartialEq)]
pub struct Sample {
    /// The device's name, which says whether it is the same device as before.
    pub name: String,
    /// The name to show ("Speakers").
    pub description: String,
    /// 1 is full volume; above 1 amplifies. The highest channel.
    pub volume: f64,
    /// Whether the device is muted.
    pub muted: bool,
}

/// The icon of a default output at `volume`.
pub fn output_icon(volume: f64, muted: bool) -> &'static str {
    if muted || volume <= 0.0 {
        "audio-volume-muted-symbolic"
    } else if volume > 1.0 {
        "audio-volume-overamplified-symbolic"
    } else if volume < 1.0 / 3.0 {
        "audio-volume-low-symbolic"
    } else if volume < 2.0 / 3.0 {
        "audio-volume-medium-symbolic"
    } else {
        "audio-volume-high-symbolic"
    }
}

/// The icon of a default input at `volume`.
pub fn input_icon(volume: f64, muted: bool) -> &'static str {
    if muted || volume <= 0.0 {
        "microphone-sensitivity-muted-symbolic"
    } else if volume < 1.0 / 3.0 {
        "microphone-sensitivity-low-symbolic"
    } else if volume < 2.0 / 3.0 {
        "microphone-sensitivity-medium-symbolic"
    } else {
        "microphone-sensitivity-high-symbolic"
    }
}

/// The card for `sample` of a device that goes `direction`: its description for the label, an empty bar when muted, and a
/// maximum of 1 (an amplified level fills the track and reads above 100%).
pub fn reading(direction: Direction, sample: &Sample) -> OsdReading {
    let icon = match direction {
        Direction::Output => output_icon(sample.volume, sample.muted),
        Direction::Input => input_icon(sample.volume, sample.muted),
    };
    OsdReading::new(
        icon,
        sample.description.clone(),
        if sample.muted { 0.0 } else { sample.volume },
        1.0,
    )
}

/// Follows the default output and input and says when a card is due.
#[derive(Debug, Default)]
pub struct Watcher {
    output: Option<Sample>,
    input: Option<Sample>,
}

impl Watcher {
    /// A watcher that has seen nothing: the first sample of a device is its baseline.
    pub fn new() -> Self {
        Self::default()
    }

    /// Takes a new sample of the default device of `direction` (`None`: there is none now) and returns the card to show, if
    /// the same device moved.
    pub fn observe(&mut self, direction: Direction, now: Option<Sample>) -> Option<OsdReading> {
        let slot = match direction {
            Direction::Output => &mut self.output,
            Direction::Input => &mut self.input,
        };
        let due = match (slot.as_ref(), now.as_ref()) {
            (Some(before), Some(after))
                if before.name == after.name
                    && (before.muted != after.muted
                        || (before.volume - after.volume).abs() > LEVEL_EPSILON) =>
            {
                Some(reading(direction, after))
            }
            _ => None,
        };
        *slot = now;
        due
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(name: &str, volume: f64, muted: bool) -> Sample {
        Sample {
            name: name.to_owned(),
            description: "Speakers".to_owned(),
            volume,
            muted,
        }
    }

    #[test]
    fn the_first_sample_is_a_baseline() {
        let mut watcher = Watcher::new();
        assert_eq!(
            watcher.observe(Direction::Output, Some(sample("a", 0.5, false))),
            None
        );
    }

    #[test]
    fn a_level_step_shows_a_card_and_rounding_does_not() {
        let mut watcher = Watcher::new();
        watcher.observe(Direction::Output, Some(sample("a", 0.5, false)));
        assert_eq!(
            watcher.observe(Direction::Output, Some(sample("a", 0.503, false))),
            None
        );
        let shown = watcher
            .observe(Direction::Output, Some(sample("a", 0.55, false)))
            .expect("a step of five points is a change");
        assert_eq!(shown.icon, "audio-volume-medium-symbolic");
        assert_eq!(shown.label, "Speakers");
        assert_eq!(shown.level, 0.55);
        assert_eq!(shown.max_level, 1.0);
    }

    #[test]
    fn a_mute_toggle_shows_a_card_with_an_empty_bar() {
        let mut watcher = Watcher::new();
        watcher.observe(Direction::Output, Some(sample("a", 0.63, false)));
        let shown = watcher
            .observe(Direction::Output, Some(sample("a", 0.63, true)))
            .expect("muting is a change");
        assert_eq!(shown.icon, "audio-volume-muted-symbolic");
        assert_eq!(shown.level, 0.0);
        let back = watcher
            .observe(Direction::Output, Some(sample("a", 0.63, false)))
            .expect("so is unmuting");
        assert_eq!(back.icon, "audio-volume-medium-symbolic");
        assert_eq!(back.level, 0.63);
    }

    #[test]
    fn another_default_device_shows_nothing() {
        let mut watcher = Watcher::new();
        watcher.observe(Direction::Output, Some(sample("a", 0.5, false)));
        assert_eq!(
            watcher.observe(Direction::Output, Some(sample("b", 0.9, false))),
            None
        );
        // And the new device is the baseline of the next change.
        assert!(
            watcher
                .observe(Direction::Output, Some(sample("b", 0.8, false)))
                .is_some()
        );
        assert_eq!(watcher.observe(Direction::Output, None), None);
        assert_eq!(
            watcher.observe(Direction::Output, Some(sample("b", 0.3, false))),
            None
        );
    }

    #[test]
    fn the_output_icon_follows_the_thirds_and_the_boost() {
        assert_eq!(output_icon(0.0, false), "audio-volume-muted-symbolic");
        assert_eq!(output_icon(0.2, false), "audio-volume-low-symbolic");
        assert_eq!(output_icon(0.5, false), "audio-volume-medium-symbolic");
        assert_eq!(output_icon(0.9, false), "audio-volume-high-symbolic");
        assert_eq!(output_icon(1.0, false), "audio-volume-high-symbolic");
        assert_eq!(
            output_icon(1.2, false),
            "audio-volume-overamplified-symbolic"
        );
        assert_eq!(output_icon(0.9, true), "audio-volume-muted-symbolic");
    }

    #[test]
    fn the_input_icon_has_no_boost() {
        assert_eq!(
            input_icon(0.0, false),
            "microphone-sensitivity-muted-symbolic"
        );
        assert_eq!(
            input_icon(0.2, false),
            "microphone-sensitivity-low-symbolic"
        );
        assert_eq!(
            input_icon(0.5, false),
            "microphone-sensitivity-medium-symbolic"
        );
        assert_eq!(
            input_icon(1.4, false),
            "microphone-sensitivity-high-symbolic"
        );
        assert_eq!(
            input_icon(0.7, true),
            "microphone-sensitivity-muted-symbolic"
        );
    }

    #[test]
    fn the_input_and_the_output_are_followed_apart() {
        let mut watcher = Watcher::new();
        watcher.observe(Direction::Output, Some(sample("out", 0.5, false)));
        watcher.observe(Direction::Input, Some(sample("in", 0.5, false)));
        let shown = watcher
            .observe(Direction::Input, Some(sample("in", 0.7, false)))
            .expect("the microphone moved");
        assert_eq!(shown.icon, "microphone-sensitivity-high-symbolic");
        assert_eq!(
            watcher.observe(Direction::Output, Some(sample("out", 0.5, false))),
            None
        );
    }
}
