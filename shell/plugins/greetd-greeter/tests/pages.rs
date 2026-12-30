//! Component tests of the greeter's pages: each page is drawn in the card's tree on its own, at 1x and 2x, and what the layout says is
//! read back (`EmbedRoot::components`). The contract tests hold what pixels cannot show about the plugin; these hold where the page
//! puts its parts, against the numbers of `GreeterScreen.qml`.

use std::rc::Rc;
use std::time::Duration;

use bingux_shell_greetd_greeter::catalog::{Session, User};
use bingux_shell_greetd_greeter::commands::Done;
use bingux_shell_greetd_greeter::greetd::{MessageKind, Reply};
use bingux_shell_greetd_greeter::greeter::{Greeter, Msg, Page};
use bingux_shell_greetd_greeter::link::Event;
use bingux_shell_greetd_greeter::ui::{BODY_HEIGHT, Bus, View, card_root};
use bingux_ui::desktop::KioskMetrics;
use bingux_ui::embed::{Appearance, EmbedRoot, Shared};

const DISPLAY: (f32, f32) = (1280.0, 800.0);

fn user(name: &str, shown: &str) -> User {
    User {
        name: name.to_owned(),
        display_name: shown.to_owned(),
        ..User::default()
    }
}

fn session(id: &str, name: &str) -> Session {
    Session {
        id: id.to_owned(),
        name: name.to_owned(),
        command: vec![format!("{id}-session")],
        desktop_names: name.to_owned(),
    }
}

/// A greeter with four accounts and three sessions, the first account chosen and asked for its password.
fn greeter(page: Page) -> Greeter {
    let mut greeter = Greeter::new(true);
    greeter.update(Msg::Done(Done::Users(vec![
        user("luna", "Luna Lovegood"),
        user("ada", "Ada Lovelace"),
        user("mallory", "Mallory Locked"),
        user("rex", "Rex Expired"),
    ])));
    greeter.update(Msg::Done(Done::Sessions(vec![
        session("gnoblin", "Gnoblin"),
        session("other", "Other"),
        session("sway", "Sway"),
    ])));
    greeter.update(Msg::Done(Done::Recalled {
        user: "luna".to_owned(),
        session: "gnoblin".to_owned(),
    }));
    greeter.update(Msg::Link(Event::Reply(Reply::AuthMessage {
        kind: MessageKind::Secret,
        text: "Password: ".to_owned(),
    })));
    match page {
        Page::Login => {}
        Page::Accounts => {
            greeter.update(Msg::Secondary);
        }
        Page::Sessions => {
            greeter.update(Msg::OpenSessions);
        }
    }
    greeter
}

/// The card's tree with `greeter` shown, laid out.
fn card_of(greeter: Greeter, display: (f32, f32), scale: f64) -> (EmbedRoot, KioskMetrics) {
    let metrics =
        KioskMetrics::compact(display, 0.0, BODY_HEIGHT).with_footer(greeter.footer_shown());
    let view = Shared::new(View {
        serial: 0,
        greeter: Rc::new(greeter),
        metrics,
        flat: true,
    });
    let bus = Bus::default();
    let mut tree = EmbedRoot::new(
        move || card_root(view.clone(), bus.clone()),
        metrics.frame(),
        scale,
        Appearance::default(),
    );
    tree.settle(Duration::from_millis(800));
    (tree, metrics)
}

#[test]
fn the_card_is_420_by_360_and_4_percent_below_the_middle() {
    for display in [(1920.0, 1080.0), DISPLAY] {
        let metrics = KioskMetrics::compact(display, 0.0, BODY_HEIGHT);
        assert_eq!(metrics.frame(), (420.0, 360.0));
        let (x, y) = metrics.origin();
        assert_eq!(x, ((display.0 - 420.0) / 2.0).round());
        assert_eq!(
            y,
            ((display.1 - 360.0) / 2.0 + (display.1 * 0.04).round()).round()
        );
    }
}

/// `KioskCard.qml:60-125` with `GreeterScreen.qml:37-46`: the account and session pages show no button, so their footer row is 0 high
/// and the card is 36 px shorter (measured on the reference as 324), still centred and 4% lower.
#[test]
fn the_card_is_324_high_on_the_pages_without_a_button_in_the_footer() {
    for (page, height) in [
        (Page::Login, 360.0),
        (Page::Accounts, 324.0),
        (Page::Sessions, 324.0),
    ] {
        let (_, metrics) = card_of(greeter(page), DISPLAY, 1.0);
        assert_eq!(metrics.frame(), (420.0, height), "{page:?}");
        assert_eq!(
            metrics.origin().1,
            ((DISPLAY.1 - height) / 2.0 + (DISPLAY.1 * 0.04).round()).round(),
            "{page:?}"
        );
    }
}

/// `GreeterScreen.qml:148-346`: the rows of the login page share the 232 px of the body in proportion to their heights and sit in
/// the middle of their share. On the reference at 1920 x 1080 the avatar, status, field and links land 13, 29, 39 and 51 px lower
/// than they would packed from the top with 8 px between them.
#[test]
fn the_login_rows_share_the_body_in_proportion_to_their_heights() {
    let (tree, _) = card_of(greeter(Page::Login), DISPLAY, 1.0);
    // The tree is the card: the body starts under its padding, the title row and a gap.
    let body = 20.0 + 36.0 + 8.0;
    let avatar = tree.components("SessionAvatar")[0].rect;
    let field = tree.components("KioskField")[0].rect;
    let link = tree.components("SessionLink")[0].rect;
    let near = |found: f32, packed: f32, shift: f32| {
        assert!(
            (found - (packed + shift)).abs() < 1.5,
            "found {found}, packed {packed}, shift {shift}"
        );
    };
    near(avatar.y, body, 13.3);
    // 72 + 8 + 16 + 8 from the top of the body when packed.
    near(field.y, body + 104.0, 39.0);
    // 104 + 36 + 8 when packed.
    near(link.y, body + 148.0, 50.9);
}

#[test]
fn the_login_page_has_a_72_px_avatar_and_a_36_px_pill_field_as_wide_as_the_body() {
    for scale in [1.0, 2.0] {
        let (tree, metrics) = card_of(greeter(Page::Login), DISPLAY, scale);
        let avatars = tree.components("SessionAvatar");
        assert_eq!(avatars.len(), 1, "one avatar: {avatars:?}");
        assert!(
            (avatars[0].rect.width - 72.0).abs() < 0.5,
            "{:?}",
            avatars[0].rect
        );
        let fields = tree.components("KioskField");
        assert_eq!(fields.len(), 1, "the password field: {fields:?}");
        assert!(
            (fields[0].rect.height - 36.0).abs() < 0.5,
            "{:?}",
            fields[0].rect
        );
        // The body is the card less its padding: 420 - 40.
        assert!(
            (fields[0].rect.width - 380.0).abs() < 0.5,
            "{:?}",
            fields[0].rect
        );
        let (frame_width, _) = metrics.frame();
        assert_eq!(frame_width, 420.0);
        assert!(
            avatars[0].rect.y < fields[0].rect.y,
            "the avatar is over the field"
        );
        // Only the session link: "Try again" is hidden while a question is open.
        assert_eq!(tree.components("SessionLink").len(), 1);
    }
}

#[test]
fn the_status_line_is_over_the_field_and_the_session_link_under_it() {
    let (tree, _) = card_of(greeter(Page::Login), DISPLAY, 1.0);
    let field = &tree.components("KioskField")[0];
    let link = &tree.components("SessionLink")[0];
    let text = tree.components("KioskText");
    assert_eq!(text.len(), 1, "the hint: {text:?}");
    assert!(text[0].rect.y + text[0].rect.height <= field.rect.y + 0.5);
    assert!(link.rect.y >= field.rect.y + field.rect.height - 0.5);
    assert!((link.rect.height - 28.0).abs() < 0.5);
}

#[test]
fn the_other_user_form_puts_the_username_field_first_and_the_status_under_the_password() {
    let mut greeter = greeter(Page::Accounts);
    greeter.update(Msg::ChooseOther);
    let (tree, _) = card_of(greeter, DISPLAY, 1.0);
    let fields = tree.components("KioskField");
    assert_eq!(fields.len(), 2, "username and password: {fields:?}");
    assert!(
        (fields[0].rect.width - 240.0).abs() < 0.5,
        "{:?}",
        fields[0].rect
    );
    let text = tree.components("KioskText");
    assert!(
        text[0].rect.y >= fields[1].rect.y + fields[1].rect.height - 0.5,
        "the status is under the password field: {text:?}"
    );
    assert!(
        tree.components("SessionAvatar").is_empty(),
        "no avatar for 'Other…'"
    );
}

#[test]
fn the_account_list_has_a_36_px_row_for_each_account_and_one_for_other() {
    for scale in [1.0, 2.0] {
        let (tree, _) = card_of(greeter(Page::Accounts), DISPLAY, scale);
        let rows = tree.components("KioskOption");
        assert_eq!(rows.len(), 5, "four accounts and 'Other…': {rows:?}");
        for row in &rows {
            assert!((row.rect.height - 36.0).abs() < 0.5, "{:?}", row.rect);
        }
        for pair in rows.windows(2) {
            let gap = pair[1].rect.y - (pair[0].rect.y + pair[0].rect.height);
            assert!((gap - 4.0).abs() < 0.5, "rows are 4 apart: {gap}");
        }
        let avatars = tree.components("SessionAvatar");
        assert_eq!(avatars.len(), 4, "a 24 px picture for each account");
        assert!(avatars.iter().all(|a| (a.rect.width - 24.0).abs() < 0.5));
    }
}

#[test]
fn the_session_list_has_a_row_for_each_session() {
    let (tree, _) = card_of(greeter(Page::Sessions), DISPLAY, 1.0);
    let rows = tree.components("KioskOption");
    assert_eq!(rows.len(), 3);
    assert!(rows.iter().all(|row| (row.rect.height - 36.0).abs() < 0.5));
}

#[test]
fn an_account_list_longer_than_the_card_scrolls() {
    let mut many = greeter(Page::Login);
    many.update(Msg::Done(Done::Users(
        (0..12)
            .map(|index| user(&format!("user{index}"), &format!("User {index}")))
            .collect(),
    )));
    many.update(Msg::Secondary);
    let (tree, _) = card_of(many, DISPLAY, 1.0);
    assert_eq!(tree.components("KioskScroll").len(), 1);
}

#[test]
fn nothing_on_a_page_runs_under_the_footer() {
    for display in [DISPLAY, (1920.0, 1080.0), (1024.0, 640.0)] {
        for page in [Page::Login, Page::Accounts, Page::Sessions] {
            let (tree, metrics) = card_of(greeter(page), display, 1.0);
            let (_, height) = metrics.frame();
            // The footer row, when it has a button, and the padding take 36 + 20 at the bottom of the card, under a gap of 8.
            let footer = if metrics.has_footer() { 36.0 } else { 0.0 };
            let limit = height - 20.0 - footer - 8.0;
            for name in ["KioskField", "KioskOption", "SessionLink", "KioskText"] {
                for found in tree.components(name) {
                    let end = found.rect.y + found.rect.height;
                    assert!(
                        end <= limit + 0.5,
                        "{page:?} at {display:?}: a {name} ends at {end}, the footer's gap starts at {limit}: {:?}",
                        found.rect
                    );
                }
            }
        }
    }
}

#[test]
fn the_field_stays_masked_after_a_message_that_asks_nothing_and_after_the_refusal_that_follows() {
    let mut greeter = greeter(Page::Login);
    assert!(greeter.password_masked());
    greeter.update(Msg::Link(Event::Reply(Reply::AuthMessage {
        kind: MessageKind::Error,
        text: "The account is locked due to 3 failed logins.".to_owned(),
    })));
    assert!(greeter.password_masked(), "an error message asks nothing");
    greeter.update(Msg::Link(Event::Reply(Reply::Error {
        kind: bingux_shell_greetd_greeter::greetd::ErrorKind::Auth,
        description: "pam_authenticate: AUTH_ERR".to_owned(),
    })));
    assert!(greeter.auth.response_required);
    assert!(greeter.password_masked(), "the retry prompt is masked");
}
