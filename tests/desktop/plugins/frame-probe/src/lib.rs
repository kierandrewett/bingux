//! `frame-probe`: logs every frame the compositor presents, for the session tests that set a motion beside the frames it was shown in.
//!
//! The compositor tells a plugin about each presented frame of an output while the output's `frame_events` is true. This plugin
//! turns that on for every output and logs one line a frame heard:
//!
//! ```text
//! frame-probe output=1 seq=812 presented_us=123456789012 interval_us=16667 draw_us=1800 missed=0
//! ```
//!
//! `presented_us` is when the frame reached the screen, in microseconds of `CLOCK_MONOTONIC`: the clock `shell-write` lines and
//! `anim` lines are stamped with. Two frames presented between two batches of the tree are heard as the later one, and `seq` says how
//! many were skipped. The plugin is not shipped.

use gnoblin::{Gnoblin, LogLevel};

#[gnoblin::main]
fn main(g: &Gnoblin) -> gnoblin::Result<()> {
    let poster = g.host().poster();
    for output in g.host().outputs()? {
        output.set("frame_events", true)?;
    }
    g.host()
        .on_class_property_changed("screen", "frame_sequence", move |_, screen, _| {
            let ms = |name: &str| screen.get_f64(name).unwrap_or(f64::NAN);
            poster.log_at(
                LogLevel::Info,
                &format!(
                    "frame-probe output={} seq={} presented_us={} interval_us={} draw_us={} missed={}",
                    screen.id().0,
                    ms("frame_sequence"),
                    (ms("frame_last_presented_ms") * 1000.0).round(),
                    (ms("frame_last_interval_ms") * 1000.0).round(),
                    (ms("frame_last_draw_ms") * 1000.0).round(),
                    u8::from(screen.get_bool("frame_last_missed").unwrap_or(false)),
                ),
            );
        })?;
    Ok(())
}
