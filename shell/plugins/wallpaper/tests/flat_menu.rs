//! The desktop menu on a renderer with no `program` effects (the software renderer): the card takes the flat palette, draws no
//! blur and does not fade, as the QML's does under software rendering (`Theme.flatSurfaces`, `reducedMotion`).
//!
//! This is a test binary of its own because a renderer that cannot blur makes the plugin ask bingux-ui, once and for the whole
//! process, for opaque surfaces; the tests of `contract.rs` draw the translucent card and must not share the process.
#[path = "../../../host/tests/support/mod.rs"]
mod support;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use bingux_shell_host::Nid;
use bingux_shell_wallpaper::menu::Launcher;
use bingux_shell_wallpaper::stage::Ticket;
use bingux_shell_wallpaper::surface::Backend;
use bingux_shell_wallpaper::{Env, Wallpaper};
use gnoblin_tree_client::tree_mirror::{MirrorValue, TxOp};
use support::Rig;

const ONE: u64 = 30;

struct NoDecodes;

impl Backend for NoDecodes {
    fn decode(&self, _ticket: Ticket, _path: PathBuf) {}
}

#[derive(Default)]
struct Launches {
    started: RefCell<Vec<Vec<String>>>,
}

impl Launcher for Launches {
    fn found(&self, _program: &str) -> bool {
        true
    }

    fn start(&self, command: &[String]) -> Result<(), String> {
        self.started.borrow_mut().push(command.to_vec());
        Ok(())
    }

    fn report(&self, _title: &str, _detail: &str) {}

    fn warn(&self, _message: &str) {}
}

fn software_rig() -> (Rig, Rc<Launches>) {
    let mut rig = Rig::with_kinds(
        &[(ONE, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)],
        &support::SOFTWARE_KINDS,
    );
    let launches = Rc::new(Launches::default());
    let env = Env {
        continuing: false,
        reduced_motion: false,
        settings: "bingux-settings".to_owned(),
    };
    Wallpaper::new(&env, Rc::new(NoDecodes), launches.clone(), None).install(&mut rig.shell);
    rig.start();
    rig.turn();
    (rig, launches)
}

fn open_menu(rig: &mut Rig) -> Nid {
    let desktop = rig.node("bingux-wallpaper desktop DP-1");
    rig.comp.pointer(desktop.0, "press", 700.0, 500.0, 0x111);
    for _ in 0..8 {
        rig.advance(Duration::from_millis(50));
    }
    let popups = rig.shell.open_popups();
    assert_eq!(popups.len(), 1, "the menu is up");
    rig.shell.popup_node(popups[0]).expect("the card's node")
}

fn effects_of(rig: &Rig, node: Nid) -> Vec<String> {
    match rig.comp.value(node.0, "effects") {
        Some(MirrorValue::Effects(list)) => list.iter().map(|fx| fx.kind.clone()).collect(),
        None => Vec::new(),
        other => panic!("effects are {other:?}"),
    }
}

/// The last picture written to `node`: its width, height and premultiplied rows.
fn last_picture(rig: &Rig, node: Nid) -> (u32, u32, Vec<u8>) {
    let bytes = rig
        .comp
        .ops()
        .into_iter()
        .rev()
        .find_map(|op| match op {
            TxOp::Set {
                node: n,
                key,
                value: MirrorValue::Bytes(bytes),
                ..
            } if n == node.0 && key == "pixels" => Some(bytes),
            _ => None,
        })
        .expect("a picture was written to the card");
    let word = |at: usize| u32::from_le_bytes(bytes[at * 4..at * 4 + 4].try_into().expect("four"));
    let header = 4 + word(3) as usize * 4;
    (word(1), word(2), bytes[header * 4..].to_vec())
}

#[test]
fn on_a_renderer_with_no_programs_the_card_is_opaque_has_no_blur_and_appears_at_once() {
    let (mut rig, _) = software_rig();
    let card = open_menu(&mut rig);
    assert_eq!(
        effects_of(&rig, card),
        ["border", "border"],
        "no blur: the renderer has no program effect, and nothing is sent that it would have to skip"
    );
    assert_eq!(rig.comp.number(card.0, "corner_radius"), 20.0);
    let fades = rig.comp.ops().into_iter().any(|op| {
        matches!(op, TxOp::Set { node, key, seconds: Some(_), .. } if node == card.0 && key == "opacity")
    });
    assert!(!fades, "motion is off with software rendering");
    let zooms =
        rig.comp.ops().into_iter().any(
            |op| matches!(op, TxOp::Set { node, key, .. } if node == card.0 && key == "scale"),
        );
    assert!(!zooms, "and so is the zoom");

    let (width, _, bytes) = last_picture(&rig, card);
    let at = ((87 * width + 4) * 4) as usize;
    assert_eq!(
        bytes[at + 3],
        255,
        "the fill is composed over the opaque backdrop the QML names for it, not translucent"
    );
    assert_eq!(rig.warnings(), Vec::<String>::new());
}

#[test]
fn the_arrow_keys_and_enter_work_on_the_flat_card_too() {
    let (mut rig, launches) = software_rig();
    let card = open_menu(&mut rig);
    for key in ["Down", "Down", "Down", "Return"] {
        rig.comp.key(card.0, key, "", true);
        rig.comp.key(card.0, key, "", false);
        for _ in 0..4 {
            rig.advance(Duration::from_millis(50));
        }
    }
    assert_eq!(
        *launches.started.borrow(),
        vec![vec!["bingux-settings".to_owned(), "display".to_owned()]],
        "the third row is Display Settings"
    );
    assert!(rig.shell.open_popups().is_empty());
}
