//! Where the picture comes from: the Bingux preferences.
//!
//! `desktop.wallpaper` of `bingux.toml` names an absolute path. A path to a PNG, JPEG or WebP file is shown as it stands, with no
//! check that it exists: a path that does not read leaves the picture the desktop already shows. Anything else, and no path at all,
//! goes to `bingux-config`'s resolver, which falls back to the GNOME background setting (`picture-uri-dark`, then `picture-uri`)
//! and turns a format the decoder lacks into a cached PNG with `magick`. A resolver that fails, or finds nothing, means no picture.
//!
//! The resolver can wait on `gsettings` (3 s) and `magick` (12 s), so it runs on the source worker, never on the plugin's thread.

use std::path::PathBuf;

/// The file extensions the decoder reads without conversion, as the QML's fast path does.
const NATIVE: [&str; 4] = ["png", "jpg", "jpeg", "webp"];

/// What the preferences say the picture is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Resolved {
    /// A file to decode.
    File(PathBuf),
    /// No picture: nothing is configured, the GNOME setting names nothing readable, or conversion failed.
    None,
}

/// Whether `path` is shown without conversion: it starts with `/` and ends in `.png`, `.jpg`, `.jpeg` or `.webp`, in any case
/// (the test the QML makes, `/\.(png|jpe?g|webp)$/i`).
pub fn is_native(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    path.starts_with('/')
        && NATIVE
            .iter()
            .any(|extension| lower.ends_with(&format!(".{extension}")))
}

/// The file `bingux.toml` is read from.
pub fn preferences_file() -> PathBuf {
    bingux_config::config_path()
}

/// The `desktop.wallpaper` setting, or why the file could not be read. An empty setting is no setting.
///
/// # Errors
///
/// The preferences file is not valid TOML or holds a value the schema refuses.
pub fn configured() -> Result<String, String> {
    bingux_config::load()
        .map(|loaded| loaded.config.desktop.wallpaper)
        .map_err(|error| error.to_string())
}

/// What `setting` (the value of `desktop.wallpaper`) shows. Blocks while the resolver runs.
///
/// # Errors
///
/// The resolver failed (`magick` is missing or timed out, the URI it gave is not a file).
pub fn resolve(setting: &str) -> Result<Resolved, String> {
    if is_native(setting) {
        return Ok(Resolved::File(PathBuf::from(setting)));
    }
    let uri = bingux_config::wallpaper_uri().map_err(|error| error.to_string())?;
    if uri.is_empty() {
        return Ok(Resolved::None);
    }
    let parsed = url::Url::parse(&uri).map_err(|error| format!("{uri}: {error}"))?;
    parsed
        .to_file_path()
        .map(Resolved::File)
        .map_err(|()| format!("{uri} is not a file"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_absolute_path_to_a_native_format_skips_the_resolver() {
        for yes in [
            "/a/b.png",
            "/a/b.PNG",
            "/a/b.jpg",
            "/a/b.JPeg",
            "/a/b.webp",
            "/a/.png",
            "/with space/and#hash?.png",
        ] {
            assert!(is_native(yes), "{yes}");
        }
        for no in [
            "",
            "b.png",
            "~/b.png",
            "/a/b.svg",
            "/a/b.avif",
            "/a/b.png.bak",
            "/a/png",
            "file:///a/b.png",
        ] {
            assert!(!is_native(no), "{no:?}");
        }
    }

    #[test]
    fn a_native_path_is_shown_whether_or_not_the_file_exists() {
        assert_eq!(
            resolve("/nowhere/at/all.jpeg"),
            Ok(Resolved::File(PathBuf::from("/nowhere/at/all.jpeg")))
        );
    }
}
