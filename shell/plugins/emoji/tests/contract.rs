//! Contract tests of the emoji picker: its card against Gnoblin's test compositor.
//!
//! They assert what pixels cannot show: where the card goes and how big it is, that it takes the keyboard and gives it back, the
//! compositor-side motion with its curve and length, that a choice is kept, announced, typed and closes the card, that Escape in the
//! tone row closes the row and not the card, that a card on a flat renderer plays no motion, and that nothing is written to the
//! picture while the card is idle.
#[path = "../../../host/tests/support/mod.rs"]
mod support;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use bingux_shell_emoji::catalogue::Catalogue;
use bingux_shell_emoji::model::Picker;
use bingux_shell_emoji::store::Store;
use bingux_shell_emoji::surface::{Core, Outside};
use bingux_shell_host::stage::Stage;
use bingux_shell_host::{Caps, Chores, Nid, OutputInfo};
use gnoblin_tree_client::tree_mirror::{MirrorValue, TxOp};
use support::{GPU_KINDS, Rig, SOFTWARE_KINDS};

const ONE: u64 = 30;

#[derive(Default)]
struct Told {
    chosen: Vec<String>,
    /// What keeping a choice says: an error when it could not be kept.
    typing: Option<String>,
    /// The choice that waits for the shortcut, and what each press of it typed.
    staged: Option<String>,
    inserted: Vec<String>,
    panels: Vec<bool>,
    warnings: Vec<String>,
}

struct Listener(Rc<RefCell<Told>>);

impl Outside for Listener {
    fn chosen(&self, emoji: &str) -> Result<(), String> {
        let mut told = self.0.borrow_mut();
        told.chosen.push(emoji.to_owned());
        let kept = told.typing.clone().map_or(Ok(()), Err);
        if kept.is_ok() {
            told.staged = Some(emoji.to_owned());
        }
        kept
    }

    fn insert_staged(&self) -> bool {
        let mut told = self.0.borrow_mut();
        let Some(emoji) = told.staged.take() else {
            return false;
        };
        told.inserted.push(emoji);
        true
    }

    fn panel(&self, open: bool) {
        self.0.borrow_mut().panels.push(open);
    }

    fn warn(&self, text: &str) {
        self.0.borrow_mut().warnings.push(text.to_owned());
    }
}

struct Setup {
    rig: Rig,
    core: Rc<Core>,
    told: Rc<RefCell<Told>>,
    state: std::path::PathBuf,
    /// The outputs the picker is told of, which a test may change, and how many times it was asked for them.
    outputs: Rc<RefCell<Vec<OutputInfo>>>,
    reads: Rc<Cell<usize>>,
}

fn caps(kinds: &[&str]) -> Caps {
    let has = |name: &str| kinds.contains(&name);
    Caps {
        shadow: has("shadow"),
        inset_shadow: has("inset-shadow"),
        border: has("border"),
        background: has("background"),
        program: has("program"),
        reduced_motion: false,
    }
}

fn setup(kinds: &[&str], name: &str) -> Setup {
    let mut rig = Rig::with_kinds(&[(ONE, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)], kinds);
    let outputs = Rc::new(RefCell::new(rig.stage().outputs().expect("the outputs")));
    let reads: Rc<Cell<usize>> = Rc::default();
    let state = std::env::temp_dir().join(format!(
        "bingux-emoji-contract-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&state);
    let told: Rc<RefCell<Told>> = Rc::default();
    let catalogue = Catalogue::bundled().expect("the catalogue loads");
    let kinds: Vec<String> = kinds.iter().map(|kind| (*kind).to_owned()).collect();
    let core = Core::new(
        rig.shell.handle(),
        Picker::new(Some(Rc::new(catalogue)), Vec::new(), 0),
        Some(Store::new(state.clone())),
        Chores::inline(),
        Box::new({
            let (outputs, reads) = (Rc::clone(&outputs), Rc::clone(&reads));
            move || {
                reads.set(reads.get() + 1);
                outputs.borrow().clone()
            }
        }),
        Box::new(move || {
            let names: Vec<&str> = kinds.iter().map(String::as_str).collect();
            caps(&names)
        }),
        Box::new(Listener(Rc::clone(&told))),
    );
    rig.start();
    rig.turn();
    Setup {
        rig,
        core,
        told,
        state,
        outputs,
        reads,
    }
}

/// The node of the card that was opened last.
fn open_card(rig: &Rig) -> Nid {
    let id = *rig.shell.open_popups().last().expect("a card is open");
    rig.shell.popup_node(id).expect("the card has a node")
}

fn timed(rig: &Rig, node: Nid, key: &str) -> Vec<(Vec<f64>, f64)> {
    rig.comp
        .ops()
        .into_iter()
        .filter_map(|op| match op {
            TxOp::Set {
                node: n,
                key: k,
                value,
                seconds: Some(seconds),
                ..
            } if n == node.0 && k == key => {
                let to = match value {
                    MirrorValue::Double(to) => vec![to],
                    MirrorValue::List(list) => list,
                    other => panic!("{other:?}"),
                };
                Some((to, seconds))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn the_card_opens_at_740_215_on_a_1080p_output_and_takes_the_keyboard() {
    let mut s = setup(&GPU_KINDS, "place");
    assert!(!s.core.is_open());
    s.core.open();
    s.rig.turn();
    assert!(s.core.is_open());
    let card = open_card(&s.rig);
    assert_eq!(
        s.rig.stage().focus(),
        Some(card),
        "the card has the keyboard"
    );
    // The card sits in its popup's frame, which carries the place: the card sits half the frame's band below the frame's top.
    let frame = s.rig.comp.parent_of(card.0).expect("the card's frame");
    let place = |key: &str| {
        let own = |id: u64| match s.rig.comp.value(id, key) {
            Some(MirrorValue::Double(value)) => value,
            None => 0.0,
            other => panic!("{key} of node {id} is {other:?}"),
        };
        own(frame) + own(card.0)
    };
    assert_eq!(place("x"), 740.0);
    assert_eq!(place("y"), 215.0);
    assert_eq!(
        s.rig.comp.value(card.0, "width"),
        Some(MirrorValue::Double(440.0))
    );
    assert_eq!(
        s.rig.comp.value(card.0, "height"),
        Some(MirrorValue::Double(408.0))
    );
    assert_eq!(s.told.borrow().panels, [true]);
    assert!(s.rig.warnings().is_empty(), "{:?}", s.rig.warnings());
    let _ = std::fs::remove_dir_all(&s.state);
}

#[test]
fn it_fades_in_over_160_ms_from_a_scale_of_0_9_and_fades_out_over_120_ms_without_scaling() {
    let mut s = setup(&GPU_KINDS, "motion");
    s.core.open();
    s.rig.turn();
    let card = open_card(&s.rig);
    let fades = timed(&s.rig, card, "opacity");
    assert!(
        fades
            .iter()
            .any(|(to, seconds)| to == &[1.0] && (*seconds - 0.16).abs() < 1e-9),
        "an opacity to 1 over 160 ms: {fades:?}"
    );
    let scales = timed(&s.rig, card, "scale");
    assert!(
        scales
            .iter()
            .any(|(to, seconds)| to == &[1.0, 1.0, 1.0] && (*seconds - 0.16).abs() < 1e-9),
        "a scale to 1 over 160 ms: {scales:?}"
    );
    s.rig.advance(Duration::from_millis(400));
    s.core.close();
    s.rig.turn();
    let fades = timed(&s.rig, card, "opacity");
    assert!(
        fades
            .iter()
            .any(|(to, seconds)| to == &[0.0] && (*seconds - 0.12).abs() < 1e-9),
        "an opacity to 0 over 120 ms: {fades:?}"
    );
    let scales_after = timed(&s.rig, card, "scale").len();
    assert_eq!(scales_after, scales.len(), "no scale on the way out");
    let _ = std::fs::remove_dir_all(&s.state);
}

#[test]
fn a_flat_renderer_plays_no_motion() {
    let mut s = setup(&SOFTWARE_KINDS, "flat");
    s.core.open();
    s.rig.turn();
    let card = open_card(&s.rig);
    assert!(timed(&s.rig, card, "opacity").is_empty());
    assert!(timed(&s.rig, card, "scale").is_empty());
    let _ = std::fs::remove_dir_all(&s.state);
}

#[test]
fn the_shortcut_toggles_and_escape_closes() {
    let mut s = setup(&GPU_KINDS, "toggle");
    s.core.toggle();
    s.rig.turn();
    assert!(s.core.is_open());
    s.core.toggle();
    s.rig.advance(Duration::from_millis(400));
    assert!(!s.core.is_open());
    s.core.toggle();
    s.rig.turn();
    let card = open_card(&s.rig);
    s.rig.comp.key(card.0, "Escape", "", true);
    s.rig.comp.key(card.0, "Escape", "", false);
    s.rig.advance(Duration::from_millis(400));
    s.rig.advance(Duration::from_millis(400));
    assert!(!s.core.is_open());
    assert!(
        !s.rig.comp.exists(card.0),
        "the card is gone after its fade"
    );
    assert_eq!(s.told.borrow().panels, [true, false, true, false]);
    let _ = std::fs::remove_dir_all(&s.state);
}

#[test]
fn a_choice_is_kept_announced_and_typed_and_closes_the_card() {
    let mut s = setup(&GPU_KINDS, "choose");
    s.core.open();
    s.rig.turn();
    let card = open_card(&s.rig);
    s.rig.comp.key(card.0, "Right", "", true);
    s.rig.comp.key(card.0, "Right", "", false);
    s.rig.comp.key(card.0, "Return", "", true);
    s.rig.comp.key(card.0, "Return", "", false);
    s.rig.advance(Duration::from_millis(400));
    assert_eq!(s.told.borrow().chosen, ["😃"]);
    assert!(
        !s.core.is_open(),
        "the card closes so the keyboard is back in the app when the text is typed"
    );
    let kept = Store::new(s.state.clone()).load_recent();
    assert_eq!(kept, ["😃"], "the recents are on disk");
    assert!(s.told.borrow().warnings.is_empty());
    assert!(
        s.told.borrow().inserted.is_empty(),
        "nothing is typed until the shortcut is pressed again"
    );
    let _ = std::fs::remove_dir_all(&s.state);
}

#[test]
fn the_shortcut_after_a_choice_types_it_and_does_not_open_the_card() {
    // `EmojiPicker.qml:225-231,371-373`: choose hides the card; the next `Super+.` inserts the staged emoji, the one after opens.
    let mut s = setup(&GPU_KINDS, "staged");
    s.core.open();
    s.rig.turn();
    let card = open_card(&s.rig);
    s.rig.comp.key(card.0, "Return", "", true);
    s.rig.comp.key(card.0, "Return", "", false);
    s.rig.advance(Duration::from_millis(400));
    assert!(!s.core.is_open());
    s.core.toggle();
    s.rig.advance(Duration::from_millis(100));
    assert_eq!(s.told.borrow().inserted, ["😀"], "the choice is typed");
    assert!(!s.core.is_open(), "the card stays away");
    s.core.toggle();
    s.rig.advance(Duration::from_millis(100));
    assert!(
        s.core.is_open(),
        "with nothing waiting the shortcut opens it"
    );
    let _ = std::fs::remove_dir_all(&s.state);
}

#[test]
fn a_typing_program_that_cannot_start_leaves_the_card_up_with_the_reason_in_the_footer() {
    let mut s = setup(&GPU_KINDS, "no-typing");
    s.told.borrow_mut().typing =
        Some("Could not insert: the typing program did not start.".to_owned());
    s.core.open();
    s.rig.turn();
    let card = open_card(&s.rig);
    s.rig.comp.key(card.0, "Return", "", true);
    s.rig.comp.key(card.0, "Return", "", false);
    s.rig.advance(Duration::from_millis(400));
    assert!(
        s.core.is_open(),
        "the QML's failed insertion leaves the picker up"
    );
    assert_eq!(
        s.core.picker().error(),
        "Could not insert: the typing program did not start."
    );
    let _ = std::fs::remove_dir_all(&s.state);
}

#[test]
fn escape_in_the_tone_row_closes_the_row_and_the_card_stays() {
    let mut s = setup(&GPU_KINDS, "tones");
    s.core.open();
    s.rig.turn();
    let card = open_card(&s.rig);
    for key in ["Tab", "Return"] {
        s.rig.comp.key(card.0, key, "", true);
        s.rig.comp.key(card.0, key, "", false);
    }
    s.rig.turn();
    assert!(s.core.picker().tone_open());
    s.rig.comp.key(card.0, "Escape", "", true);
    s.rig.comp.key(card.0, "Escape", "", false);
    s.rig.advance(Duration::from_millis(400));
    assert!(!s.core.picker().tone_open());
    assert!(s.core.is_open(), "the card stays");
    let _ = std::fs::remove_dir_all(&s.state);
}

#[test]
fn an_idle_card_writes_no_pixels() {
    let mut s = setup(&GPU_KINDS, "idle");
    s.core.open();
    s.rig.advance(Duration::from_millis(600));
    let card = open_card(&s.rig);
    let before = s.rig.stage().picture_writes(card);
    assert!(before > 0, "the first frame was written");
    for _ in 0..5 {
        s.rig.advance(Duration::from_millis(200));
    }
    assert_eq!(s.rig.stage().picture_writes(card), before);
    let _ = std::fs::remove_dir_all(&s.state);
}

#[test]
fn the_outputs_are_read_when_the_card_opens_and_when_they_change_and_not_on_every_look() {
    let mut s = setup(&GPU_KINDS, "outputs");
    let idle = s.reads.get();
    s.core.open();
    s.rig.advance(Duration::from_millis(600));
    let opened = s.reads.get();
    assert_eq!(opened, idle + 1, "one read for the opening");
    let before = s.core.rect().expect("the card is up");
    for _ in 0..20 {
        s.core.rect();
    }
    assert_eq!(
        s.reads.get(),
        opened,
        "asking where the card is reads nothing"
    );
    s.outputs.borrow_mut()[0].x += 100.0;
    assert_eq!(
        s.core.rect().expect("the card is up").x,
        before.x,
        "a change nobody announced is not looked for"
    );
    s.core.outputs_changed();
    assert_eq!(s.reads.get(), opened, "saying so reads nothing yet");
    assert_eq!(
        s.core.rect().expect("the card is up").x,
        before.x + 100.0,
        "the next look sees the change"
    );
    assert_eq!(s.reads.get(), opened + 1);
    s.core.close();
    s.rig.advance(Duration::from_millis(400));
    s.core.open();
    s.rig.advance(Duration::from_millis(600));
    assert_eq!(
        s.reads.get(),
        opened + 2,
        "each opening reads them again, without being told of a change"
    );
    let _ = std::fs::remove_dir_all(&s.state);
}
