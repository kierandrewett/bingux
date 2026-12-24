//! A recording: frames of an output or a window over `ext-image-copy-capture-v1`, at the frame rate asked for, into an H.264
//! encoder that GStreamer runs (`capture_backend.py`'s pipeline, with the frames from the compositor instead of PipeWire).
//!
//! The compositor copies a frame into shared memory when it is asked, so the worker asks for the next one as the last arrives
//! and writes the newest frame it has at every tick of the frame rate: a still screen still makes a steady video.

use std::io::Write;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::json;

use crate::events::Events;
use crate::paths;
use crate::pixels::{Frame, bitrate, region_crop, video_size};
use crate::request::{Audio, Encoder, Request, Target};
use crate::shot;
use crate::wl::{Client, Source, failure};

/// How long the encoder may take to write the file out after the last frame.
const FINALISE: Duration = Duration::from_secs(15);

/// The encoders in the order they are tried.
const ENCODERS: [&str; 4] = ["vah264enc", "nvh264enc", "x264enc", "openh264enc"];

/// Runs `command` for at most `limit`, and ends it early when `stop` is set. Whether it ran and succeeded.
fn run_for(command: Command, limit: Duration, stop: Option<&AtomicBool>) -> bool {
    run_for_outcome(command, limit, stop) == Some(true)
}

/// [`run_for`], telling a program that did not finish in time (`None`) from one that failed (`Some(false)`): a program that cannot be
/// started, or that exited with a failure, or that `stop` ended.
fn run_for_outcome(
    mut command: Command,
    limit: Duration,
    stop: Option<&AtomicBool>,
) -> Option<bool> {
    let Ok(mut child) = command.stdout(Stdio::null()).stderr(Stdio::null()).spawn() else {
        return Some(false);
    };
    let until = Instant::now() + limit;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status.success()),
            Ok(None) if stop.is_some_and(|stop| stop.load(Ordering::Relaxed)) => {
                let _ = child.kill();
                let _ = child.wait();
                return Some(false);
            }
            Ok(None) if Instant::now() < until => {
                std::thread::sleep(Duration::from_millis(20));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

/// Where what was found of the encoders is kept for the login: the runtime directory, which only the user can open. A probe takes
/// seconds (the first run of GStreamer scans its plugins) and a worker lives for one capture, so the answer outlives the worker.
fn cache_path() -> Option<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join("bingux-capture-encoders"))
}

/// What an earlier probe found of `name` (`works`, or not), from the lines `NAME ok` and `NAME no` of `cache`.
fn cached(cache: &Path, name: &str) -> Option<bool> {
    std::fs::read_to_string(cache)
        .ok()?
        .lines()
        .rev()
        .find_map(|line| {
            let (found, answer) = line.split_once(' ')?;
            (found == name).then_some(answer == "ok")
        })
}

/// Keeps what a probe found of `name`.
fn remember(cache: &Path, name: &str, works: bool) {
    use std::os::unix::fs::OpenOptionsExt;
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(cache)
    {
        let _ = writeln!(file, "{name} {}", if works { "ok" } else { "no" });
    }
}

/// What the choice of an encoder came to.
#[derive(Debug, PartialEq, Eq)]
enum Chosen {
    /// This one works.
    Encoder(&'static str),
    /// None of those allowed does.
    None,
    /// The capture was stopped while they were tried, which is not a failure to report.
    Stopped,
}

/// Whether the encoder `name` encodes a few synthetic frames: a registered plugin is not proof of a usable driver. `None` when `stop`
/// came before it was known (what a killed probe says is nothing about the encoder, so it is not kept).
fn works(name: &str, cache: Option<&Path>, stop: &AtomicBool) -> Option<bool> {
    if let Some(known) = cache.and_then(|cache| cached(cache, name)) {
        return Some(known);
    }
    let format = if name == "vah264enc" { "NV12" } else { "I420" };
    let mut command = Command::new("gst-launch-1.0");
    // One argument for each word: a whole description in one argument is read as one element's name.
    command.arg("-q").args(
        format!(
            "videotestsrc num-buffers=3 ! video/x-raw,width=640,height=360,framerate=15/1 ! videoconvert ! video/x-raw,format={format} ! {name} ! fakesink"
        )
        .split_whitespace(),
    );
    // The first run of GStreamer in a session scans every plugin, which takes many seconds.
    let outcome = run_for_outcome(command, Duration::from_secs(30), Some(stop));
    if stop.load(Ordering::Relaxed) {
        return None;
    }
    // A probe that ran out of time says nothing about the encoder (a slow first scan of the plugins, a loaded machine): it is not
    // an answer to keep for the login. It is no for this recording, and asked again at the next.
    if let (Some(cache), Some(found)) = (cache, outcome) {
        remember(cache, name, found);
    }
    Some(outcome == Some(true))
}

/// The first encoder that works, among those `mode` allows. `stop` is looked at before each probe and ends the one that runs.
fn choose_encoder(mode: Encoder, cache: Option<&Path>, stop: &AtomicBool) -> Chosen {
    for name in ENCODERS
        .into_iter()
        .filter(|name| mode == Encoder::Auto || matches!(*name, "x264enc" | "openh264enc"))
    {
        if stop.load(Ordering::Relaxed) {
            return Chosen::Stopped;
        }
        match works(name, cache, stop) {
            Some(true) => return Chosen::Encoder(name),
            Some(false) => {}
            None => return Chosen::Stopped,
        }
    }
    Chosen::None
}

fn audio_branches(audio: Audio) -> Result<String, String> {
    if audio == Audio::None {
        return Ok(String::new());
    }
    let mut sources = Vec::new();
    if matches!(audio, Audio::System | Audio::Both) {
        let sink = Command::new("pactl")
            .arg("get-default-sink")
            .output()
            .ok()
            .filter(|output| output.status.success())
            .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned())
            .filter(|sink| !sink.is_empty())
            .ok_or("Recording the system sound needs pactl and a default sink")?;
        sources.push(format!("pulsesrc device={sink}.monitor"));
    }
    if matches!(audio, Audio::Microphone | Audio::Both) {
        sources.push("pulsesrc".to_owned());
    }
    let branches: Vec<String> = sources
        .iter()
        .map(|source| format!("{source} ! queue ! audioconvert ! audioresample ! mix."))
        .collect();
    Ok(format!(
        "{} audiomixer name=mix ! audioconvert ! avenc_aac bitrate=128000 ! aacparse ! queue ! mux. ",
        branches.join(" ")
    ))
}

/// The pipeline as `gst-launch-1.0` takes it, one argument for each word: raw frames on standard input, an MP4 at `output`. A
/// whole description in one argument is read as one element's name; the file's name, which may have spaces, is one argument, and
/// gst-launch escapes it.
pub fn pipeline(
    encoder: &str,
    request: &Request,
    source: (u32, u32),
    size: (u32, u32),
    audio: &str,
    output: &Path,
) -> Vec<String> {
    let format = if encoder == "vah264enc" {
        "NV12"
    } else {
        "I420"
    };
    let kbps = bitrate(request.quality, size.0, size.1, request.fps);
    let settings = match encoder {
        "vah264enc" => format!("bitrate={kbps} rate-control=4"),
        "x264enc" => format!("bitrate={kbps} speed-preset=3"),
        "openh264enc" => format!("bitrate={} complexity=0 rate-control=1", kbps * 1000),
        _ => format!("bitrate={kbps}"),
    };
    let description = format!(
        "fdsrc fd=0 ! rawvideoparse format=bgrx width={} height={} framerate={}/1 ! queue max-size-buffers=4 max-size-bytes=0 max-size-time=0 \
         ! videoconvert ! videoscale ! capsfilter caps=video/x-raw,format={format},width={},height={},framerate={}/1 \
         ! {encoder} {settings} ! h264parse ! queue ! mux. {audio} mp4mux name=mux faststart=true ! filesink location=@OUTPUT@",
        source.0, source.1, request.fps, size.0, size.1, request.fps,
    );
    description
        .split_whitespace()
        .map(|word| {
            if word == "location=@OUTPUT@" {
                format!("location={}", output.display())
            } else {
                word.to_owned()
            }
        })
        .collect()
}

fn epoch() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |elapsed| elapsed.as_secs_f64())
}

/// Removes the end of a recording the stop itself made (the pointer on the bar's indicator), without encoding it again.
fn trim(path: &Path, seconds: f64) -> Result<(), String> {
    let folder = path.parent().unwrap_or_else(|| Path::new("."));
    let temporary = folder.join(format!(".bingux-trim-{}.mp4", std::process::id()));
    let mut command = Command::new("ffmpeg");
    command
        .args(["-nostdin", "-v", "error", "-y", "-i"])
        .arg(path)
        .args([
            "-t",
            &format!("{seconds:.3}"),
            "-map",
            "0",
            "-c",
            "copy",
            "-movflags",
            "+faststart",
        ])
        .arg(&temporary);
    let done = run_for(command, Duration::from_secs(120), None)
        && std::fs::metadata(&temporary).is_ok_and(|metadata| metadata.len() > 0);
    let result = if done {
        std::fs::rename(&temporary, path).map_err(|error| error.to_string())
    } else {
        Err("The trim produced no output".to_owned())
    };
    let _ = std::fs::remove_file(&temporary);
    result
}

/// The time a stop asked to cut the recording at, in seconds into the video: the plugin leaves the time of the pointer's entry
/// into the stop control in `NAME.stop` beside the state file. A time before the video began or after now is ignored.
fn trim_at(events: &Events, started: f64) -> Option<f64> {
    let marker = events.state_path()?.with_extension("stop");
    let milliseconds: f64 = std::fs::read_to_string(marker).ok()?.trim().parse().ok()?;
    let at = milliseconds / 1000.0;
    (started + 0.25 <= at && at <= epoch()).then_some(at - started)
}

struct Running {
    child: Child,
}

impl Running {
    fn gone(&mut self) -> Option<String> {
        match self.child.try_wait() {
            Ok(Some(status)) => Some(format!("The video encoder stopped ({status})")),
            _ => None,
        }
    }
}

fn fail(events: &Events, message: &str, partial: &Path) {
    let partial = std::fs::metadata(partial)
        .ok()
        .filter(|metadata| metadata.len() > 0)
        .map(|_| partial.to_string_lossy().into_owned())
        .unwrap_or_default();
    events.named("error", json!({"message": message, "partial": partial}));
}

/// A recording, from the countdown to the notification. It tells the plugin `countdown`, `starting`, `recording`, `finalizing`, and
/// then `saved`, `error` or `cancelled`; the signal that ends a recording is the stop.
#[allow(clippy::too_many_lines)]
pub fn record(request: &Request, events: &Events, stop: &AtomicBool) -> bool {
    events.named("countdown", json!({"seconds": request.delay}));
    if !shot::wait(request.delay, stop) {
        events.named("cancelled", json!({}));
        return false;
    }
    events.named("starting", json!({"target": request.target}));
    let encoder = match choose_encoder(request.encoder, cache_path().as_deref(), stop) {
        Chosen::Encoder(encoder) => encoder,
        Chosen::Stopped => {
            events.named("cancelled", json!({}));
            return false;
        }
        Chosen::None => {
            events.named(
                "error",
                json!({"message": "No working H.264 encoder; install GStreamer's x264 or OpenH264 plugin for CPU encoding", "partial": ""}),
            );
            return false;
        }
    };
    let output = match paths::reserve(request.kind, request.format, &request.directory, false) {
        Ok(output) => output,
        Err(message) => {
            events.named("error", json!({"message": message, "partial": ""}));
            return false;
        }
    };
    let cleanup = |output: &paths::Output| {
        let _ = std::fs::remove_file(&output.temporary);
    };
    let setup = (|| -> Result<_, String> {
        let screen = request.screen().ok().cloned();
        let source = match request.target {
            Target::Window => {
                Source::Window(request.window.as_deref().ok_or("Select a window first")?)
            }
            _ => Source::Output(
                &screen
                    .as_ref()
                    .ok_or_else(|| format!("The output {:?} is gone", request.screen))?
                    .name,
            ),
        };
        let mut client = Client::connect()?;
        let mut capture = client.open(source, request.cursor)?;
        capture.request(&mut client)?;
        let started = Instant::now();
        let first = loop {
            if let Some(result) = client.take_result() {
                result.map_err(failure)?;
                // The picture the output shows, as a screenshot of it is: the transform the compositor applied is undone.
                break capture.read()?.untransformed(client.transform());
            }
            if started.elapsed() > Duration::from_secs(10) {
                return Err("The compositor did not answer for the first frame".to_owned());
            }
            client.pump(Duration::from_millis(50))?;
        };
        let crop = match (request.target, screen.as_ref()) {
            (Target::Region, Some(screen)) => Some(region_crop(
                request.region.ok_or("Select a region first")?,
                screen,
                first.width,
                first.height,
            )?),
            _ => None,
        };
        Ok((client, capture, first, crop))
    })();
    let (mut client, mut capture, first, crop) = match setup {
        Ok(parts) => parts,
        Err(message) => {
            cleanup(&output);
            events.named("error", json!({"message": message, "partial": ""}));
            return false;
        }
    };
    let cut = |frame: &Frame| crop.map_or_else(|| frame.clone(), |crop| frame.cropped(crop));
    let mut latest = cut(&first);
    let (width, height) = (latest.width, latest.height);
    let size = video_size(width, height, request.max_height);
    let audio = match audio_branches(request.audio) {
        Ok(audio) => audio,
        Err(message) => {
            cleanup(&output);
            events.named("error", json!({"message": message, "partial": ""}));
            return false;
        }
    };
    let description = pipeline(
        encoder,
        request,
        (width, height),
        size,
        &audio,
        &output.temporary,
    );
    // In a group of its own: the plugin stops a recording by signalling the worker's group, and the encoder must not hear it,
    // because it has the end of the video to write.
    let spawned = Command::new("gst-launch-1.0")
        .args(["-q", "-e"])
        .args(&description)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .process_group(0)
        .spawn();
    let mut gst = match spawned {
        Ok(child) => Running { child },
        Err(error) => {
            cleanup(&output);
            events.named(
                "error",
                json!({"message": format!("Could not start the video encoder: {error}"), "partial": ""}),
            );
            return false;
        }
    };
    let mut stdin = gst.child.stdin.take();
    let interval = Duration::from_secs_f64(1.0 / f64::from(request.fps));
    let mut next = Instant::now();
    let mut pending = false;
    let mut started_at: Option<f64> = None;
    let mut problem: Option<String> = None;
    while !stop.load(Ordering::Relaxed) && !client.stopped() {
        let wait = next
            .saturating_duration_since(Instant::now())
            .min(Duration::from_millis(20));
        if let Err(message) = client.pump(wait) {
            problem = Some(message);
            break;
        }
        if let Some(result) = client.take_result() {
            pending = false;
            match result {
                Ok(()) => match capture.read() {
                    Ok(frame) => {
                        latest =
                            cut(&frame.untransformed(client.transform())).fitted(width, height);
                    }
                    Err(message) => {
                        problem = Some(message);
                        break;
                    }
                },
                // The window or the output ended: what was recorded is the recording.
                Err(2) => break,
                Err(_) => {}
            }
        }
        if Instant::now() >= next {
            let now = Instant::now();
            next = if now.saturating_duration_since(next) > interval * 4 {
                now + interval
            } else {
                next + interval
            };
            let Some(pipe) = stdin.as_mut() else {
                break;
            };
            if pipe.write_all(&latest.bgrx).is_err() {
                problem = Some(
                    gst.gone()
                        .unwrap_or_else(|| "The video encoder closed its input".to_owned()),
                );
                break;
            }
            if started_at.is_none() {
                let at = epoch();
                started_at = Some(at);
                events.named(
                    "recording",
                    json!({
                        "path": output.final_path,
                        "encoder": encoder,
                        "started": at,
                        "target": request.target,
                        "region": request.region,
                    }),
                );
            }
            if !pending {
                if let Err(message) = capture.request(&mut client) {
                    problem = Some(message);
                    break;
                }
                pending = true;
            }
        }
        if let Some(message) = gst.gone() {
            problem = Some(message);
            break;
        }
    }
    capture.close();
    events.named("finalizing", json!({}));
    drop(stdin.take());
    if request.audio != Audio::None
        && let Some(pid) =
            rustix::process::Pid::from_raw(i32::try_from(gst.child.id()).unwrap_or(0))
    {
        // The sound source never ends by itself: the interrupt makes the pipeline send its end of stream.
        let _ = rustix::process::kill_process(pid, rustix::process::Signal::INT);
    }
    let until = Instant::now() + FINALISE;
    let status = loop {
        match gst.child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() < until => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = gst.child.kill();
                let _ = gst.child.wait();
                break None;
            }
        }
    };
    if let Some(message) = problem {
        fail(events, &message, &output.temporary);
        return false;
    }
    if !status.is_some_and(|status| status.success()) {
        fail(
            events,
            "Finalization failed; partial output was preserved",
            &output.temporary,
        );
        return false;
    }
    if std::fs::metadata(&output.temporary).map_or(true, |metadata| metadata.len() == 0) {
        cleanup(&output);
        events.named(
            "error",
            json!({"message": "Capture produced no output", "partial": ""}),
        );
        return false;
    }
    if let Some(seconds) = started_at.and_then(|started| trim_at(events, started))
        && shot::which("ffmpeg")
        && trim(&output.temporary, seconds).is_err()
    {
        events.named(
            "error",
            json!({
                "message": "Could not trim the ending. The full recording was preserved.",
                "partial": output.temporary,
            }),
        );
        return false;
    }
    if let Err(error) = std::fs::rename(&output.temporary, &output.final_path) {
        fail(
            events,
            &format!("Could not save the recording: {error}"),
            &output.temporary,
        );
        return false;
    }
    let bytes = std::fs::metadata(&output.final_path).map_or(0, |metadata| metadata.len());
    let done = shot::finish(request, &output.final_path);
    events.named(
        "saved",
        json!({
            "path": output.final_path,
            "bytes": bytes,
            "copied": false,
            "kind": "recording",
            "notified": done.notified,
        }),
    );
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::request::Request;

    fn request(extra: &str) -> Request {
        Request::parse(&format!(
            r#"{{"kind":"recording","target":"screen","screen":"A","screens":[{{"name":"A","x":0,"y":0,"width":1920,"height":1080}}]{extra}}}"#
        ))
        .unwrap()
    }

    #[test]
    fn a_probe_ends_when_the_capture_is_stopped_and_nothing_is_kept_of_it() {
        let stop = AtomicBool::new(true);
        let started = Instant::now();
        let mut slow = Command::new("sleep");
        slow.arg("30");
        assert!(!run_for(slow, Duration::from_secs(30), Some(&stop)));
        assert!(started.elapsed() < Duration::from_secs(5), "it was killed");
        let cache =
            std::env::temp_dir().join(format!("bingux-encoders-stop-{}", std::process::id()));
        let _ = std::fs::remove_file(&cache);
        assert_eq!(
            choose_encoder(Encoder::Auto, Some(&cache), &stop),
            Chosen::Stopped,
            "a stop before the probes tries none"
        );
        assert!(!cache.exists(), "and keeps nothing");
    }

    #[test]
    fn what_a_probe_found_is_kept_for_the_next_recording() {
        let cache = std::env::temp_dir().join(format!("bingux-encoders-{}", std::process::id()));
        let _ = std::fs::remove_file(&cache);
        assert_eq!(cached(&cache, "x264enc"), None);
        remember(&cache, "vah264enc", false);
        remember(&cache, "x264enc", true);
        assert_eq!(cached(&cache, "x264enc"), Some(true));
        assert_eq!(cached(&cache, "vah264enc"), Some(false));
        assert_eq!(cached(&cache, "openh264enc"), None);
        // A kept answer is used without a probe.
        let stop = AtomicBool::new(false);
        assert_eq!(works("x264enc", Some(&cache), &stop), Some(true));
        assert_eq!(works("vah264enc", Some(&cache), &stop), Some(false));
        let _ = std::fs::remove_file(&cache);
    }

    #[test]
    fn a_program_that_runs_out_of_time_is_told_from_one_that_fails() {
        let mut slow = Command::new("sleep");
        slow.arg("30");
        assert_eq!(
            run_for_outcome(slow, Duration::from_millis(100), None),
            None,
            "out of time is no answer"
        );
        assert_eq!(
            run_for_outcome(Command::new("false"), Duration::from_secs(10), None),
            Some(false)
        );
        assert_eq!(
            run_for_outcome(Command::new("true"), Duration::from_secs(10), None),
            Some(true)
        );
        assert_eq!(
            run_for_outcome(
                Command::new("/nonexistent/encoder-probe"),
                Duration::from_secs(1),
                None
            ),
            Some(false),
            "a program that cannot be started is a failure"
        );
    }

    #[test]
    fn the_pipeline_reads_raw_frames_and_writes_an_mp4_named_in_one_argument() {
        let description = pipeline(
            "x264enc",
            &request(""),
            (1920, 1080),
            (1280, 720),
            "",
            Path::new("/home/ada/My Videos/.bingux-capture-1.mp4"),
        );
        let text = description.join(" ");
        assert!(text.starts_with(
            "fdsrc fd=0 ! rawvideoparse format=bgrx width=1920 height=1080 framerate=30/1"
        ));
        assert!(text.contains(
            "capsfilter caps=video/x-raw,format=I420,width=1280,height=720,framerate=30/1"
        ));
        assert!(
            text.contains("x264enc bitrate=2667 speed-preset=3"),
            "{text}"
        );
        assert_eq!(
            description.last().map(String::as_str),
            Some("location=/home/ada/My Videos/.bingux-capture-1.mp4"),
            "the name is one argument, spaces and all"
        );
        assert_eq!(description[2], "!", "every `!` is an argument of its own");
    }

    #[test]
    fn the_hardware_encoder_takes_nv12_and_the_open_one_bits_a_second() {
        let r = request("");
        let hardware = pipeline(
            "vah264enc",
            &r,
            (640, 360),
            (640, 360),
            "",
            Path::new("/x.mp4"),
        )
        .join(" ");
        assert!(hardware.contains("format=NV12") && hardware.contains("rate-control=4"));
        let open = pipeline(
            "openh264enc",
            &r,
            (640, 360),
            (640, 360),
            "",
            Path::new("/x.mp4"),
        )
        .join(" ");
        assert!(
            open.contains("bitrate=667000 complexity=0 rate-control=1"),
            "{open}"
        );
    }

    #[test]
    fn no_sound_adds_no_branch() {
        assert_eq!(audio_branches(Audio::None).unwrap(), "");
        let mic = audio_branches(Audio::Microphone).unwrap();
        assert!(mic.starts_with("pulsesrc ! queue ! audioconvert ! audioresample ! mix."));
        assert!(mic.contains("avenc_aac bitrate=128000"));
    }
}
