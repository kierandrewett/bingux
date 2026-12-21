//! The wallpaper of one output: two layers, the picture on show and the one that fades in, and what moves between them.
//!
//! This is the state machine of `Wallpaper.qml`, without the toolkit. A layer holds the picture of one source. One layer is the
//! front, which is on show; a new source is loaded into the other, the back, and when it is ready it is revealed over the front:
//!
//! - **First show** of an output (and not in a continued session): the layer zooms from 1.06 to 1 over 1100 ms while it fades in
//!   over 900 ms, both along an out-cubic curve.
//! - **A change** fades the new layer in over 600 ms (the 1100 ms of the zoom is still the time the reveal takes, for a zoom
//!   from 1 to 1). The old layer stays fully opaque beneath until the reveal ends, so no frame shows the backdrop.
//! - **A change during a reveal** waits for it: the latest source is loaded when the reveal ends. A reveal is never cut short.
//! - **No source** clears both layers at once, with no fade.
//! - Under reduced motion every duration is 0, and the picture is in place at once.
//!
//! The machine does no work itself. Each call returns the [`Op`]s the caller applies: write a node property, play a motion,
//! decode a file. Time is whatever the caller says it is, so the tests run the whole of it with a clock of their own.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bingux_shell_host::Nid;

use crate::decode::Decoded;

/// The scale a first show starts at (`Wallpaper.qml:81`).
pub const FIRST_SCALE: f64 = 1.06;
/// How long the first reveal fades in (`Wallpaper.qml:166`).
pub const FIRST_FADE: Duration = Duration::from_millis(900);
/// How long a later reveal fades in (`Wallpaper.qml:166`).
pub const CHANGE_FADE: Duration = Duration::from_millis(600);
/// How long a reveal takes in all, and how long the first one zooms (`Wallpaper.qml:173`).
pub const REVEAL: Duration = Duration::from_millis(1100);

/// A picture that is wanted: its place, and a number that says which of the pictures asked for this is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wanted {
    /// Changes whenever the path does.
    pub id: u64,
    /// The file.
    pub path: PathBuf,
}

/// What a decode was asked for, and who is waiting for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ticket {
    /// The output.
    pub output: Nid,
    /// The layer, 0 or 1.
    pub layer: usize,
    /// The [`Wanted::id`] it is for.
    pub wanted: u64,
    /// The size in pixels it was asked at.
    pub pixels: (u32, u32),
    /// Tells two requests of one layer apart.
    pub serial: u64,
}

/// The nodes of a layer's surface on the output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Nodes {
    /// What its motion is played on.
    pub layer: Nid,
    /// What is raised to put the layer over the other.
    pub frame: Nid,
}

/// What the caller does for the machine.
#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    /// Decode `path` at `ticket.pixels` and answer with [`Stage::decoded`].
    Decode(Ticket, PathBuf),
    /// Put a layer's frame over the other layer's.
    Raise(Nid),
    /// Write a layer's opacity at once.
    Opacity(Nid, f64),
    /// Write a layer's scale at once.
    Scale(Nid, f64),
    /// Fade a layer from where it is to opaque over `seconds`, out cubic.
    Fade(Nid, f64),
    /// Zoom a layer from `from` to 1 over `seconds`, out cubic.
    Zoom(Nid, f64, f64),
}

/// How a layer's source is getting on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// No source.
    Null,
    /// The picture is being decoded.
    Loading,
    /// The picture is there.
    Ready,
    /// The picture could not be made.
    Error,
}

/// One of the two layers.
#[derive(Debug)]
pub struct Layer {
    /// What it holds.
    pub wanted: Option<Wanted>,
    /// How it is getting on.
    pub status: Status,
    /// The picture, at the size of the output in pixels, when it has one.
    pub picture: Option<Arc<Decoded>>,
    /// Counts the changes of `picture`, so a tile can tell it must draw again.
    pub version: u64,
    request: Option<Ticket>,
    nodes: Option<Nodes>,
    /// The version of `picture` every tile of the layer has drawn and written.
    painted: u64,
    /// The layer is decoded and wanted on show, and waits for its tiles to be drawn since this time.
    awaiting: Option<Instant>,
}

impl Layer {
    fn new() -> Self {
        Self {
            wanted: None,
            status: Status::Null,
            picture: None,
            version: 0,
            request: None,
            nodes: None,
            painted: 0,
            awaiting: None,
        }
    }

    fn holds(&self, id: u64) -> bool {
        self.wanted.as_ref().is_some_and(|wanted| wanted.id == id)
    }

    fn empty(&mut self) {
        self.wanted = None;
        self.status = Status::Null;
        self.request = None;
        if self.picture.take().is_some() {
            self.version += 1;
        }
    }
}

struct Reveal {
    ends: Instant,
}

/// What the wallpaper's behaviour depends on besides the pictures.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Settings {
    /// The session continues one that already showed the picture (the greeter's blurred copy is under it): no zoom.
    pub continuing: bool,
    /// Every duration is 0.
    pub reduced: bool,
}

/// The wallpaper of one output.
pub struct Stage {
    output: Nid,
    settings: Settings,
    layers: [Layer; 2],
    front: usize,
    first_show: bool,
    reveal: Option<Reveal>,
    wanted: Option<Wanted>,
    /// Whether the preferences were read, so that `wanted` says what is wanted and not only that nothing was asked for yet.
    read: bool,
    pixels: Option<(u32, u32)>,
    serial: u64,
    ops: Vec<Op>,
    /// Whether a reveal waits until every tile of the layer has drawn its picture (see [`Stage::painted`]).
    gated: bool,
}

impl Stage {
    /// The wallpaper of `output`, with nothing on it.
    pub fn new(output: Nid, settings: Settings) -> Self {
        Self {
            output,
            settings,
            layers: [Layer::new(), Layer::new()],
            front: 0,
            first_show: true,
            reveal: None,
            wanted: None,
            read: false,
            pixels: None,
            serial: 0,
            ops: Vec::new(),
            gated: false,
        }
    }

    /// Makes a reveal wait until the tiles of the new picture are all drawn: a picture of many tiles is written over several
    /// turns, and a layer that faded in meanwhile would show some tiles of the new picture beside tiles of an older one.
    pub fn set_gated(&mut self, gated: bool) {
        self.gated = gated;
    }

    /// The longest a reveal waits for the tiles to be drawn before it goes on anyway.
    const PAINT_WAIT: Duration = Duration::from_secs(2);

    /// Every tile of `layer` has drawn (and the host has written) `version` of its picture: a reveal waiting for it starts.
    pub fn painted(&mut self, layer: usize, version: u64, now: Instant) {
        if version < self.layers[layer].version {
            return;
        }
        self.layers[layer].painted = version;
        if self.layers[layer].awaiting.take().is_some() {
            self.reveal_when_painted(layer, now);
        }
    }

    /// Reveals `layer` if it is still what is wanted, on the back, with no reveal running.
    fn reveal_when_painted(&mut self, layer: usize, now: Instant) {
        let wanted = self.wanted.as_ref().map(|wanted| wanted.id);
        if self.reveal.is_none()
            && layer == 1 - self.front
            && wanted.is_some_and(|id| self.layers[layer].holds(id))
            && self.layers[layer].status == Status::Ready
        {
            self.show(layer, now);
        }
    }

    /// Reveals the ready `layer` now, or when its tiles have drawn it when the stage is gated.
    fn reveal(&mut self, layer: usize, now: Instant) {
        let layer_state = &mut self.layers[layer];
        if self.gated && layer_state.nodes.is_some() && layer_state.painted != layer_state.version {
            layer_state.awaiting.get_or_insert(now);
        } else {
            self.show(layer, now);
        }
    }

    /// The layers, for the tiles that draw them and for the tests.
    pub fn layer(&self, index: usize) -> &Layer {
        &self.layers[index]
    }

    /// The index of the layer on show.
    pub fn front(&self) -> usize {
        self.front
    }

    /// Whether a reveal is running.
    pub fn revealing(&self) -> bool {
        self.reveal.is_some()
    }

    /// The size of the output in pixels, once a tile has said it.
    pub fn pixels(&self) -> Option<(u32, u32)> {
        self.pixels
    }

    /// What the settings are now.
    pub fn settings(&self) -> Settings {
        self.settings
    }

    /// Changes the settings (the compositor's motion setting is read when the first tile is sized).
    pub fn set_settings(&mut self, settings: Settings) {
        self.settings = settings;
    }

    /// The ops the last calls made, taken.
    pub fn take_ops(&mut self) -> Vec<Op> {
        std::mem::take(&mut self.ops)
    }

    /// When the machine next needs a turn without anything arriving: the end of the reveal.
    pub fn next_due(&self) -> Option<Instant> {
        self.reveal.as_ref().map(|reveal| reveal.ends)
    }

    /// Says where a layer's surface is on the output. The nodes start where the layer is: on show and opaque, or hidden.
    pub fn set_nodes(&mut self, layer: usize, nodes: Nodes) {
        self.layers[layer].nodes = Some(nodes);
        let shown = layer == self.front && self.layers[layer].picture.is_some();
        self.ops
            .push(Op::Opacity(nodes.layer, if shown { 1.0 } else { 0.0 }));
        self.ops.push(Op::Scale(nodes.layer, 1.0));
    }

    /// Whether the output shows what is wanted and has nothing left to show: the preferences were read, the output's size is
    /// known, no reveal runs, and the wanted picture is on a layer, or could not be made (a picture that never loads holds
    /// nothing up). With no picture wanted it is settled as soon as that is known.
    pub fn settled(&self) -> bool {
        if !self.read
            || self.pixels.is_none()
            || self.reveal.is_some()
            || self.layers.iter().any(|layer| layer.awaiting.is_some())
        {
            return false;
        }
        let Some(wanted) = &self.wanted else {
            return true;
        };
        self.layers.iter().any(|layer| {
            layer.holds(wanted.id) && matches!(layer.status, Status::Ready | Status::Error)
        })
    }

    /// The picture to show changed: a path, or none (`None` clears both layers at once).
    pub fn set_wanted(&mut self, wanted: Option<Wanted>, now: Instant) {
        self.read = true;
        self.wanted = wanted;
        self.load(now);
    }

    /// The output's size in pixels, which is the size every picture is decoded at, changed. A picture on a layer is decoded
    /// again at the new size and stays as it is until the new one arrives.
    pub fn set_pixels(&mut self, pixels: (u32, u32), now: Instant) {
        if self.pixels == Some(pixels) {
            return;
        }
        self.pixels = Some(pixels);
        for layer in 0..2 {
            let holds = matches!(self.layers[layer].status, Status::Ready | Status::Loading);
            if holds {
                self.request(layer);
            }
        }
        self.load(now);
    }

    /// A decode finished. An answer to a request that has been replaced is dropped.
    pub fn decoded(&mut self, ticket: Ticket, result: Result<Arc<Decoded>, String>, now: Instant) {
        let layer = &mut self.layers[ticket.layer];
        if layer.request != Some(ticket) {
            return;
        }
        layer.request = None;
        match result {
            Ok(picture) => {
                layer.picture = Some(picture);
                layer.version += 1;
                layer.status = Status::Ready;
                let back = 1 - self.front;
                let wanted = self.wanted.as_ref().map(|wanted| wanted.id);
                if self.reveal.is_none()
                    && ticket.layer == back
                    && wanted.is_some_and(|id| self.layers[back].holds(id))
                {
                    self.reveal(back, now);
                }
            }
            Err(_) => layer.status = Status::Error,
        }
    }

    /// Ends the reveal when its time has come.
    pub fn advance(&mut self, now: Instant) {
        for layer in 0..2 {
            if self.layers[layer]
                .awaiting
                .is_some_and(|since| now.saturating_duration_since(since) >= Self::PAINT_WAIT)
            {
                self.layers[layer].awaiting = None;
                self.reveal_when_painted(layer, now);
            }
        }
        if self
            .reveal
            .as_ref()
            .is_some_and(|reveal| now >= reveal.ends)
        {
            self.finish(now);
        }
    }

    /// `Wallpaper.qml`'s `load()`: bring the back layer to the wanted source and reveal it when it is ready.
    fn load(&mut self, now: Instant) {
        let Some(wanted) = self.wanted.clone() else {
            self.clear();
            return;
        };
        if self.pixels.is_none() || self.reveal.is_some() {
            return;
        }
        let front = &self.layers[self.front];
        if front.holds(wanted.id) && front.status != Status::Null {
            return;
        }
        let back = 1 - self.front;
        if !self.layers[back].holds(wanted.id) {
            self.layers[back].empty();
            self.layers[back].wanted = Some(wanted);
            self.layers[back].status = Status::Loading;
            self.request(back);
        }
        if self.layers[back].status == Status::Ready {
            self.reveal(back, now);
        }
    }

    /// Asks for the picture of `layer` at the output's size.
    fn request(&mut self, layer: usize) {
        let (Some(pixels), Some(wanted)) = (self.pixels, self.layers[layer].wanted.clone()) else {
            return;
        };
        self.serial += 1;
        let ticket = Ticket {
            output: self.output,
            layer,
            wanted: wanted.id,
            pixels,
            serial: self.serial,
        };
        self.layers[layer].request = Some(ticket);
        self.ops.push(Op::Decode(ticket, wanted.path));
    }

    /// No source: both layers go clear at once and the reveal stops.
    fn clear(&mut self) {
        self.reveal = None;
        for layer in &mut self.layers {
            layer.empty();
            if let Some(nodes) = layer.nodes {
                self.ops.push(Op::Opacity(nodes.layer, 0.0));
                self.ops.push(Op::Scale(nodes.layer, 1.0));
            }
        }
    }

    /// Reveals `layer`, which is ready, over the one on show.
    fn show(&mut self, layer: usize, now: Instant) {
        let first = self.first_show && !self.settings.continuing;
        self.first_show = false;
        self.front = layer;
        if let Some(nodes) = self.layers[layer].nodes {
            self.ops.push(Op::Raise(nodes.frame));
            if self.settings.reduced {
                self.ops.push(Op::Scale(nodes.layer, 1.0));
                self.ops.push(Op::Opacity(nodes.layer, 1.0));
            } else {
                let fade = if first { FIRST_FADE } else { CHANGE_FADE };
                self.ops.push(Op::Opacity(nodes.layer, 0.0));
                self.ops.push(Op::Fade(nodes.layer, fade.as_secs_f64()));
                if first {
                    self.ops
                        .push(Op::Zoom(nodes.layer, FIRST_SCALE, REVEAL.as_secs_f64()));
                } else {
                    self.ops.push(Op::Scale(nodes.layer, 1.0));
                }
            }
        }
        let duration = if self.settings.reduced {
            Duration::ZERO
        } else {
            REVEAL
        };
        self.reveal = Some(Reveal {
            ends: now + duration,
        });
        if self.settings.reduced {
            self.finish(now);
        }
    }

    /// The reveal ended: the old layer goes clear, and what is still wanted is loaded.
    fn finish(&mut self, now: Instant) {
        self.reveal = None;
        let old = 1 - self.front;
        if let Some(nodes) = self.layers[old].nodes {
            self.ops.push(Op::Opacity(nodes.layer, 0.0));
        }
        let wanted = self.wanted.as_ref().map(|wanted| wanted.id);
        if !wanted.is_some_and(|id| self.layers[old].holds(id)) {
            self.layers[old].empty();
        }
        self.load(now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OUTPUT: Nid = Nid(7);
    const PIXELS: (u32, u32) = (1920, 1080);

    fn nodes(layer: u64) -> Nodes {
        Nodes {
            layer: Nid(100 + layer),
            frame: Nid(200 + layer),
        }
    }

    fn wanted(id: u64) -> Option<Wanted> {
        Some(Wanted {
            id,
            path: PathBuf::from(format!("/pictures/{id}.png")),
        })
    }

    fn picture() -> Arc<Decoded> {
        Arc::new(Decoded {
            width: 1,
            height: 1,
            rows: vec![0, 0, 0, 255],
        })
    }

    fn stage(settings: Settings) -> (Stage, Instant) {
        let mut stage = Stage::new(OUTPUT, settings);
        stage.set_nodes(0, nodes(0));
        stage.set_nodes(1, nodes(1));
        stage.set_pixels(PIXELS, Instant::now());
        stage.take_ops();
        (stage, Instant::now())
    }

    /// Answers every decode the machine asked for, and returns what the answers made it do.
    fn answer(stage: &mut Stage, now: Instant) -> Vec<Op> {
        for op in stage.take_ops() {
            if let Op::Decode(ticket, _) = op {
                stage.decoded(ticket, Ok(picture()), now);
            }
        }
        stage.take_ops()
    }

    #[test]
    fn the_first_show_zooms_from_1_06_and_fades_in_over_900_ms() {
        let (mut stage, now) = stage(Settings::default());
        stage.set_wanted(wanted(1), now);
        let asked = stage.take_ops();
        assert!(matches!(asked.as_slice(), [Op::Decode(ticket, path)]
            if ticket.layer == 1 && ticket.pixels == PIXELS && path == &PathBuf::from("/pictures/1.png")));
        let [Op::Decode(ticket, _)] = asked.as_slice() else {
            unreachable!()
        };
        stage.decoded(*ticket, Ok(picture()), now);
        assert_eq!(
            stage.take_ops(),
            vec![
                Op::Raise(nodes(1).frame),
                Op::Opacity(nodes(1).layer, 0.0),
                Op::Fade(nodes(1).layer, 0.9),
                Op::Zoom(nodes(1).layer, 1.06, 1.1),
            ]
        );
        assert_eq!(stage.front(), 1);
        assert!(stage.revealing());
        assert_eq!(stage.next_due(), Some(now + REVEAL));
    }

    #[test]
    fn nothing_is_settled_until_the_preferences_are_read_and_the_output_has_a_size() {
        let mut stage = Stage::new(OUTPUT, Settings::default());
        assert!(!stage.settled(), "the preferences are not read");
        stage.set_wanted(None, Instant::now());
        assert!(!stage.settled(), "the size is not known");
        stage.set_pixels(PIXELS, Instant::now());
        assert!(
            stage.settled(),
            "no picture is wanted: the compositor's background is the whole of it"
        );
    }

    #[test]
    fn a_picture_is_settled_when_its_reveal_has_ended_and_not_before() {
        let (mut stage, now) = stage(Settings::default());
        stage.set_wanted(wanted(1), now);
        assert!(!stage.settled(), "the picture is being decoded");
        answer(&mut stage, now);
        assert!(stage.revealing() && !stage.settled(), "it is fading in");
        stage.advance(now + REVEAL);
        assert!(stage.settled());
        // A change is not settled while it fades in, and is again after.
        stage.set_wanted(wanted(2), now + REVEAL);
        assert!(!stage.settled());
        answer(&mut stage, now + REVEAL);
        assert!(!stage.settled());
        stage.advance(now + REVEAL * 2);
        assert!(stage.settled());
    }

    #[test]
    fn a_picture_that_cannot_be_made_holds_nothing_up() {
        let (mut stage, now) = stage(Settings::default());
        stage.set_wanted(wanted(1), now);
        let ops = stage.take_ops();
        let [Op::Decode(ticket, _)] = ops.as_slice() else {
            panic!("one decode")
        };
        let ticket = *ticket;
        assert!(!stage.settled());
        stage.decoded(ticket, Err("not a picture".into()), now);
        assert!(stage.settled());
    }

    #[test]
    fn reduced_motion_is_settled_at_once() {
        let (mut stage, now) = stage(Settings {
            reduced: true,
            ..Settings::default()
        });
        stage.set_wanted(wanted(1), now);
        answer(&mut stage, now);
        assert!(stage.settled());
    }

    #[test]
    fn layers_take_turns_and_the_ops_of_a_change_are_a_plain_fade() {
        let (mut stage, now) = stage(Settings::default());
        stage.set_wanted(wanted(1), now);
        answer(&mut stage, now);
        stage.advance(now + REVEAL);
        stage.take_ops();

        let later = now + Duration::from_secs(10);
        stage.set_wanted(wanted(2), later);
        let ops = stage.take_ops();
        let [Op::Decode(ticket, _)] = ops.as_slice() else {
            panic!("one decode");
        };
        assert_eq!(
            ticket.layer, 0,
            "the back layer is the one that was front before the first show"
        );
        stage.decoded(*ticket, Ok(picture()), later);
        assert_eq!(
            stage.take_ops(),
            vec![
                Op::Raise(nodes(0).frame),
                Op::Opacity(nodes(0).layer, 0.0),
                Op::Fade(nodes(0).layer, 0.6),
                Op::Scale(nodes(0).layer, 1.0),
            ]
        );
        assert_eq!(
            stage.layer(1).status,
            Status::Ready,
            "the old picture stays beneath, opaque"
        );
        stage.advance(later + REVEAL);
        assert_eq!(stage.take_ops(), vec![Op::Opacity(nodes(1).layer, 0.0)]);
        assert_eq!(
            stage.layer(1).status,
            Status::Null,
            "and is let go when the reveal ends"
        );
    }

    #[test]
    fn a_change_during_a_reveal_waits_for_it_and_the_latest_wins() {
        let (mut stage, now) = stage(Settings::default());
        stage.set_wanted(wanted(1), now);
        answer(&mut stage, now);
        stage.take_ops();
        assert!(stage.revealing());

        let during = now + Duration::from_millis(300);
        stage.set_wanted(wanted(2), during);
        stage.set_wanted(wanted(3), during);
        assert!(
            stage.take_ops().is_empty(),
            "nothing is asked of a layer in the middle of a fade"
        );

        stage.advance(now + REVEAL);
        let ops = stage.take_ops();
        let asked: Vec<&Ticket> = ops
            .iter()
            .filter_map(|op| match op {
                Op::Decode(ticket, _) => Some(ticket),
                _ => None,
            })
            .collect();
        assert_eq!(asked.len(), 1);
        assert_eq!(asked[0].wanted, 3, "only the last choice is loaded");
    }

    #[test]
    fn the_old_layer_is_not_cleared_while_it_holds_what_is_wanted_again() {
        let (mut stage, now) = stage(Settings::default());
        stage.set_wanted(wanted(1), now);
        answer(&mut stage, now);
        stage.take_ops();
        // Back to the first picture while the first is still fading in.
        stage.set_wanted(wanted(2), now);
        stage.set_wanted(wanted(1), now);
        stage.advance(now + REVEAL);
        assert!(
            stage
                .take_ops()
                .iter()
                .all(|op| !matches!(op, Op::Decode(..))),
            "the front already shows it: nothing is decoded"
        );
        assert_eq!(
            stage.layer(stage.front()).wanted.as_ref().map(|w| w.id),
            Some(1)
        );
    }

    #[test]
    fn no_picture_clears_both_layers_at_once_and_stops_the_reveal() {
        let (mut stage, now) = stage(Settings::default());
        stage.set_wanted(wanted(1), now);
        answer(&mut stage, now);
        stage.take_ops();
        stage.set_wanted(None, now + Duration::from_millis(100));
        assert!(!stage.revealing());
        assert_eq!(
            stage.take_ops(),
            vec![
                Op::Opacity(nodes(0).layer, 0.0),
                Op::Scale(nodes(0).layer, 1.0),
                Op::Opacity(nodes(1).layer, 0.0),
                Op::Scale(nodes(1).layer, 1.0),
            ]
        );
        assert!(stage.layer(0).picture.is_none() && stage.layer(1).picture.is_none());
        assert_eq!(stage.layer(1).status, Status::Null);
    }

    #[test]
    fn a_picture_that_cannot_be_made_leaves_the_one_on_show_and_a_later_one_still_loads() {
        let (mut stage, now) = stage(Settings::default());
        stage.set_wanted(wanted(1), now);
        answer(&mut stage, now);
        stage.advance(now + REVEAL);
        stage.take_ops();

        let later = now + Duration::from_secs(5);
        stage.set_wanted(wanted(2), later);
        let ops = stage.take_ops();
        let [Op::Decode(ticket, _)] = ops.as_slice() else {
            panic!("one decode");
        };
        stage.decoded(*ticket, Err("unreadable".to_owned()), later);
        assert!(stage.take_ops().is_empty(), "no reveal, no motion");
        assert_eq!(
            stage.layer(stage.front()).status,
            Status::Ready,
            "the old picture stays"
        );
        assert_eq!(stage.layer(1 - stage.front()).status, Status::Error);

        stage.set_wanted(wanted(3), later);
        assert!(
            stage
                .take_ops()
                .iter()
                .any(|op| matches!(op, Op::Decode(t, _) if t.wanted == 3)),
            "the failure does not stop the next choice"
        );
    }

    #[test]
    fn an_answer_to_a_replaced_request_is_dropped() {
        let (mut stage, now) = stage(Settings::default());
        stage.set_wanted(wanted(1), now);
        let ops = stage.take_ops();
        let [Op::Decode(first, _)] = ops.as_slice() else {
            panic!("one decode");
        };
        let first = *first;
        // The output changed size before the first answer: the layer asked again.
        stage.set_pixels((2560, 1440), now);
        let again = stage.take_ops();
        assert!(
            matches!(again.as_slice(), [Op::Decode(second, _)] if second.pixels == (2560, 1440))
        );
        stage.decoded(first, Ok(picture()), now);
        assert!(
            stage.take_ops().is_empty() && !stage.revealing(),
            "the old size is stale"
        );
    }

    #[test]
    fn a_new_size_decodes_the_pictures_again_and_keeps_showing_the_old_one_until_then() {
        let (mut stage, now) = stage(Settings::default());
        stage.set_wanted(wanted(1), now);
        answer(&mut stage, now);
        stage.advance(now + REVEAL);
        stage.take_ops();
        let version = stage.layer(stage.front()).version;
        stage.set_pixels((3840, 2160), now + Duration::from_secs(9));
        let ops = stage.take_ops();
        assert!(matches!(ops.as_slice(), [Op::Decode(ticket, _)] if ticket.pixels == (3840, 2160)));
        assert!(stage.layer(stage.front()).picture.is_some());
        assert_eq!(stage.layer(stage.front()).version, version);
        assert!(
            !stage.revealing(),
            "a new size is not a new picture: no fade"
        );
    }

    #[test]
    fn a_continued_session_fades_in_without_the_zoom() {
        let (mut stage, now) = stage(Settings {
            continuing: true,
            reduced: false,
        });
        stage.set_wanted(wanted(1), now);
        let ops = answer(&mut stage, now);
        assert_eq!(
            ops,
            vec![
                Op::Raise(nodes(1).frame),
                Op::Opacity(nodes(1).layer, 0.0),
                Op::Fade(nodes(1).layer, 0.6),
                Op::Scale(nodes(1).layer, 1.0),
            ]
        );
    }

    #[test]
    fn reduced_motion_puts_the_picture_in_place_at_once() {
        let (mut stage, now) = stage(Settings {
            continuing: false,
            reduced: true,
        });
        stage.set_wanted(wanted(1), now);
        let ops = answer(&mut stage, now);
        assert_eq!(
            ops,
            vec![
                Op::Raise(nodes(1).frame),
                Op::Scale(nodes(1).layer, 1.0),
                Op::Opacity(nodes(1).layer, 1.0),
                Op::Opacity(nodes(0).layer, 0.0),
            ]
        );
        assert!(!stage.revealing());
        assert_eq!(stage.next_due(), None);
    }

    #[test]
    fn only_the_first_show_of_an_output_zooms() {
        let (mut stage, now) = stage(Settings::default());
        stage.set_wanted(wanted(1), now);
        answer(&mut stage, now);
        stage.advance(now + REVEAL);
        stage.set_wanted(None, now + REVEAL);
        stage.take_ops();
        stage.set_wanted(wanted(2), now + REVEAL * 2);
        let ops = answer(&mut stage, now + REVEAL * 2);
        assert!(
            ops.iter().any(|op| matches!(op, Op::Fade(..)))
                && ops.iter().all(|op| !matches!(op, Op::Zoom(..))),
            "a clear in between does not give the zoom back: {ops:?}"
        );
    }
}
