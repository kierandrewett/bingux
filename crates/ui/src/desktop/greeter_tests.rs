//! The login screen's pieces, rendered at 1x and 2x in the dark and the light GNOME colour scheme and the flat palette, with the
//! numbers of the QML they port read back from the layout and the frame (`auth/AuthButton.qml`, `auth/AuthProgress.qml`,
//! `auth/AccountPicker.qml`, `greeter/BsmPowerMenu.qml`, `greeter/BsmNetworkIndicator.qml`, `greeter/BsmGreeterScreen.qml`).
//!
//! Set `BINGUX_DESKTOP_SHOTS` to a directory and every frame is also written there.

use super::*;
use crate::style::desktop::{SessionLook, SessionPalette};

/// A stage-less size: what a screen of a layer surface fills.
const SCREEN: (f32, f32) = (1280.0, 720.0);

fn button_text() -> Element {
    session_button("Switch user", |()| {})
        .icon("avatar-default-symbolic")
        .into_element()
}

fn button_icon_only() -> Element {
    session_button("", |()| {})
        .icon("system-shutdown-symbolic")
        .name("Power options")
        .into_element()
}

/// `AuthButton.qml:7-53`: 32 px high, 16 px of padding either side of a 16 px icon, 6 px, and the label.
#[test]
fn a_session_button_is_32_high_and_its_content_plus_32_wide() {
    for (scheme, flat, scale) in LOOKS {
        let mut text = render(
            "session-button",
            button_text,
            (240.0, 64.0),
            scale,
            scheme,
            flat,
        );
        let tree = text.tree();
        let area = area_of(&tree, Some("SessionButton"), None);
        assert!(
            (area.height() - 32.0).abs() < 0.5,
            "height {}",
            area.height()
        );
        let label = area_of(&tree, None, Some("Switch user"));
        let expected = 16.0 + 6.0 + label.width() + 32.0;
        assert!(
            (area.width() - expected).abs() < 1.0,
            "width {} against {expected}",
            area.width()
        );
        text.show("text");

        let mut icon = render(
            "session-button",
            button_icon_only,
            (120.0, 64.0),
            scale,
            scheme,
            flat,
        );
        let tree = icon.tree();
        let area = area_of(&tree, Some("SessionButton"), None);
        assert!(
            (area.width() - 48.0).abs() < 0.5 && (area.height() - 32.0).abs() < 0.5,
            "an icon button is 48 by 32: {} by {}",
            area.width(),
            area.height()
        );
        icon.show("icon");
    }
}

/// `AuthButton.qml:23-26`: the tint is the glass at rest, white at 0.26 under the pointer and 0.34 while pressed.
#[test]
fn a_session_button_lights_under_the_pointer_and_lighter_still_when_pressed() {
    let mut shot = render(
        "session-button-states",
        button_text,
        (240.0, 64.0),
        1.0,
        Scheme::PreferDark,
        true,
    );
    let tokens = shot.tokens();
    let palette = SessionPalette::lock(&tokens);
    let stage = DeskPaint::Stage.color(&tokens);
    let tree = shot.tree();
    let area = area_of(&tree, Some("SessionButton"), None);
    // A point of the fill that is neither the icon nor the label: 6 px in from the left edge, in the middle.
    let (x, y) = (area.min_x() + 6.0, area.min_y() + area.height() / 2.0);
    assert_near("at rest", shot.at(x, y), over(palette.glass, stage), 3);
    shot.hover(area.min_x() + area.width() / 2.0, y);
    assert_near(
        "under the pointer",
        shot.at(x, y),
        over(Color::WHITE.with_af32(0.26), stage),
        3,
    );
    shot.press(area.min_x() + area.width() / 2.0, y);
    assert_near(
        "pressed",
        shot.at(x, y),
        over(Color::WHITE.with_af32(0.34), stage),
        3,
    );
}

fn network_wired() -> Element {
    session_network_pill(NetworkState::Wired).into_element()
}

/// `BsmNetworkIndicator.qml:22-23`: a 32 px pill.
#[test]
fn the_network_pill_is_32_square() {
    for (scheme, flat, scale) in LOOKS {
        let mut shot = render(
            "network-pill",
            network_wired,
            (96.0, 64.0),
            scale,
            scheme,
            flat,
        );
        let tree = shot.tree();
        let area = area_of(&tree, Some("SessionNetworkPill"), None);
        assert!(
            (area.width() - 32.0).abs() < 0.5 && (area.height() - 32.0).abs() < 0.5,
            "{} by {}",
            area.width(),
            area.height()
        );
        shot.show("wired");
    }
}

fn progress_view(percent: u32, failed: bool, indeterminate: bool) -> ProgressView {
    ProgressView {
        label: if failed {
            "The desktop did not draw its first frame".to_owned()
        } else {
            "Preparing displays".to_owned()
        },
        count: if indeterminate {
            String::new()
        } else {
            "1 of 2".to_owned()
        },
        percent,
        indeterminate,
        failed,
        detail: failed.then(|| "HDMI-A-1 did not accept the mode 3840x2160".to_owned()),
        actions: true,
    }
}

fn progress_at_45() -> Element {
    rect()
        .width(Size::px(480.0))
        .child(session_progress(progress_view(45, false, false), |_| {}))
        .into_element()
}

fn progress_failed() -> Element {
    rect()
        .width(Size::px(480.0))
        .child(session_progress(progress_view(45, true, false), |_| {}))
        .into_element()
}

/// `AuthProgress.qml:79-105`: a 6 px track, a fill of its fraction of the track, in the ink and in the danger ink on a failure.
#[test]
fn the_progress_fill_is_its_fraction_of_a_six_pixel_track() {
    for (scheme, flat, scale) in LOOKS {
        let mut shot = render(
            "progress",
            progress_at_45,
            (512.0, 120.0),
            scale,
            scheme,
            flat,
        );
        let tokens = shot.tokens();
        let palette = SessionPalette::lock(&tokens);
        let tree = shot.tree();
        let whole = area_of(&tree, Some("SessionProgress"), None);
        // The track is the second row: under the label row, 8 px of gap.
        let label = area_of(&tree, None, Some("Preparing displays"));
        let track_top = label.max_y() + 8.0;
        let y = track_top + 3.0;
        let fill = shot
            .bitmap()
            .extent(y, whole.min_x(), whole.max_x(), |pixel| {
                close(pixel, palette.ink, 6)
            });
        let (from, to) = fill.expect("the fill is drawn");
        let want = (whole.width() * 0.45).max(6.0);
        assert!(
            (to - from - want).abs() < 3.0,
            "the fill is {} wide, 45 % of {} is {want}",
            to - from,
            whole.width()
        );
        shot.show("45");

        let mut failed = render(
            "progress",
            progress_failed,
            (512.0, 160.0),
            scale,
            scheme,
            flat,
        );
        let tree = failed.tree();
        let title = area_of(
            &tree,
            None,
            Some("The desktop did not draw its first frame"),
        );
        let y = title.max_y() + 8.0 + 3.0;
        let danger = palette.danger;
        let whole = area_of(&tree, Some("SessionProgress"), None);
        let fill = failed
            .bitmap()
            .extent(y, whole.min_x(), whole.max_x(), |pixel| {
                close(pixel, danger, 6)
            });
        assert!(fill.is_some(), "a failed launch's fill is the danger ink");
        // The detail line, and the three failure buttons.
        let _ = area_of(
            &tree,
            None,
            Some("HDMI-A-1 did not accept the mode 3840x2160"),
        );
        let _ = area_of(&tree, None, Some("Retry"));
        let _ = area_of(&tree, None, Some("Back to accounts"));
        failed.show("failed");
    }
}

/// `AuthProgress.qml:130-143`: the activity pulse runs 1, 0.25, 1 over two half periods along InOutSine.
#[test]
fn the_activity_pulse_swings_between_one_and_a_quarter() {
    assert!((pulse_level(0.0) - 1.0).abs() < 1e-5);
    assert!((pulse_level(0.25) - 0.625).abs() < 1e-5);
    assert!((pulse_level(0.5) - 0.25).abs() < 1e-5);
    assert!((pulse_level(0.75) - 0.625).abs() < 1e-5);
    assert!((pulse_level(1.0) - 1.0).abs() < 1e-5);
    assert!((pulse_level(1.25) - pulse_level(0.25)).abs() < 1e-5);
}

fn account_rows() -> Vec<AccountRow> {
    let row =
        |uid: u32, name: &str, status: &str, running: bool, selectable: bool, selected: bool| {
            AccountRow {
                uid,
                name: name.to_owned(),
                picture: None,
                status: status.to_owned(),
                running,
                selectable,
                selected,
            }
        };
    vec![
        row(1000, "Alex Morgan", "Running, locked", true, true, true),
        row(1001, "Sam Rivera", "Not signed in", false, true, false),
        row(1002, "Robin Chen", "Not signed in", false, true, false),
        row(1003, "Dana Frost", "Unavailable", false, false, false),
    ]
}

fn sheet_open() -> Element {
    account_sheet(
        SheetView {
            open: true,
            rows: account_rows(),
        },
        |_| {},
    )
    .into_element()
}

/// `AccountPicker.qml:75-91`: the sheet is as wide as 440 allows, 24 px of handle over rows of 60, a margin of 4 % of the height
/// (20 at least) under it.
#[test]
fn the_account_sheet_is_440_wide_with_rows_of_60_over_a_handle_of_24() {
    for (scheme, flat, scale) in LOOKS {
        let mut shot = render_lock_bare("account-sheet", sheet_open, SCREEN, scale, scheme, flat);
        let tree = shot.tree();
        let rows: Vec<_> = tree
            .nodes
            .iter()
            .filter(|node| node.a11y.component.as_deref() == Some("SheetRow"))
            .filter_map(|node| node.area)
            .collect();
        assert_eq!(rows.len(), 4);
        for row in &rows {
            assert!(
                (row.height() - 60.0).abs() < 0.5,
                "a row is {} high",
                row.height()
            );
        }
        // Four rows end 16 px above the sheet's bottom, which is `margin` above the screen's: 720 * 0.04 = 29.
        let last = rows[3];
        let margin = (SCREEN.1 * 0.04_f32).round().max(20.0);
        let want_bottom = SCREEN.1 - margin - 16.0;
        assert!(
            (last.max_y() - want_bottom).abs() < 1.5,
            "the last row ends at {}, expected {want_bottom}",
            last.max_y()
        );
        let sheet_width = rows[0].width() + 16.0;
        assert!(
            (sheet_width - 440.0).abs() < 1.5,
            "the sheet is {sheet_width} wide"
        );
        let centre = rows[0].min_x() + rows[0].width() / 2.0;
        assert!(
            (centre - SCREEN.0 / 2.0).abs() < 1.5,
            "the sheet is centred: {centre}"
        );
        // The rows' names and what each account's session is doing.
        let _ = area_of(&tree, None, Some("Alex Morgan"));
        let _ = area_of(&tree, None, Some("Running, locked"));
        let _ = area_of(&tree, None, Some("Unavailable"));
        shot.show("open");
    }
}

/// `AccountPicker.qml:227-237`: the account the screen shows has a tick at the right end of its row, and no other row has one.
#[test]
fn the_selected_row_has_a_tick_at_its_right_end() {
    for (scheme, flat, scale) in LOOKS {
        let mut shot = render_lock_bare("account-sheet", sheet_open, SCREEN, scale, scheme, flat);
        let tree = shot.tree();
        let rows: Vec<_> = tree
            .nodes
            .iter()
            .filter(|node| node.a11y.component.as_deref() == Some("SheetRow"))
            .filter_map(|node| node.area)
            .collect();
        assert_eq!(rows.len(), 4);
        shot.show("tick");
        let bitmap = shot.bitmap();
        // The tick is 14 px wide, 12 px (the padding) from the row's right edge. It is what differs from the row's own fill in
        // that column of the row's middle.
        let has_tick = |row: &freya::torin::prelude::Area| {
            let from = row.max_x() - 12.0 - 14.0 - 2.0;
            let to = row.max_x() - 12.0 + 2.0;
            let middle = row.min_y() + row.height() / 2.0;
            let base = bitmap.pixel(
                ((to + 4.0) * scale).round() as usize,
                (middle * scale).round() as usize,
            );
            (-6..=6).any(|step| {
                bitmap
                    .extent(middle + step as f32, from, to, |pixel| {
                        !close(pixel, base, 40)
                    })
                    .is_some()
            })
        };
        let look = format!("{scheme:?}, flat {flat}, {scale}x");
        assert!(has_tick(&rows[0]), "the selected row has its tick ({look})");
        for row in &rows[1..] {
            assert!(!has_tick(row), "only the selected row has a tick ({look})");
        }
    }
}

fn sheet_closed() -> Element {
    account_sheet(
        SheetView {
            open: false,
            rows: account_rows(),
        },
        |_| {},
    )
    .into_element()
}

/// `AccountPicker.qml:31-37, 63-73`: a closed sheet draws nothing at all, so a press under it reaches what is there.
#[test]
fn a_closed_account_sheet_is_not_drawn() {
    let mut shot = render_lock_bare(
        "account-sheet",
        sheet_closed,
        SCREEN,
        1.0,
        Scheme::PreferDark,
        true,
    );
    let tree = shot.tree();
    assert!(
        !tree
            .nodes
            .iter()
            .any(|node| node.a11y.component.as_deref() == Some("SheetRow")),
        "no row of a closed sheet is in the tree"
    );
}

fn power_open() -> Element {
    power_panel(PowerView { open: true }, |_| {}).into_element()
}

/// `BsmPowerMenu.qml:69-77`: 232 wide, 20 from the right edge, 60 above the bottom; three rows of 36 inside 12 of padding.
#[test]
fn the_power_panel_is_232_wide_above_the_bottom_right_corner() {
    for (scheme, flat, scale) in LOOKS {
        let mut shot = render_lock_bare("power-panel", power_open, SCREEN, scale, scheme, flat);
        let tree = shot.tree();
        let rows: Vec<_> = tree
            .nodes
            .iter()
            .filter(|node| node.a11y.component.as_deref() == Some("PanelRow"))
            .filter_map(|node| node.area)
            .collect();
        assert_eq!(rows.len(), 3, "Suspend, Restart and Shut Down");
        for row in &rows {
            assert!(
                (row.height() - 36.0).abs() < 0.5,
                "a row is {} high",
                row.height()
            );
            assert!(
                (row.width() - 208.0).abs() < 1.0,
                "a row is {} wide",
                row.width()
            );
            assert!(
                (row.max_x() - (SCREEN.0 - 20.0 - 12.0)).abs() < 1.0,
                "right edge {}",
                row.max_x()
            );
        }
        // The last row ends 12 above the panel's bottom, which is 60 above the screen's.
        assert!(
            (rows[2].max_y() - (SCREEN.1 - 60.0 - 12.0)).abs() < 1.5,
            "the last row ends at {}",
            rows[2].max_y()
        );
        let _ = area_of(&tree, None, Some("Suspend"));
        let _ = area_of(&tree, None, Some("Restart"));
        let _ = area_of(&tree, None, Some("Shut down"));
        shot.show("open");
    }
}

/// `BsmPowerMenu.qml:119-162`: Restart asks first: the rows give way to the question, the warning, a confirming row and Cancel.
#[test]
fn restart_asks_before_it_is_sent() {
    let mut shot = render_lock_bare(
        "power-panel",
        power_open,
        SCREEN,
        1.0,
        Scheme::PreferDark,
        true,
    );
    let tree = shot.tree();
    let restart = area_of(&tree, None, Some("Restart"));
    let (x, y) = (
        restart.min_x() + restart.width() / 2.0,
        restart.min_y() + restart.height() / 2.0,
    );
    shot.press(x, y);
    shot.release(x, y);
    let tree = shot.tree();
    let _ = area_of(&tree, None, Some("Restart?"));
    let _ = area_of(
        &tree,
        None,
        Some("Everyone who is signed in will be signed out."),
    );
    let _ = area_of(&tree, None, Some("Cancel"));
    assert!(
        !tree
            .nodes
            .iter()
            .any(|node| node.text.as_deref() == Some("Suspend")),
        "the choices are replaced by the question"
    );
}

fn greeter_view(light: bool) -> GreeterView {
    GreeterView {
        look: SessionLook {
            light,
            accent: Some(Color::from_rgb(0x35, 0x84, 0xe4)),
            reduce_motion: false,
            wallpaper_shown: false,
        },
        screen: ScreenView {
            card: CardView {
                name: "Alex Morgan".to_owned(),
                picture: None,
                status: "Enter your password to sign in".to_owned(),
                error: false,
                field: FieldView {
                    prompt: "Password".to_owned(),
                    text: FieldText::Masked(0),
                    enabled: true,
                    focused: true,
                    submit_label: "Sign in".to_owned(),
                    backdrop: None,
                },
                retry: false,
                shakes: 0,
            },
            clock: ClockFace {
                date: "Sun 20 Dec".to_owned(),
                time: "5:44".to_owned(),
                period: Some("PM".to_owned()),
            },
            wallpaper: None,
            leaving: false,
        },
        interactive: true,
        dimmed: false,
        busy: None,
        show_form: true,
        progress: None,
        cancel: false,
        lead: Some(CornerLead::SwitchUser),
        network: Some(NetworkState::Wired),
        power_button: true,
        handle: false,
        sheet: SheetView {
            open: false,
            rows: account_rows(),
        },
        power: PowerView { open: false },
        focus_request: 0,
    }
}

fn greeter_dark() -> Element {
    greeter_screen(greeter_view(false), |_| {}).into_element()
}

fn greeter_light() -> Element {
    greeter_screen(greeter_view(true), |_| {}).into_element()
}

fn greeter_second_output() -> Element {
    let mut view = greeter_view(false);
    view.interactive = false;
    greeter_screen(view, |_| {}).into_element()
}

fn greeter_locked() -> Element {
    let mut view = greeter_view(false);
    view.lead = Some(CornerLead::BackTo("Alex Morgan".to_owned()));
    view.handle = true;
    greeter_screen(view, |_| {}).into_element()
}

/// `AuthScreen.qml:194-222`: the corner rows are 20 px in from the edges, the leading one holding Switch user and the trailing
/// one the network mark and the power button, 4 px apart.
#[test]
fn the_corner_rows_are_20_px_in_from_the_edges() {
    for (scheme, flat, scale) in LOOKS {
        let mut shot =
            render_lock_bare("greeter-corners", greeter_dark, SCREEN, scale, scheme, flat);
        let tree = shot.tree();
        let switch = area_of(&tree, Some("SessionButton"), None);
        assert!(
            (switch.min_x() - 20.0).abs() < 1.0,
            "left {}",
            switch.min_x()
        );
        assert!(
            (switch.max_y() - (SCREEN.1 - 20.0)).abs() < 1.0,
            "bottom {}",
            switch.max_y()
        );
        let pill = area_of(&tree, Some("SessionNetworkPill"), None);
        let buttons: Vec<_> = tree
            .nodes
            .iter()
            .filter(|node| node.a11y.component.as_deref() == Some("SessionButton"))
            .filter_map(|node| node.area)
            .collect();
        let power = buttons.last().expect("the power button");
        assert!(
            (power.max_x() - (SCREEN.0 - 20.0)).abs() < 1.0,
            "right {}",
            power.max_x()
        );
        assert!(
            (power.min_x() - pill.max_x() - 4.0).abs() < 1.0,
            "4 px between the mark and the button"
        );
        shot.show("idle");
    }
}

/// `AuthScreen.qml:200, 215`: an output that does not take input draws the clock, the avatar and the name and nothing else.
#[test]
fn a_second_output_shows_the_clock_the_avatar_and_the_name_only() {
    let mut shot = render_lock_bare(
        "greeter-second",
        greeter_second_output,
        SCREEN,
        1.0,
        Scheme::PreferDark,
        true,
    );
    let tree = shot.tree();
    let _ = area_of(&tree, None, Some("Alex Morgan"));
    let names: Vec<_> = tree
        .nodes
        .iter()
        .filter_map(|node| node.a11y.component.as_deref())
        .collect();
    for absent in [
        "SessionField",
        "SessionButton",
        "SessionNetworkPill",
        "AccountSheet",
        "PowerPanel",
    ] {
        assert!(
            !names.contains(&absent),
            "{absent} is not drawn on an output without input"
        );
    }
    assert!(
        !tree
            .nodes
            .iter()
            .any(|node| node.text.as_deref() == Some("Enter your password to sign in")),
        "no status line"
    );
}

/// `BsmGreeterScreen.qml:176-250`: the swipe area does not cover the corner buttons, so a
/// press on `Back to NAME` reaches the button on the locked screen.
#[test]
fn a_press_on_the_back_button_of_the_locked_screen_reaches_it() {
    thread_local! {
        static EVENTS: std::cell::RefCell<Vec<GreeterEvent>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    fn view() -> Element {
        let mut view = greeter_view(false);
        view.lead = Some(CornerLead::BackTo("Alex Morgan".to_owned()));
        view.handle = true;
        greeter_screen(view, |event: GreeterEvent| {
            EVENTS.with(|events| events.borrow_mut().push(event));
        })
        .into_element()
    }
    let mut shot = render_lock_bare(
        "greeter-locked",
        view,
        SCREEN,
        1.0,
        Scheme::PreferDark,
        true,
    );
    let tree = shot.tree();
    let back = area_of(&tree, Some("SessionButton"), None);
    // The button lies inside the 96 px strip along the bottom edge.
    assert!(
        back.min_y() > SCREEN.1 - 96.0,
        "the corner button is inside the swipe area"
    );
    let (x, y) = (
        back.min_x() + back.width() / 2.0,
        back.min_y() + back.height() / 2.0,
    );
    shot.press(x, y);
    shot.release(x, y);
    let got = EVENTS.with(|events| events.borrow().clone());
    assert!(
        got.contains(&GreeterEvent::BackToOwner),
        "a press on Back reached it: {got:?}"
    );
    assert!(
        !got.iter()
            .any(|event| matches!(event, GreeterEvent::Swipe(_))),
        "and it was not a swipe: {got:?}"
    );
}

/// `AuthTheme.qml:34-41`: the light scheme with no picture tints softly and turns the ink dark.
#[test]
fn the_light_scheme_over_no_picture_is_pale_with_dark_ink() {
    let mut shot = render_lock_bare(
        "greeter-light",
        greeter_light,
        SCREEN,
        1.0,
        Scheme::PreferDark,
        true,
    );
    let tokens = shot.tokens();
    let look = SessionLook {
        light: true,
        accent: Some(Color::from_rgb(0x35, 0x84, 0xe4)),
        reduce_motion: false,
        wallpaper_shown: false,
    };
    assert!(look.dark_ink());
    let (top, bottom) = SessionPalette::tint_for(&tokens, &look);
    let at_top = shot.at(5.0, 5.0);
    assert_near("the tint at the top", at_top, top, 6);
    assert_near("the tint at the bottom", shot.at(5.0, 715.0), bottom, 8);
    assert!(
        u32::from(at_top.r()) + u32::from(at_top.g()) + u32::from(at_top.b()) > 600,
        "pale: {}",
        colour_to_hex(at_top)
    );
    let palette = SessionPalette::look(&tokens, &look);
    assert_eq!(palette.ink, Color::from_rgb(0x1d, 0x1d, 0x20));
    assert_eq!(palette.danger, Color::from_rgb(0xc0, 0x1c, 0x28));
    // With a picture the ink stays white in the light scheme.
    let with_picture = SessionLook {
        wallpaper_shown: true,
        ..look
    };
    assert_eq!(
        SessionPalette::look(&tokens, &with_picture).ink,
        Color::WHITE
    );
}

/// The number of bright pixels inside `area`.
fn bright_in(bitmap: &Bitmap, area: freya::torin::prelude::Area) -> usize {
    let mut count = 0;
    let mut y = area.min_y().floor();
    while y < area.max_y() {
        let mut x = area.min_x().floor();
        while x < area.max_x() {
            let pixel = bitmap.at(x, y);
            if pixel.r() > 200 && pixel.g() > 200 && pixel.b() > 200 {
                count += 1;
            }
            x += 1.0;
        }
        y += 1.0;
    }
    count
}

/// The 12 hour clock's AM or PM hangs off the time's right edge and is drawn whole (the QML
/// cut it to "PN" in the glass look, where a shadow item clipped it). The glass look draws as much of the suffix as the flat look
/// does, which has nothing to clip it.
#[test]
fn the_12_hour_clock_suffix_is_not_clipped() {
    for scale in [1.0, 2.0] {
        let mut glass = render_lock_bare(
            "greeter-clock",
            greeter_dark,
            SCREEN,
            scale,
            Scheme::PreferDark,
            false,
        );
        let tree = glass.tree();
        let time = area_of(&tree, None, Some("5:44"));
        let period = area_of(&tree, None, Some("PM"));
        assert!(
            period.min_x() >= time.max_x() + 4.0,
            "the suffix is beside the time: {} against {}",
            period.min_x(),
            time.max_x()
        );
        let glass_ink = bright_in(&glass.bitmap(), period);
        glass.show("pm");
        let mut flat = render_lock_bare(
            "greeter-clock",
            greeter_dark,
            SCREEN,
            scale,
            Scheme::PreferDark,
            true,
        );
        let tree = flat.tree();
        let flat_ink = bright_in(&flat.bitmap(), area_of(&tree, None, Some("PM")));
        assert!(
            flat_ink > 20,
            "the flat look draws the suffix ({flat_ink} bright pixels)"
        );
        assert!(
            glass_ink * 10 >= flat_ink * 8,
            "the glass look draws all of it: {glass_ink} bright pixels against {flat_ink}"
        );
    }
}

/// While the list is up the clock and the card go back (`AuthScreen.qml:126, 166`).
#[test]
fn the_clock_and_the_card_go_back_behind_the_account_sheet() {
    fn dimmed() -> Element {
        let mut view = greeter_view(false);
        view.dimmed = true;
        view.sheet.open = true;
        greeter_screen(view, |_| {}).into_element()
    }
    let mut shot = render_lock_bare(
        "greeter-dimmed",
        dimmed,
        SCREEN,
        1.0,
        Scheme::PreferDark,
        true,
    );
    let tree = shot.tree();
    let _ = area_of(&tree, None, Some("Alex Morgan"));
    let _ = area_of(&tree, Some("SheetRow"), None);
    shot.show("sheet");
}

/// `BsmPowerMenu.qml:98-118`: the list's rows are plain; only the row that confirms Restart or Shut Down is in the danger ink.
#[test]
fn the_power_panels_list_rows_are_plain_at_rest() {
    for (scheme, flat, scale) in LOOKS {
        let mut shot = render_lock_bare("power-panel", power_open, SCREEN, scale, scheme, flat);
        let tree = shot.tree();
        let rows: Vec<_> = tree
            .nodes
            .iter()
            .filter(|node| node.a11y.component.as_deref() == Some("PanelRow"))
            .filter_map(|node| node.area)
            .collect();
        assert_eq!(rows.len(), 3, "Suspend, Restart and Shut Down");
        let bitmap = shot.bitmap();
        let at = |x: f32, y: f32| {
            bitmap.pixel((x * scale).round() as usize, (y * scale).round() as usize)
        };
        // Between two rows is the panel's own tint; a row with no fill of its own reads the same.
        let gap = at(
            rows[0].max_x() - 10.0,
            (rows[0].max_y() + rows[1].min_y()) / 2.0,
        );
        for row in &rows[1..] {
            let fill = at(row.max_x() - 10.0, (row.min_y() + row.max_y()) / 2.0);
            assert!(
                close(fill, gap, 6),
                "a list row has no fill of its own: {fill:?} against {gap:?}"
            );
        }
    }
}
