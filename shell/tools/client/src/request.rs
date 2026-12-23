//! What the capture plugin asks of the worker: the QML worker's `capture` record (`capture_backend.py:settings`), checked whole.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// A screenshot or a recording.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Screenshot,
    Recording,
}

/// What is captured.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Target {
    Region,
    Window,
    Screen,
}

/// The picture's file format.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Png,
    Jpeg,
}

impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
        }
    }

    pub fn mime(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
        }
    }
}

/// How hard a picture or a video is compressed.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Quality {
    Compact,
    Balanced,
    High,
}

impl Quality {
    /// The JPEG quality.
    pub fn jpeg(self) -> u8 {
        match self {
            Self::Compact => 75,
            Self::Balanced => 90,
            Self::High => 98,
        }
    }

    /// The video bitrate of 1080p at 30 frames a second, in kbit/s.
    pub fn base_bitrate(self) -> u32 {
        match self {
            Self::Compact => 2500,
            Self::Balanced => 6000,
            Self::High => 12000,
        }
    }
}

/// What sound goes into a recording.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Audio {
    None,
    System,
    Microphone,
    Both,
}

/// Which H.264 encoders may be used.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Encoder {
    Auto,
    Cpu,
}

/// An output of the layout, in logical pixels.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Screen {
    pub name: String,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// A rectangle in the layout, in logical pixels.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// The frozen pictures taken when the selector opened.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Frozen {
    /// The token the pictures were taken under, as the plugin holds it.
    pub token: String,
    /// The pictures of each output, by its name.
    pub images: std::collections::BTreeMap<String, FrozenImages>,
}

/// The picture of one output without and with the pointer.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct FrozenImages {
    pub plain: PathBuf,
    pub cursor: PathBuf,
}

fn default_fps() -> u32 {
    30
}

fn default_max_height() -> u32 {
    1080
}

fn default_quality() -> Quality {
    Quality::Balanced
}

fn default_format() -> Format {
    Format::Png
}

fn default_audio() -> Audio {
    Audio::None
}

fn default_encoder() -> Encoder {
    Encoder::Auto
}

/// A capture the plugin asked for.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub kind: Kind,
    pub target: Target,
    /// The output the capture is on.
    #[serde(default)]
    pub screen: String,
    /// Every output, so a region in the layout can be found in a picture of one.
    #[serde(default)]
    pub screens: Vec<Screen>,
    #[serde(default)]
    pub region: Option<Rect>,
    /// The window, for the window target: the identifier it has on `ext_foreign_toplevel_list_v1` (`gnoblin-` and sixteen hex digits).
    #[serde(default)]
    pub window: Option<String>,
    #[serde(default)]
    pub frozen: Option<Frozen>,
    #[serde(default)]
    pub cursor: bool,
    #[serde(default)]
    pub copy: bool,
    #[serde(default)]
    pub delay: u32,
    #[serde(default = "default_fps")]
    pub fps: u32,
    #[serde(default = "default_max_height", rename = "maxHeight")]
    pub max_height: u32,
    #[serde(default = "default_quality")]
    pub quality: Quality,
    #[serde(default = "default_audio")]
    pub audio: Audio,
    #[serde(default = "default_format")]
    pub format: Format,
    #[serde(default)]
    pub directory: String,
    #[serde(default = "default_encoder")]
    pub encoder: Encoder,
    /// A request that wants a PNG in the temporary folder, with no notification and no clipboard.
    #[serde(default)]
    pub portal: bool,
    /// The program that owns the clipboard for an image.
    #[serde(default)]
    pub clipboard: Option<PathBuf>,
}

impl Request {
    /// Reads and checks a request.
    pub fn parse(text: &str) -> Result<Self, String> {
        let request: Self = serde_json::from_str(text)
            .map_err(|error| format!("Invalid capture request: {error}"))?;
        request.check()?;
        Ok(request)
    }

    fn check(&self) -> Result<(), String> {
        if ![15, 30, 60].contains(&self.fps) {
            return Err("Invalid fps".to_owned());
        }
        if ![0, 720, 1080, 1440, 2160].contains(&self.max_height) {
            return Err("Invalid maxHeight".to_owned());
        }
        if ![0, 1, 2, 3, 5, 10].contains(&self.delay) {
            return Err("Invalid delay".to_owned());
        }
        if self.portal && (self.kind != Kind::Screenshot || self.target == Target::Window) {
            return Err(
                "Portal requests support screenshots of a region or screen only".to_owned(),
            );
        }
        if self.target == Target::Region {
            let region = self
                .region
                .ok_or_else(|| "Select a region at least 2 × 2 pixels".to_owned())?;
            if !(2.0..=16384.0).contains(&region.width) || !(2.0..=16384.0).contains(&region.height)
            {
                return Err("Select a region at least 2 × 2 pixels".to_owned());
            }
        }
        if self.target == Target::Window && self.window.as_deref().is_none_or(str::is_empty) {
            return Err("Select a window first".to_owned());
        }
        Ok(())
    }

    /// The output the capture is on, from the list of outputs.
    pub fn screen(&self) -> Result<&Screen, String> {
        self.screens
            .iter()
            .find(|screen| screen.name == self.screen)
            .or_else(|| {
                if self.screen.is_empty() {
                    self.screens.first()
                } else {
                    None
                }
            })
            .ok_or_else(|| format!("The output {:?} is gone", self.screen))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn region_request() -> String {
        r#"{"kind":"screenshot","target":"region","screen":"A","screens":[{"name":"A","x":0,"y":0,"width":1920,"height":1080}],
            "region":{"x":10,"y":20,"width":300,"height":200}}"#
            .to_owned()
    }

    #[test]
    fn a_region_request_takes_the_defaults_of_the_qml_worker() {
        let request = Request::parse(&region_request()).unwrap();
        assert_eq!(request.format, Format::Png);
        assert_eq!(request.quality, Quality::Balanced);
        assert_eq!(
            (request.fps, request.max_height, request.delay),
            (30, 1080, 0)
        );
        assert!(!request.copy && !request.cursor && !request.portal);
        assert_eq!(request.screen().unwrap().name, "A");
    }

    #[test]
    fn a_region_smaller_than_two_pixels_is_refused() {
        let text = region_request().replace("\"width\":300", "\"width\":1");
        assert_eq!(
            Request::parse(&text).unwrap_err(),
            "Select a region at least 2 × 2 pixels"
        );
    }

    #[test]
    fn a_value_the_settings_page_does_not_offer_is_refused() {
        let text = region_request().replace("\"kind\"", "\"fps\":24,\"kind\"");
        assert_eq!(Request::parse(&text).unwrap_err(), "Invalid fps");
        let text = region_request().replace("\"kind\"", "\"delay\":4,\"kind\"");
        assert_eq!(Request::parse(&text).unwrap_err(), "Invalid delay");
    }

    #[test]
    fn a_window_capture_needs_a_window_and_a_portal_request_does_not_take_one() {
        let text = r#"{"kind":"screenshot","target":"window"}"#;
        assert_eq!(Request::parse(text).unwrap_err(), "Select a window first");
        let text = r#"{"kind":"screenshot","target":"window","window":""}"#;
        assert_eq!(
            Request::parse(text).unwrap_err(),
            "Select a window first",
            "a window with no identifier is no window"
        );
        let text = r#"{"kind":"screenshot","target":"window","window":"gnoblin-0000000000000004","portal":true}"#;
        assert!(
            Request::parse(text)
                .unwrap_err()
                .starts_with("Portal requests")
        );
    }

    #[test]
    fn an_unknown_key_is_refused() {
        let text = region_request().replace("\"kind\"", "\"surprise\":1,\"kind\"");
        assert!(Request::parse(&text).is_err());
    }
}
