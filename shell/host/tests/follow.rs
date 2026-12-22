//! The surfaces follow the desktop's colour scheme and accent while they run: a change of either reaches every root of the
//! plugin, the surfaces on every output and the popups they opened, with no restart.
//!
//! The desktop is a source of the test's own, which it changes and then says so ([`Follow::changed`]); the listeners of the
//! real one (`gsettings monitor`, the portal) are the session test's (`tests/desktop/session/test_host_hello.py`).
#![cfg(feature = "embed")]
#![allow(clippy::type_complexity)]
mod support;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bingux_shell_host::embed::{EmbedContent, EmbedPopups};
use bingux_shell_host::follow::{Source, start_with};
use bingux_shell_host::{
    Anchor, Attach, Band, Caps, Content, Cursor, Damage, Edge, Frame, Input, Look, Nid,
    PopupMotion, Size, SurfaceSpec, Waker,
};
use bingux_ui::embed::view::{ChildrenExt, Component, ContainerSizeExt, IntoElement, rect};
use bingux_ui::embed::{Appearance, Scheme};
use bingux_ui::prelude::{hstack, menu_button, menu_item, use_tokens};
use bingux_ui::style::{Paint, S1, Tw, bg, p};
use bingux_ui::theme::Tokens;
use support::Rig;

const DP1: u64 = 30;
const HDMI: u64 = 31;

/// What a content last painted, as a test reads it.
#[derive(Default)]
struct Painted {
    width: u32,
    rows: Vec<u8>,
}

impl Painted {
    /// The pixel at (`x`, `y`), the scale being 1.
    fn at(&self, x: u32, y: u32) -> [u8; 3] {
        let at = ((y * self.width + x) * 4) as usize;
        [self.rows[at], self.rows[at + 1], self.rows[at + 2]]
    }

    /// The colour most of the picture is.
    fn dominant(&self) -> [u8; 3] {
        let mut counts = std::collections::HashMap::new();
        for pixel in self.rows.as_chunks::<4>().0 {
            if pixel[3] == 255 {
                *counts
                    .entry([pixel[0], pixel[1], pixel[2]])
                    .or_insert(0usize) += 1;
            }
        }
        counts
            .into_iter()
            .max_by_key(|(_, count)| *count)
            .map(|(colour, _)| colour)
            .expect("an opaque pixel")
    }
}

/// A content that passes everything to the one it wraps and keeps what it painted.
struct Spy {
    inner: Box<dyn Content>,
    painted: Rc<RefCell<Painted>>,
}

impl Content for Spy {
    fn resize(&mut self, width: f64, height: f64, scale: f64, caps: &Caps) {
        self.inner.resize(width, height, scale, caps);
    }

    fn input(&mut self, input: &Input) {
        self.inner.input(input);
    }

    fn tick(&mut self, now: Instant) {
        self.inner.tick(now);
    }

    fn next_frame_due(&self) -> Option<Instant> {
        self.inner.next_frame_due()
    }

    fn render(&mut self, frame: &mut Frame) -> Damage {
        let damage = self.inner.render(frame);
        if !damage.is_empty() {
            let mut painted = self.painted.borrow_mut();
            painted.width = frame.width();
            painted.rows = frame.rows().to_vec();
        }
        damage
    }

    fn cursor(&self) -> Cursor {
        self.inner.cursor()
    }

    fn label(&self) -> String {
        self.inner.label()
    }

    fn motion_ended(&mut self, property: &str, completed: bool) {
        self.inner.motion_ended(property, completed);
    }

    fn attached(&mut self, attach: &Attach) {
        self.inner.attached(attach);
    }

    fn set_waker(&mut self, waker: Waker) {
        self.inner.set_waker(waker);
    }

    fn wants_keyboard(&self) -> bool {
        self.inner.wants_keyboard()
    }
}

/// A look that says in its corner radius which appearance it was worked out for: 6 for the dark scheme and 14 for the light one, and
/// one more for the red accent.
fn probe_look(appearance: &Appearance, _caps: &Caps) -> Look {
    let scheme = if appearance.scheme == Scheme::PreferLight {
        14.0
    } else {
        6.0
    };
    Look {
        radius: scheme + f64::from(u8::from(appearance.accent == "red")),
        ..Look::default()
    }
}

/// A bar: the page's background with one menu button.
#[derive(Clone, PartialEq)]
struct Bar;

impl Component for Bar {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        hstack(S1)
            .expanded()
            .tw(&tokens, &[bg(Paint::Bg), p(S1)])
            .child(rect().child(menu_button(
                "Menu",
                vec![menu_item("One", |_| {}), menu_item("Two", |_| {})],
            )))
    }
}

/// A strip in the accent.
#[derive(Clone, PartialEq)]
struct Strip;

impl Component for Strip {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        rect().expanded().tw(&tokens, &[bg(Paint::Accent)])
    }
}

/// What the test sees of the shell it built.
struct World {
    rig: Rig,
    /// Every bar's picture, by output.
    bars: Vec<(Nid, Rc<RefCell<Painted>>)>,
    /// Every strip's picture, by output.
    strips: Vec<Rc<RefCell<Painted>>>,
    /// The menu's picture, once it is open.
    menu: Rc<RefCell<Painted>>,
    /// The backend of each bar, to ask what it holds open.
    backends: Vec<EmbedPopups>,
    desktop: Arc<Mutex<Appearance>>,
    follow: bingux_shell_host::follow::Follow,
}

fn world() -> World {
    let mut rig = Rig::new(&[
        (DP1, "DP-1", (0.0, 0.0, 400.0, 300.0), 1.0),
        (HDMI, "HDMI-A-1", (400.0, 0.0, 400.0, 300.0), 1.0),
    ]);
    // The desktop starts as the shell's defaults: dark, blue.
    let desktop = Arc::new(Mutex::new(Appearance {
        scheme: Scheme::PreferDark,
        accent: "blue".to_owned(),
        ..Appearance::default()
    }));
    let source = Arc::clone(&desktop);
    let follow = start_with(
        rig.shell.waker(),
        Source {
            read: Box::new(move || source.lock().expect("the desktop").clone()),
            listen: Box::new(|_| None),
        },
    );
    let bars: Rc<RefCell<Vec<(Nid, Rc<RefCell<Painted>>)>>> = Rc::default();
    let strips: Rc<RefCell<Vec<Rc<RefCell<Painted>>>>> = Rc::default();
    let menu: Rc<RefCell<Painted>> = Rc::default();
    let backends: Rc<RefCell<Vec<EmbedPopups>>> = Rc::default();

    let mut bar = SurfaceSpec::new(
        "bar",
        Band::Top,
        Anchor::TOP_BAR,
        Size {
            width: 0,
            height: 32,
        },
    );
    bar.exclusive = Some(Edge::Top);
    let (made, shown, kept) = (Rc::clone(&bars), Rc::clone(&menu), Rc::clone(&backends));
    rig.shell.add_surface(
        bar,
        Box::new(move |attach: &Attach| {
            let popups = EmbedPopups::new(
                attach.handle.clone(),
                probe_look,
                Some(PopupMotion {
                    seconds: 0.0,
                    curve: bingux_shell_host::Curve::Linear,
                    slide: 0.0,
                    close: None,
                }),
            );
            let shown = Rc::clone(&shown);
            popups.set_wrap(move |inner| {
                Box::new(Spy {
                    inner,
                    painted: Rc::clone(&shown),
                })
            });
            let mut content = EmbedContent::new(
                || Bar,
                (attach.output.width as f32, 32.0),
                attach.output.scale,
                Appearance::default(),
            );
            popups.bind(content.id(), attach);
            content
                .root_mut()
                .set_popup_backend(Rc::new(popups.clone()));
            content.tidy(&popups);
            content.follow_look(probe_look);
            content.attached(attach);
            kept.borrow_mut().push(popups.clone());
            let painted: Rc<RefCell<Painted>> = Rc::default();
            made.borrow_mut().push((attach.node, Rc::clone(&painted)));
            Box::new(Spy {
                inner: Box::new(content),
                painted,
            })
        }),
    );
    let mut strip = SurfaceSpec::new(
        "strip",
        Band::Bottom,
        Anchor::BOTTOM_BAR,
        Size {
            width: 0,
            height: 24,
        },
    );
    strip.exclusive = Some(Edge::Bottom);
    let made = Rc::clone(&strips);
    rig.shell.add_surface(
        strip,
        Box::new(move |attach: &Attach| {
            let content = EmbedContent::new(
                || Strip,
                (attach.output.width as f32, 24.0),
                attach.output.scale,
                Appearance::default(),
            );
            let painted: Rc<RefCell<Painted>> = Rc::default();
            made.borrow_mut().push(Rc::clone(&painted));
            Box::new(Spy {
                inner: Box::new(content),
                painted,
            })
        }),
    );
    rig.start();
    rig.turn();
    let bars = bars.borrow().clone();
    let strips = strips.borrow().clone();
    let backends = backends.borrow().clone();
    World {
        rig,
        bars,
        strips,
        menu,
        backends,
        desktop,
        follow,
    }
}

impl World {
    /// Takes turns until `done` holds, or fails after a few seconds: the reader is another thread.
    fn until(&mut self, what: &str, done: impl Fn(&World) -> bool) {
        let started = Instant::now();
        while !done(self) {
            assert!(
                started.elapsed() < Duration::from_secs(10),
                "{what} did not happen"
            );
            std::thread::sleep(Duration::from_millis(20));
            self.rig.advance(Duration::from_millis(20));
        }
    }

    /// The desktop asks for `scheme` and `accent`, and the follower is told.
    fn set_desktop(&self, scheme: Scheme, accent: &str) {
        {
            let mut desktop = self.desktop.lock().expect("the desktop");
            desktop.scheme = scheme;
            desktop.accent = accent.to_owned();
        }
        self.follow.changed();
    }
}

fn near(a: [u8; 3], b: [u8; 3]) -> bool {
    a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 2)
}

/// The colours the desktop's tokens give for a scheme and an accent: the page, the accent and the menu's card.
fn page(scheme: Scheme, accent: &str) -> ([u8; 3], [u8; 3], [u8; 3]) {
    let accent = bingux_ui::theme::accent_named(accent).expect("an accent");
    let tokens = Tokens::new(accent, scheme, false);
    let bytes = |colour| {
        let hex = bingux_ui::style::colour_to_hex(colour);
        let channel = |at: usize| u8::from_str_radix(&hex[at..at + 2], 16).expect("a hex colour");
        [channel(1), channel(3), channel(5)]
    };
    (
        bytes(tokens.bg),
        bytes(tokens.accent),
        bytes(tokens.popover),
    )
}

#[test]
fn a_change_of_scheme_and_accent_reaches_every_root_and_the_popup_that_is_open() {
    let mut world = world();
    assert_eq!(world.bars.len(), 2, "a bar on each output");
    assert_eq!(world.strips.len(), 2, "a strip on each output");
    let (bg, accent, popover) = page(Scheme::PreferDark, "blue");
    let bars = world.bars.clone();
    for (_, painted) in &bars {
        assert!(near(painted.borrow().at(390, 16), bg), "dark to begin with");
    }
    for painted in &world.strips {
        assert!(near(painted.borrow().at(200, 12), accent), "in blue");
    }

    // Open the menu of the first bar, so there is a popup to follow too.
    let (node, _) = world.bars[0].clone();
    world.rig.comp.pointer(node.0, "press", 40.0, 16.0, 0x110);
    world.rig.comp.pointer(node.0, "release", 40.0, 16.0, 0x110);
    world.until("the menu to be drawn", |world| {
        !world.menu.borrow().rows.is_empty()
    });
    assert!(near(world.menu.borrow().dominant(), popover), "a dark card");

    world.set_desktop(Scheme::PreferLight, "red");
    let (light_bg, red, light_popover) = page(Scheme::PreferLight, "red");
    assert_ne!(bg, light_bg);
    world.until("every surface to follow", |world| {
        world
            .bars
            .iter()
            .all(|(_, painted)| near(painted.borrow().at(390, 16), light_bg))
            && world
                .strips
                .iter()
                .all(|painted| near(painted.borrow().at(200, 12), red))
            && near(world.menu.borrow().dominant(), light_popover)
    });
    assert_eq!(world.rig.warnings(), Vec::<String>::new());

    // And back: a second change is followed as the first was.
    world.set_desktop(Scheme::PreferDark, "blue");
    world.until("every surface to follow back", |world| {
        world
            .bars
            .iter()
            .all(|(_, painted)| near(painted.borrow().at(390, 16), bg))
            && world
                .strips
                .iter()
                .all(|painted| near(painted.borrow().at(200, 12), accent))
            && near(world.menu.borrow().dominant(), popover)
    });
}

#[test]
fn a_root_made_after_a_change_starts_with_it() {
    let mut world = world();
    world.set_desktop(Scheme::PreferLight, "green");
    let (_, green, _) = page(Scheme::PreferLight, "green");
    world.until("the surfaces to follow", |world| {
        world
            .strips
            .iter()
            .all(|painted| near(painted.borrow().at(200, 12), green))
    });
    // A surface made now, for an output that has just appeared, asks for the shell's defaults, as a plugin does.
    let mut content = EmbedContent::new(|| Strip, (100.0, 24.0), 1.0, Appearance::default());
    content.resize(100.0, 24.0, 1.0, &Caps::default());
    content.tick(Instant::now());
    let mut frame = Frame::new(100, 24);
    let _ = content.render(&mut frame);
    let at = ((12 * 100 + 50) * 4) as usize;
    let first = [frame.rows()[at], frame.rows()[at + 1], frame.rows()[at + 2]];
    assert!(near(first, green), "its first frame is green: {first:?}");
}

/// The root that asked for a popup keeps a record of it until the popup is gone, however it went: a root that is told its menu
/// was dismissed by an outside click has no reason to call `close`, and a record that stayed would say the menu is open for
/// good (a dock reads it to know when to let go of the root).
#[test]
fn a_popup_the_user_dismissed_is_no_longer_held_open_by_its_backend() {
    let mut world = world();
    let (node, _) = world.bars[0].clone();
    world.rig.comp.pointer(node.0, "press", 40.0, 16.0, 0x110);
    world.rig.comp.pointer(node.0, "release", 40.0, 16.0, 0x110);
    world.until("the menu to be drawn", |world| {
        !world.menu.borrow().rows.is_empty()
    });
    assert_eq!(world.backends[0].open_count(), 1);

    // A press outside the card, on the catcher under it: the host dismisses the menu and closes its card.
    let catcher = world.rig.node("bingux-popups-catcher DP-1");
    world
        .rig
        .comp
        .pointer(catcher.0, "press", 390.0, 290.0, 0x110);
    world
        .rig
        .comp
        .pointer(catcher.0, "release", 390.0, 290.0, 0x110);
    world.until("the backend to let go of the menu", |world| {
        world.backends[0].open_count() == 0
    });
    assert_eq!(world.rig.warnings(), Vec::<String>::new());
}

#[test]
fn the_look_of_a_surface_and_of_an_open_popup_is_worked_out_again_when_the_appearance_changes() {
    let mut world = world();
    let (bar, _) = world.bars[0].clone();
    assert_eq!(
        world.rig.comp.number(bar.0, "corner_radius"),
        6.0,
        "the bar's look is the dark one to begin with"
    );
    world.rig.comp.pointer(bar.0, "press", 40.0, 16.0, 0x110);
    world.rig.comp.pointer(bar.0, "release", 40.0, 16.0, 0x110);
    world.until("the menu to be drawn", |world| {
        !world.menu.borrow().rows.is_empty()
    });
    let opened = world.rig.shell.open_popups();
    assert_eq!(opened.len(), 1, "the menu's card is the one popup");
    let popup = world.rig.node(&format!("bingux-popup#{}", opened[0].0));
    assert_eq!(world.rig.comp.number(popup.0, "corner_radius"), 6.0);

    world.set_desktop(Scheme::PreferLight, "red");
    world.until("the looks to follow", |world| {
        world.rig.comp.number(bar.0, "corner_radius") == 15.0
            && world.rig.comp.number(popup.0, "corner_radius") == 15.0
    });
    assert_eq!(world.rig.warnings(), Vec::<String>::new());

    world.set_desktop(Scheme::PreferDark, "blue");
    world.until("the looks to follow back", |world| {
        world.rig.comp.number(bar.0, "corner_radius") == 6.0
            && world.rig.comp.number(popup.0, "corner_radius") == 6.0
    });
}
