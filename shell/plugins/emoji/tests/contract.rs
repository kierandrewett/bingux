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
use bingux_shell_host::text_input::Caret;
use bingux_shell_host::{Caps, Chores, Nid, OutputInfo};
use gnoblin_tree_client::tree_mirror::{MirrorValue, TxOp};
use support::{GPU_KINDS, Rig, SOFTWARE_KINDS};

const ONE: u64 = 30;

/// The window the test's text field is in.
const EDITOR: u64 = 7;

#[derive(Default)]
struct Told {
    chosen: Vec<String>,
    /// What the compositor says of the keyboard: whether its window has an enabled text field, which window it is, and where the
    /// caret is.
    field: bool,
    window: Option<u64>,
    caret: Option<Caret>,
    /// What the compositor was asked to type, and the reason it gives for refusing when a test sets one.
    typed: Vec<String>,
    refusal: Option<String>,
    /// What the person was told of a choice that was not typed.
    failed: Vec<String>,
    panels: Vec<bool>,
    warnings: Vec<String>,
}

struct Listener(Rc<RefCell<Told>>);

impl Outside for Listener {
    fn chosen(&self, emoji: &str) {
        self.0.borrow_mut().chosen.push(emoji.to_owned());
    }

    fn caret(&self) -> Option<Caret> {
        self.0.borrow().caret
    }

    fn text_field(&self) -> bool {
        self.0.borrow().field
    }

    fn focused_window(&self) -> Option<u64> {
        self.0.borrow().window
    }

    fn commit(&self, text: &str, done: Box<dyn FnOnce(Result<(), String>)>) -> Result<(), String> {
        let refusal = {
            let mut told = self.0.borrow_mut();
            told.typed.push(text.to_owned());
            told.refusal.clone()
        };
        done(refusal.map_or(Ok(()), Err));
        Ok(())
    }

    fn failed(&self, reason: &str) {
        self.0.borrow_mut().failed.push(reason.to_owned());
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
        Rc::new(Listener(Rc::clone(&told))),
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
    let place = |key: &str| match s.rig.comp.value(card.0, key) {
        Some(MirrorValue::Double(value)) => value,
        other => panic!("{key} of {card:?} is {other:?}"),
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

/// Presses Right (one emoji along) and Return in the open card, which chooses the second emoji of the grid.
fn choose_second(s: &mut Setup) {
    let card = open_card(&s.rig);
    for key in ["Right", "Return"] {
        s.rig.comp.key(card.0, key, "", true);
        s.rig.comp.key(card.0, key, "", false);
    }
    s.rig.advance(Duration::from_millis(400));
}

/// The compositor's view once the card gave the keyboard back and the app enabled its field again.
fn field_is_back(s: &Setup, window: u64) {
    {
        let mut told = s.told.borrow_mut();
        told.window = Some(window);
        told.field = true;
    }
    s.core.text_field_changed();
}

#[test]
fn a_choice_is_kept_announced_and_closes_the_card_and_is_typed_when_the_field_is_back() {
    let mut s = setup(&GPU_KINDS, "choose");
    {
        let mut told = s.told.borrow_mut();
        told.field = true;
        told.window = Some(EDITOR);
    }
    s.core.open();
    s.rig.turn();
    // The card has the keyboard: the app's field is off and no window has it.
    {
        let mut told = s.told.borrow_mut();
        told.field = false;
        told.window = None;
    }
    choose_second(&mut s);
    assert_eq!(s.told.borrow().chosen, ["😃"]);
    assert!(
        !s.core.is_open(),
        "the card closes so the keyboard is back in the app when the text is typed"
    );
    assert!(s.core.is_typing(), "the choice waits for the field");
    assert!(
        s.told.borrow().typed.is_empty(),
        "nothing is typed before the field is back"
    );
    field_is_back(&s, EDITOR);
    assert_eq!(s.told.borrow().typed, ["😃"]);
    assert!(!s.core.is_typing());
    let kept = Store::new(s.state.clone()).load_recent();
    assert_eq!(kept, ["😃"], "the recents are on disk");
    assert!(s.told.borrow().warnings.is_empty());
    assert!(s.told.borrow().failed.is_empty());
    let _ = std::fs::remove_dir_all(&s.state);
}

#[test]
fn a_card_opened_with_no_text_field_has_nothing_to_type_into_and_says_so_when_a_choice_is_made() {
    let mut s = setup(&GPU_KINDS, "no-field");
    s.core.open();
    s.rig.turn();
    choose_second(&mut s);
    assert_eq!(
        s.told.borrow().chosen,
        ["😃"],
        "the choice is still announced"
    );
    assert!(!s.core.is_typing(), "there is no field to wait for");
    assert_eq!(
        s.told.borrow().failed,
        ["No text field has the keyboard: focus one and choose again."]
    );
    assert!(s.told.borrow().typed.is_empty());
    let _ = std::fs::remove_dir_all(&s.state);
}

#[test]
fn a_wait_for_the_field_ends_when_another_window_takes_the_keyboard() {
    let mut s = setup(&GPU_KINDS, "window-moved");
    {
        let mut told = s.told.borrow_mut();
        told.field = true;
        told.window = Some(EDITOR);
    }
    s.core.open();
    s.rig.turn();
    {
        let mut told = s.told.borrow_mut();
        told.field = false;
        told.window = None;
    }
    choose_second(&mut s);
    assert!(s.core.is_typing());
    // Another window gets the keyboard, and it has a field of its own: the choice is not typed there.
    s.told.borrow_mut().window = Some(EDITOR + 1);
    s.core.focus_changed();
    assert!(!s.core.is_typing());
    field_is_back(&s, EDITOR + 1);
    assert!(s.told.borrow().typed.is_empty());
    assert_eq!(
        s.told.borrow().failed,
        ["Another window took the keyboard: focus the text field and choose again."]
    );
    let _ = std::fs::remove_dir_all(&s.state);
}

/// A choice waits for a field with the card gone. Used by the tests of how that wait ends.
fn waiting(name: &str) -> Setup {
    let mut s = setup(&GPU_KINDS, name);
    {
        let mut told = s.told.borrow_mut();
        told.field = true;
        told.window = Some(EDITOR);
    }
    s.core.open();
    s.rig.turn();
    {
        let mut told = s.told.borrow_mut();
        told.field = false;
        told.window = None;
    }
    choose_second(&mut s);
    assert!(s.core.is_typing());
    s
}

#[test]
fn opening_the_card_again_ends_the_wait_of_the_choice_before() {
    let mut s = waiting("reopen");
    s.core.open();
    s.rig.turn();
    assert!(
        !s.core.is_typing(),
        "the new card is the person's last word"
    );
    field_is_back(&s, EDITOR);
    assert!(s.told.borrow().typed.is_empty());
    let _ = std::fs::remove_dir_all(&s.state);
}

/// The gap `design/surfaces/emoji.md` names (Gnoblin issue 934): the keyboard is back in the window the card opened over, which
/// has no field enabled, and the seat cannot say whether the window will enable one a round trip later or never. The choice keeps
/// waiting, and is typed if a field of that window is enabled afterwards. This pins what happens until the seat can say.
#[test]
fn a_window_that_has_the_keyboard_back_without_a_field_keeps_the_wait_until_the_seat_can_say_it_settled()
 {
    let mut s = waiting("gap");
    s.told.borrow_mut().window = Some(EDITOR);
    s.core.focus_changed();
    assert!(
        s.core.is_typing(),
        "the window is the one the card opened over: no event ends the wait"
    );
    assert!(s.told.borrow().failed.is_empty());
    field_is_back(&s, EDITOR);
    assert_eq!(s.told.borrow().typed, ["😃"]);
    let _ = std::fs::remove_dir_all(&s.state);
}

#[test]
fn the_card_opens_above_the_caret_of_the_text_field_and_the_status_says_so() {
    let mut s = setup(&GPU_KINDS, "caret");
    s.told.borrow_mut().caret = Some(Caret {
        x: 900.0,
        y: 600.0,
        width: 2.0,
        height: 18.0,
    });
    s.core.open();
    s.rig.turn();
    let card = open_card(&s.rig);
    let frame = s.rig.comp.parent_of(card.0).expect("the card's frame");
    let place = |key: &str| {
        let own = |id: u64| match s.rig.comp.value(id, key) {
            Some(MirrorValue::Double(value)) => value,
            None => 0.0,
            other => panic!("{key} of node {id} is {other:?}"),
        };
        own(frame) + own(card.0)
    };
    // 24 px left of the caret, and the card's bottom 12 px above the caret's line (408 high).
    assert_eq!(place("x"), 876.0);
    assert_eq!(place("y"), 180.0);
    let rect = s.core.rect().expect("the card's rectangle");
    assert_eq!((rect.x, rect.y), (876.0, 180.0));
    let caret = s.core.caret().expect("the caret that placed the card");
    assert_eq!((caret.x, caret.y, caret.height), (900.0, 600.0, 18.0));
    let _ = std::fs::remove_dir_all(&s.state);
}

#[test]
fn a_card_with_no_caret_goes_to_its_resting_place_and_says_it_has_none() {
    let mut s = setup(&GPU_KINDS, "no-caret");
    s.core.open();
    s.rig.turn();
    assert!(s.core.caret().is_none());
    let rect = s.core.rect().expect("the card's rectangle");
    assert_eq!((rect.x, rect.y), (740.0, 215.0));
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
    // A field that has the keyboard blinks its caret on the machine's clock for as long as it has it, which is a repaint by design:
    // a card with the keyboard in the field is idle only between two blinks, and which of the two a stretch of turns falls in depends
    // on how much real time they took. Tab moves the keyboard to the tone button and takes it from the field; the test then takes
    // turns until the card has nothing left to paint.
    s.rig.comp.key(card.0, "Tab", "", true);
    s.rig.comp.key(card.0, "Tab", "", false);
    assert!(
        s.rig.rest(Duration::from_secs(10)),
        "the card keeps asking for frames"
    );
    let before = s.rig.stage().picture_writes(card);
    assert!(before > 0, "the card painted its first frame");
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
