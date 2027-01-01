//! What writing the keyboard state does to the layouts' menu while it is up (`InputSourceSelector.qml` binds its rows to the layouts
//! and closes its menu when the list goes empty).

use bingux_shell_host::LateWaker;
use bingux_shell_top_bar::config::Config;
use bingux_shell_top_bar::model::{BarMenu, Hub, Keyboard, Model, Panel};
use bingux_shell_top_bar::ui::menus::MenuKind;
use bingux_statusd_client::input::Source;
use bingux_ui::desktop::AnchorRect;
use bingux_ui::embed::view::WritableUtils;

fn source(id: &str) -> Source {
    Source {
        kind: "xkb".to_owned(),
        id: id.to_owned(),
        short_name: id.to_uppercase(),
        display_name: id.to_owned(),
    }
}

fn keyboard() -> Keyboard {
    Keyboard {
        available: true,
        sources: vec![source("us"), source("de"), source("fr")],
        current: Some(0),
        ..Keyboard::default()
    }
}

/// A hub whose layouts menu is up on `state`.
fn with_menu(state: Keyboard) -> Hub {
    let hub = Hub::new(Model::new(&Config::default()), LateWaker::new());
    let mut keyboard = hub.model.keyboard;
    keyboard.set(state.clone());
    let mut menus = hub.model.menus;
    let mut open = menus.peek().clone();
    open.serial = 1;
    open.open = Some(BarMenu {
        anchor: AnchorRect::default(),
        panel: Panel::Keyboard,
        kind: MenuKind::Keyboard(state),
    });
    menus.set(open);
    hub
}

fn shown(hub: &Hub) -> Option<Keyboard> {
    match hub.model.menus.peek().open.as_ref().map(|menu| &menu.kind) {
        Some(MenuKind::Keyboard(keyboard)) => Some(keyboard.clone()),
        _ => None,
    }
}

#[test]
fn a_row_lit_by_the_cycle_asks_the_open_menu_again_from_the_new_state() {
    let hub = with_menu(keyboard());
    hub.set_keyboard(Keyboard {
        selected: Some(1),
        cycling: true,
        ..keyboard()
    });
    assert_eq!(
        hub.model.menus.peek().serial,
        2,
        "the menu is asked for again"
    );
    assert_eq!(shown(&hub).expect("still up").selected, Some(1));
    assert!(shown(&hub).expect("still up").cycling);
}

#[test]
fn a_call_that_goes_out_changes_nothing_the_menu_shows() {
    let hub = with_menu(keyboard());
    hub.set_keyboard(Keyboard {
        busy: true,
        ..keyboard()
    });
    assert_eq!(
        hub.model.menus.peek().serial,
        1,
        "the menu is not asked for again"
    );
    assert!(
        shown(&hub).expect("still up").busy,
        "what it holds is kept current"
    );
}

#[test]
fn a_failed_call_asks_the_menu_again_with_the_line_of_the_failure() {
    let hub = with_menu(keyboard());
    hub.set_keyboard(Keyboard {
        error: true,
        ..keyboard()
    });
    assert_eq!(hub.model.menus.peek().serial, 2);
    assert!(shown(&hub).expect("still up").error);
}

#[test]
fn a_list_that_goes_empty_closes_the_menu() {
    let hub = with_menu(keyboard());
    hub.set_keyboard(Keyboard {
        sources: Vec::new(),
        current: None,
        ..keyboard()
    });
    assert!(shown(&hub).is_none(), "nothing is left to choose");
    assert!(
        hub.model.keyboard.peek().available,
        "the selector is still drawn, as `--`"
    );
}

#[test]
fn a_menu_of_another_control_is_left_as_it_is() {
    let hub = Hub::new(Model::new(&Config::default()), LateWaker::new());
    hub.set_keyboard(keyboard());
    assert_eq!(hub.model.menus.peek().serial, 0);
    assert_eq!(hub.model.keyboard.peek().sources.len(), 3);
}

#[test]
fn a_seat_that_lists_no_layout_still_has_a_selector_at_least_32_px_wide() {
    use bingux_shell_top_bar::model::{Capture, Indicators, Privacy};
    use bingux_shell_top_bar::ui::widths;
    let empty = Keyboard {
        available: true,
        ..Keyboard::default()
    };
    let drawn = widths::right(
        &Indicators::default(),
        &empty,
        &[],
        &Privacy::default(),
        &Capture::default(),
        "",
        0,
        None,
    );
    let width = drawn.keyboard.expect("drawn as `--`");
    assert!(width >= 32.0, "{width}");
    assert_eq!(width, f64::from(widths::keyboard(&empty)));
    let unread = widths::right(
        &Indicators::default(),
        &Keyboard::default(),
        &[],
        &Privacy::default(),
        &Capture::default(),
        "",
        0,
        None,
    );
    assert!(
        unread.keyboard.is_none(),
        "a seat that could not be read has no selector"
    );
}
