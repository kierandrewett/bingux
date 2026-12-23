//! The preview and the screenshot: a frozen picture of every output when the selector opens, and the picture a capture saves.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::json;

use crate::clipboard;
use crate::events::Events;
use crate::notify;
use crate::paths;
use crate::pixels::{Frame, region_crop};
use crate::request::{Kind, Request, Screen, Target};
use crate::wl::{Client, Source};

/// The shortest time between asking for a capture and taking it, which lets the selector leave the screen
/// (`capture_backend.py:capture`).
pub const SETTLE: Duration = Duration::from_millis(180);

/// What a preview is asked for.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreviewRequest {
    pub screens: Vec<Screen>,
}

/// Takes the frozen pictures of the outputs, plain and with the pointer, into `dir` as `TOKEN-INDEX-plain.png` and
/// `TOKEN-INDEX-cursor.png`, and tells the plugin where they are. A picture that cannot be taken leaves none: the plugin shows
/// the live desktop and the reason instead.
pub fn preview(request: &PreviewRequest, dir: &Path, token: &str, events: &Events) {
    let mut written: Vec<PathBuf> = Vec::new();
    let result = (|| -> Result<serde_json::Map<String, serde_json::Value>, String> {
        std::fs::create_dir_all(dir)
            .map_err(|error| format!("Could not make {}: {error}", dir.display()))?;
        let mut client = Client::connect()?;
        let mut images = serde_json::Map::new();
        for (index, screen) in request.screens.iter().take(16).enumerate() {
            let mut files = serde_json::Map::new();
            for (name, cursor) in [("plain", false), ("cursor", true)] {
                let frame = client.grab(Source::Output(&screen.name), cursor)?;
                let path = dir.join(format!("{token}-{index}-{name}.png"));
                written.push(path.clone());
                frame.save_png(&path, true)?;
                files.insert(name.to_owned(), json!(path));
            }
            images.insert(screen.name.clone(), json!(files));
        }
        Ok(images)
    })();
    match result {
        Ok(images) => events.named("preview", json!({"token": token, "images": images})),
        Err(warning) => {
            for path in written {
                let _ = std::fs::remove_file(path);
            }
            events.named(
                "preview",
                json!({"token": "", "images": {}, "warning": warning}),
            );
        }
    }
}

/// What the capture can do on this session.
pub fn capabilities() -> serde_json::Value {
    let exists = |element: &str| {
        Command::new("gst-inspect-1.0")
            .args(["--exists", element])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    };
    match Client::connect() {
        Ok(client) => {
            let encoders: Vec<&str> = ["vah264enc", "nvh264enc", "x264enc", "openh264enc"]
                .into_iter()
                .filter(|name| exists(name))
                .collect();
            json!({
                "ready": true,
                "window": client.can_capture_windows(),
                "windowPicker": client.can_capture_windows(),
                "audio": exists("pulsesrc") && exists("avenc_aac"),
                "encoders": encoders,
                "cleanStop": which("ffmpeg"),
            })
        }
        Err(reason) => json!({"ready": false, "reason": reason}),
    }
}

/// Whether `program` is on the `PATH`.
pub fn which(program: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|path| {
        std::env::split_paths(&path).any(|dir| {
            let candidate = dir.join(program);
            candidate.is_file()
        })
    })
}

/// Waits `time` (at least [`SETTLE`]) for the selector to leave and the countdown to end. `false` when the capture was cancelled.
pub fn wait(delay: u32, stop: &AtomicBool) -> bool {
    let until = Instant::now() + SETTLE.max(Duration::from_secs(u64::from(delay)));
    while Instant::now() < until {
        if stop.load(Ordering::Relaxed) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    !stop.load(Ordering::Relaxed)
}

/// The whole output's picture for a capture on `screen`: the frozen one the selector was drawn over when it still is the desktop
/// (no countdown, not a window), else a new one.
fn output_picture(request: &Request, screen: &Screen) -> Result<Frame, String> {
    if request.delay == 0
        && request.target != Target::Window
        && let Some(frozen) = &request.frozen
        && let Some(images) = frozen.images.get(&screen.name)
    {
        let path = if request.cursor {
            &images.cursor
        } else {
            &images.plain
        };
        if let Ok(frame) = Frame::load_png(path) {
            return Ok(frame);
        }
    }
    Client::connect()?.grab(Source::Output(&screen.name), request.cursor)
}

/// Every output as one picture, each where the layout puts it, as `grim` with no output makes it: what a portal request for the
/// desktop gets. The scale is the first output's.
fn desktop_picture(request: &Request) -> Result<Frame, String> {
    let mut client = Client::connect()?;
    let mut shots = Vec::new();
    for screen in &request.screens {
        shots.push((screen, client.grab(Source::Output(&screen.name), false)?));
    }
    let (first, shot) = shots.first().ok_or("There is no output to capture")?;
    let scale = f64::from(shot.width) / first.width;
    let left = request.screens.iter().map(|s| s.x).fold(f64::MAX, f64::min);
    let top = request.screens.iter().map(|s| s.y).fold(f64::MAX, f64::min);
    let right = request
        .screens
        .iter()
        .map(|s| s.x + s.width)
        .fold(f64::MIN, f64::max);
    let bottom = request
        .screens
        .iter()
        .map(|s| s.y + s.height)
        .fold(f64::MIN, f64::max);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let to = |value: f64| (value * scale).round().max(0.0) as u32;
    let mut canvas = Frame::black(to(right - left), to(bottom - top));
    for (screen, shot) in &shots {
        canvas.paste(shot, to(screen.x - left), to(screen.y - top));
    }
    Ok(canvas)
}

/// The picture a request asks for: a window, an output or a region of one.
pub fn picture(request: &Request) -> Result<Frame, String> {
    if request.target == Target::Window {
        let window = request.window.as_deref().ok_or("Select a window first")?;
        return Client::connect()?.grab(Source::Window(window), request.cursor);
    }
    if request.portal && request.target == Target::Screen && request.screen.is_empty() {
        return desktop_picture(request);
    }
    let screen = request.screen()?;
    let frame = output_picture(request, screen)?;
    if request.target == Target::Region {
        let region = request.region.ok_or("Select a region first")?;
        let crop = region_crop(region, screen, frame.width, frame.height)?;
        return Ok(frame.cropped(crop));
    }
    Ok(frame)
}

/// The shutter's sound, unless the session's event sounds are off. It never delays the capture or overrides a mute.
pub fn play_shutter() {
    let off = Command::new("gsettings")
        .args(["get", "org.gnome.desktop.sound", "event-sounds"])
        .stderr(Stdio::null())
        .output()
        .is_ok_and(|output| {
            output.status.success() && String::from_utf8_lossy(&output.stdout).trim() == "false"
        });
    if off {
        return;
    }
    let mut command = Command::new("canberra-gtk-play");
    command
        .args([
            "--id",
            "screen-capture",
            "--description",
            "Screenshot taken",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let _ = std::os::unix::process::CommandExt::process_group(&mut command, 0).spawn();
}

/// What a saved capture did besides being saved.
pub struct Finish {
    pub copied: bool,
    pub notified: bool,
}

/// What follows a saved capture: the clipboard for a screenshot, the shutter, the notification.
pub fn finish(request: &Request, path: &Path) -> Finish {
    let mut copied = false;
    if request.kind == Kind::Screenshot
        && request.copy
        && !request.portal
        && let Some(owner) = &request.clipboard
    {
        copied = clipboard::copy_image(owner, request.format.mime(), path).is_ok();
    }
    let mut notified = false;
    if !request.portal {
        if request.kind == Kind::Screenshot {
            play_shutter();
        }
        notified = notify::announce(path, request.kind, request.clipboard.as_deref());
    }
    Finish { copied, notified }
}

/// A screenshot, from the countdown to the notification. It tells the plugin `countdown`, `starting` and then `saved`, `error` or
/// `cancelled`.
pub fn screenshot(request: &Request, events: &Events, stop: &AtomicBool) -> bool {
    events.named("countdown", json!({"seconds": request.delay}));
    if !wait(request.delay, stop) {
        events.named("cancelled", json!({}));
        return false;
    }
    let output = match paths::reserve(
        request.kind,
        request.format,
        &request.directory,
        request.portal,
    ) {
        Ok(output) => output,
        Err(message) => {
            events.named("error", json!({"message": message, "partial": ""}));
            return false;
        }
    };
    events.named("starting", json!({"target": request.target}));
    let saved = picture(request).and_then(|frame| {
        frame.save(&output.temporary, request.format, request.quality)?;
        std::fs::rename(&output.temporary, &output.final_path)
            .map_err(|error| format!("Could not save {}: {error}", output.final_path.display()))
    });
    if let Err(message) = saved {
        let _ = std::fs::remove_file(&output.temporary);
        events.named("error", json!({"message": message, "partial": ""}));
        return false;
    }
    let bytes = std::fs::metadata(&output.final_path).map_or(0, |metadata| metadata.len());
    let done = finish(request, &output.final_path);
    events.named(
        "saved",
        json!({
            "path": output.final_path,
            "bytes": bytes,
            "copied": done.copied,
            "kind": "screenshot",
            "notified": done.notified,
        }),
    );
    true
}
