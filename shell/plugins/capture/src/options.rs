//! The capture preferences and their file: `CaptureTool.qml:78-95`, `CaptureOptions.js`.
//!
//! The thirteen settings of the QML's `Settings { category: "capture" }`, kept in
//! `$BINGUX_CAPTURE_SETTINGS_PATH` or `$XDG_CONFIG_HOME/bingux/capture.ini` (else `~/.config/bingux/capture.ini`), section `[capture]`,
//! in the INI form Qt wrote, so a file the QML tool wrote is read as it is. A value that is not one of the choices is the default.

use std::path::PathBuf;

use crate::region::{Extent, Region};

/// What a capture is of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A picture.
    Screenshot,
    /// A video.
    Recording,
}

/// What is captured.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// The selection.
    Region,
    /// A whole output.
    Screen,
    /// One window.
    Window,
}

/// How much a recording takes of the disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quality {
    /// Smallest.
    Compact,
    /// The default.
    Balanced,
    /// Largest.
    High,
}

/// The sound a recording carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Audio {
    /// None.
    None,
    /// What the apps play.
    System,
    /// The default input.
    Microphone,
    /// Both.
    Both,
}

/// A picture's file format.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// PNG.
    Png,
    /// JPEG.
    Jpeg,
}

/// Who encodes a recording.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoder {
    /// The hardware one if there is one.
    Auto,
    /// The processor.
    Cpu,
}

/// How the pixels are asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    /// The desktop's own.
    Auto,
    /// The desktop portal.
    Portal,
}

/// The settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Options {
    /// `kind`.
    pub kind: Kind,
    /// `target`.
    pub target: Target,
    /// `cursor`: the pointer is in the picture.
    pub cursor: bool,
    /// `copy`: a screenshot is also put on the clipboard.
    pub copy: bool,
    /// `delay`: seconds before the capture starts.
    pub delay: u32,
    /// `fps`.
    pub fps: u32,
    /// `maxHeight`: 0 for the output's own.
    pub max_height: u32,
    /// `quality`.
    pub quality: Quality,
    /// `audio`.
    pub audio: Audio,
    /// `format`.
    pub format: Format,
    /// `directory`: an absolute path, or empty for the default.
    pub directory: String,
    /// `encoder`.
    pub encoder: Encoder,
    /// `backend`.
    pub backend: Backend,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            kind: Kind::Screenshot,
            target: Target::Region,
            cursor: false,
            copy: true,
            delay: 0,
            fps: 30,
            max_height: 1080,
            quality: Quality::Balanced,
            audio: Audio::None,
            format: Format::Png,
            directory: String::new(),
            encoder: Encoder::Auto,
            backend: Backend::Auto,
        }
    }
}

macro_rules! names {
    ($ty:ident { $($variant:ident => $name:literal),+ $(,)? }) => {
        impl $ty {
            /// The word the file and the options use.
            pub fn name(self) -> &'static str {
                match self { $(Self::$variant => $name),+ }
            }

            /// The choice a word names.
            pub fn parse(word: &str) -> Option<Self> {
                match word { $($name => Some(Self::$variant),)+ _ => None }
            }
        }
    };
}

names!(Kind { Screenshot => "screenshot", Recording => "recording" });
names!(Target { Region => "region", Screen => "screen", Window => "window" });
names!(Quality { Compact => "compact", Balanced => "balanced", High => "high" });
names!(Audio { None => "none", System => "system", Microphone => "microphone", Both => "both" });
names!(Format { Png => "png", Jpeg => "jpeg" });
names!(Encoder { Auto => "auto", Cpu => "cpu" });
names!(Backend { Auto => "auto", Portal => "portal" });

/// The delays the options accept; the toolbar offers Off, 3, 5 and 10.
pub const DELAYS: [u32; 6] = [0, 1, 2, 3, 5, 10];
/// The frame rates.
pub const FPS: [u32; 3] = [15, 30, 60];
/// The height limits (0 is native).
pub const MAX_HEIGHTS: [u32; 5] = [0, 720, 1080, 1440, 2160];

/// A setting the file or a request gave that is not allowed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused(pub String);

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl Options {
    /// Sets one setting from its file or request form.
    ///
    /// # Errors
    ///
    /// The key is unknown or the value is not one of its choices.
    pub fn set(&mut self, key: &str, value: &str) -> Result<(), Refused> {
        let bad = || Refused(format!("Invalid {key}"));
        let flag = || match value {
            "true" => Ok(true),
            "false" => Ok(false),
            _ => Err(Refused(format!("{key} must be true or false"))),
        };
        let number = |choices: &[u32]| {
            value
                .parse::<u32>()
                .ok()
                .filter(|n| choices.contains(n))
                .ok_or_else(bad)
        };
        match key {
            "kind" => self.kind = Kind::parse(value).ok_or_else(bad)?,
            "target" => self.target = Target::parse(value).ok_or_else(bad)?,
            "quality" => self.quality = Quality::parse(value).ok_or_else(bad)?,
            "audio" => self.audio = Audio::parse(value).ok_or_else(bad)?,
            "format" => self.format = Format::parse(value).ok_or_else(bad)?,
            "backend" => self.backend = Backend::parse(value).ok_or_else(bad)?,
            "encoder" => self.encoder = Encoder::parse(value).ok_or_else(bad)?,
            "cursor" => self.cursor = flag()?,
            "copy" => self.copy = flag()?,
            "fps" => self.fps = number(&FPS)?,
            "maxHeight" => self.max_height = number(&MAX_HEIGHTS)?,
            "delay" => self.delay = number(&DELAYS)?,
            "directory" => {
                if !(value.is_empty() || value.starts_with('/')) || value.contains('\0') {
                    return Err(Refused(
                        "Output directory must be an absolute path".to_owned(),
                    ));
                }
                self.directory = value.to_owned();
            }
            _ => return Err(Refused(format!("Unknown capture option: {key}"))),
        }
        Ok(())
    }

    /// The value of a setting as the file writes it.
    pub fn get(&self, key: &str) -> Option<String> {
        Some(match key {
            "kind" => self.kind.name().to_owned(),
            "target" => self.target.name().to_owned(),
            "cursor" => self.cursor.to_string(),
            "copy" => self.copy.to_string(),
            "delay" => self.delay.to_string(),
            "fps" => self.fps.to_string(),
            "maxHeight" => self.max_height.to_string(),
            "quality" => self.quality.name().to_owned(),
            "audio" => self.audio.name().to_owned(),
            "format" => self.format.name().to_owned(),
            "directory" => self.directory.clone(),
            "encoder" => self.encoder.name().to_owned(),
            "backend" => self.backend.name().to_owned(),
            _ => return None,
        })
    }

    /// Every key, in the order the file has them.
    pub const KEYS: [&'static str; 13] = [
        "kind",
        "target",
        "cursor",
        "copy",
        "delay",
        "fps",
        "maxHeight",
        "quality",
        "audio",
        "format",
        "directory",
        "encoder",
        "backend",
    ];

    /// The settings of the `[capture]` section of `text`: what is wrong or missing stays the default.
    pub fn from_ini(text: &str) -> Self {
        let mut options = Self::default();
        let mut inside = false;
        for line in text.lines() {
            let line = line.trim();
            if let Some(section) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                inside = section == "capture";
            } else if inside && let Some((key, value)) = line.split_once('=') {
                let value = unquote(value.trim());
                let _ = options.set(key.trim(), &value);
            }
        }
        options
    }

    /// `text` with its `[capture]` section replaced by these settings; the other sections stay as they are.
    pub fn into_ini(&self, text: &str) -> String {
        let mut out = String::new();
        let mut skipping = false;
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with('[') && trimmed.ends_with(']') {
                skipping = trimmed == "[capture]";
            }
            if !skipping {
                out.push_str(line);
                out.push('\n');
            }
        }
        if !out.is_empty() && !out.ends_with("\n\n") {
            out.push('\n');
        }
        out.push_str("[capture]\n");
        for key in Self::KEYS {
            let value = self.get(key).unwrap_or_default();
            if key == "directory" && !value.is_empty() {
                out.push_str(&format!("{key}={}\n", quote(&value)));
            } else {
                out.push_str(&format!("{key}={value}\n"));
            }
        }
        out
    }

    /// Where the file is.
    pub fn path() -> Option<PathBuf> {
        let var = |name: &str| {
            std::env::var_os(name)
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
        };
        var("BINGUX_CAPTURE_SETTINGS_PATH").or_else(|| {
            let config =
                var("XDG_CONFIG_HOME").or_else(|| var("HOME").map(|home| home.join(".config")))?;
            Some(config.join("bingux").join("capture.ini"))
        })
    }
}

/// A value as the file holds it when it must be quoted: in double quotes, with a backslash, a quote and a line break escaped.
fn quote(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for c in value.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// What [`quote`] made it from: a value in double quotes has its escapes undone, any other is taken as it stands.
fn unquote(value: &str) -> String {
    let Some(inner) = value
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
    else {
        return value.to_owned();
    };
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

/// A request to `configure`: the settings and a region to change, each checked before any is applied (`CaptureOptions.validate`).
///
/// # Errors
///
/// The first thing wrong, in the QML's words.
pub fn validate(
    options: &Options,
    changes: &[(&str, &str)],
    region: Option<Region>,
    output: Extent,
) -> Result<Options, Refused> {
    let mut next = options.clone();
    for (key, value) in changes {
        next.set(key, value)?;
    }
    if let Some(region) = region
        && !region.valid_in(output)
    {
        return Err(Refused(
            "Region must fit inside the selected screen and be at least 2 by 2 pixels".to_owned(),
        ));
    }
    Ok(next)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_defaults_are_the_qmls() {
        let options = Options::default();
        assert_eq!(options.get("kind").unwrap(), "screenshot");
        assert_eq!(options.get("target").unwrap(), "region");
        assert_eq!(options.get("copy").unwrap(), "true");
        assert_eq!(options.get("cursor").unwrap(), "false");
        assert_eq!(options.get("fps").unwrap(), "30");
        assert_eq!(options.get("maxHeight").unwrap(), "1080");
        assert_eq!(options.get("quality").unwrap(), "balanced");
        assert_eq!(options.get("audio").unwrap(), "none");
        assert_eq!(options.get("format").unwrap(), "png");
        assert_eq!(options.get("directory").unwrap(), "");
    }

    #[test]
    fn a_setting_outside_its_choices_is_refused_and_names_the_key() {
        let mut options = Options::default();
        assert_eq!(
            options.set("fps", "24"),
            Err(Refused("Invalid fps".to_owned()))
        );
        assert_eq!(
            options.set("delay", "4"),
            Err(Refused("Invalid delay".to_owned()))
        );
        assert_eq!(
            options.set("kind", "gif"),
            Err(Refused("Invalid kind".to_owned()))
        );
        assert_eq!(
            options.set("cursor", "yes"),
            Err(Refused("cursor must be true or false".to_owned()))
        );
        assert_eq!(
            options.set("directory", "relative"),
            Err(Refused(
                "Output directory must be an absolute path".to_owned()
            ))
        );
        assert_eq!(
            options.set("colour", "red"),
            Err(Refused("Unknown capture option: colour".to_owned()))
        );
        assert_eq!(options, Options::default());
    }

    #[test]
    fn the_file_round_trips_and_keeps_other_sections() {
        let mut options = Options::default();
        options.set("kind", "recording").unwrap();
        options.set("directory", "/home/a b/Captures").unwrap();
        options.set("delay", "5").unwrap();
        let text = options.into_ini("[General]\nx=1\n\n[capture]\nkind=screenshot\n[Other]\ny=2\n");
        assert!(text.contains("[General]\nx=1\n"));
        assert!(text.contains("[Other]\ny=2\n"));
        assert_eq!(text.matches("[capture]").count(), 1);
        assert_eq!(Options::from_ini(&text), options);
    }

    #[test]
    fn a_wrong_value_in_the_file_is_the_default() {
        let options = Options::from_ini("[capture]\nfps=99\nkind=recording\ncopy=maybe\n");
        assert_eq!(options.fps, 30);
        assert_eq!(options.kind, Kind::Recording);
        assert!(options.copy);
    }

    #[test]
    fn a_configure_request_is_checked_whole_before_anything_changes() {
        let output = Extent {
            width: 1920.0,
            height: 1080.0,
        };
        let options = Options::default();
        let ok = validate(
            &options,
            &[("kind", "recording"), ("fps", "60")],
            None,
            output,
        )
        .unwrap();
        assert_eq!(ok.fps, 60);
        let wrong = validate(
            &options,
            &[("kind", "recording"), ("fps", "61")],
            None,
            output,
        );
        assert!(wrong.is_err());
        let region = Region::new(1900.0, 0.0, 100.0, 100.0);
        let refused = validate(&options, &[], Some(region), output).unwrap_err();
        assert!(refused.0.starts_with("Region must fit"));
    }

    #[test]
    fn a_folder_with_quotes_and_backslashes_comes_back_as_it_was() {
        for directory in [
            r#"/home/a"b"#,
            r"/home/a\b",
            r#"/home/"q"/x\"#,
            "/home/two\nlines",
            r#"/home/\"already"#,
            "/home/plain",
        ] {
            let mut options = Options::default();
            options.set("directory", directory).unwrap();
            let text = options.into_ini("");
            assert_eq!(
                Options::from_ini(&text).get("directory").as_deref(),
                Some(directory),
                "{text}"
            );
        }
    }
}
