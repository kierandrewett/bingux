//! The three pages of the card (`GreeterScreen.qml:148-417`): the login, the account list and the session list.

use bingux_ui::desktop::{
    KioskTone, desk_spinner, kiosk_field, kiosk_option, kiosk_scroll, kiosk_text, session_avatar,
    session_link,
};
use bingux_ui::embed::view::*;
use bingux_ui::style::DeskPaint;

use super::{BODY_HEIGHT, Cx};
use crate::greeter::Msg;

/// `Theme.gap`: the space between the rows of a page.
const GAP: f32 = 8.0;
/// A list's rows are 36 high and 4 apart (`GreeterScreen.qml:353`, `SessionRow.qml:25`).
const ROW: f32 = 36.0;
const ROW_GAP: f32 = 4.0;
/// The room under the body that an overflowing list may run into before it scrolls: the footer's gap and its empty row, which these
/// pages leave bare (`KioskCard.qml:51-87`).
const LIST_ROOM: f32 = BODY_HEIGHT + GAP + 36.0;

/// A column of `gap` px between its children, as wide as its parent.
fn column(gap: f32) -> Rect {
    rect()
        .width(Size::fill())
        .direction(Direction::Vertical)
        .spacing(gap)
}

/// A row of `gap` px between its children that is as wide as its parent and puts them in the middle.
fn centred(gap: f32) -> Rect {
    rect()
        .width(Size::fill())
        .direction(Direction::Horizontal)
        .main_align(Alignment::Center)
        .cross_align(Alignment::Center)
        .spacing(gap)
}

/// The status line (`GreeterScreen.qml:208-232`): a ring of 18 px while something is going on, and the words, 12 px, muted or in the
/// danger ink, in the middle.
fn status_line(cx: &Cx) -> Element {
    let g = &cx.g;
    let busy = g.auth.finishing() || (g.auth.active() && !g.auth.response_required);
    let text = kiosk_text(g.auth.status_text(), 1.0)
        .size(12.0)
        .centre()
        .tone(if g.auth.status_is_error {
            KioskTone::Danger
        } else {
            KioskTone::Muted
        });
    rect()
        .width(Size::fill())
        .direction(Direction::Horizontal)
        .content(Content::Flex)
        .cross_align(Alignment::Center)
        .spacing(GAP)
        .maybe_child(busy.then(|| {
            desk_spinner()
                .size(18.0)
                .ink(DeskPaint::Muted)
                .into_element()
        }))
        .child(rect().width(Size::flex(1.0)).child(text))
        .into_element()
}

/// The username field of "Other…": 240 wide in the middle of a row as high as an avatar and its gap (`GreeterScreen.qml:163-195`).
fn username(cx: &Cx) -> Element {
    let g = &cx.g;
    rect()
        .width(Size::fill())
        .height(Size::px(84.0))
        .direction(Direction::Horizontal)
        .main_align(Alignment::Center)
        .cross_align(Alignment::Center)
        .child(
            rect().width(Size::px(240.0)).child(
                kiosk_field(g.username.clone(), 1.0, cx.send_with(Msg::Username))
                    .placeholder("Username")
                    .sizes(36.0, 13.0)
                    .padding(12.0)
                    .enabled(!g.auth.finishing())
                    .focus_request(g.focus_username)
                    .reset(g.username_reset)
                    .on_submit(cx.send(Msg::SubmitUsername)),
            ),
        )
        .into_element()
}

/// The password field (`GreeterScreen.qml:241-314`): 36 high, the prompt in it while it is empty, dots unless greetd said the answer
/// is shown, 0.55 while no answer is asked for, shaken when one is refused.
fn response(cx: &Cx) -> Element {
    let g = &cx.g;
    let mut field = kiosk_field(g.response.clone(), 1.0, cx.send_with(Msg::Response))
        .placeholder(g.prompt_text())
        .sizes(36.0, 13.0)
        .padding(12.0)
        .enabled(g.can_submit())
        .refused(g.auth.refusals)
        .reset(g.response_reset)
        .on_submit(cx.send(Msg::Submit));
    if g.password_masked() {
        field = field.password();
    }
    // With a username field on the page that one takes the keyboard.
    if !g.custom_user {
        field = field.focus_request(g.focus_prompt);
    }
    field.into_element()
}

/// "Try again" and the session link (`GreeterScreen.qml:324-343`).
fn links(cx: &Cx) -> Element {
    let g = &cx.g;
    let retry = g.ready()
        && g.auth.available()
        && !g.auth.active()
        && !g.auth.response_required
        && !g.auth.finishing();
    let sessions = g.catalog.sessions.len() > 1;
    centred(GAP)
        .maybe_child(retry.then(|| session_link("Try again", cx.send(Msg::Retry)).into_element()))
        .maybe_child(sessions.then(|| {
            session_link(
                g.selected_session()
                    .map_or("Session", |session| session.shown()),
                cx.send(Msg::OpenSessions),
            )
            .icon("emblem-system-symbolic")
            .enabled(!g.auth.finishing())
            .into_element()
        }))
        .into_element()
}

/// The login page: the account, its prompt and the session link. The status line goes over the field, except where a username field
/// is shown: there it goes under the password field, so "Enter your password" never reads as the caption of the username above it.
pub fn login(cx: &Cx) -> Element {
    let g = &cx.g;
    let mut page = column(GAP);
    if g.custom_user {
        page = page
            .child(username(cx))
            .child(response(cx))
            .child(status_line(cx));
    } else {
        page = page
            .child(centred(GAP).child(session_avatar(
                g.account_display_name(),
                g.account_picture(),
            )))
            .child(status_line(cx))
            .child(response(cx));
    }
    page.child(links(cx)).into_element()
}

/// The rows of a list, which scroll when they run further than the card leaves them room for.
fn list(rows: Vec<Element>) -> Element {
    let height = rows.len() as f32 * ROW + rows.len().saturating_sub(1) as f32 * ROW_GAP;
    let column = column(ROW_GAP).children(rows);
    if height > LIST_ROOM {
        kiosk_scroll(column, 1.0).into_element()
    } else {
        column.into_element()
    }
}

/// Switch user: the known accounts and "Other…" (`GreeterScreen.qml:348-385`).
pub fn accounts(cx: &Cx) -> Element {
    let g = &cx.g;
    let enabled = !g.auth.finishing();
    let mut rows: Vec<Element> = g
        .catalog
        .users
        .iter()
        .map(|user| {
            kiosk_option(
                user.shown(),
                1.0,
                cx.send(Msg::ChooseUser(user.name.clone())),
            )
            .row_height(ROW)
            .label_px(13.0)
            .inset(6.0)
            .avatar(user.shown(), user.picture())
            .selected(user.name == g.selected_user && !g.custom_user)
            .enabled(enabled)
            .into_element()
        })
        .collect();
    rows.push(
        kiosk_option("Other…", 1.0, cx.send(Msg::ChooseOther))
            .row_height(ROW)
            .label_px(13.0)
            .inset(6.0)
            .icon("avatar-default-symbolic")
            .selected(g.custom_user)
            .enabled(enabled)
            .into_element(),
    );
    list(rows)
}

/// The session list (`GreeterScreen.qml:388-416`): a row for each, the chosen one ticked.
pub fn sessions(cx: &Cx) -> Element {
    let g = &cx.g;
    let enabled = !g.auth.finishing();
    let rows = g
        .catalog
        .sessions
        .iter()
        .enumerate()
        .map(|(index, session)| {
            let chosen = index == g.session_index;
            kiosk_option(session.shown(), 1.0, cx.send(Msg::ChooseSession(index)))
                .row_height(ROW)
                .label_px(13.0)
                .inset(6.0)
                .selected(chosen)
                .ticked(chosen)
                .enabled(enabled)
                .into_element()
        })
        .collect();
    list(rows)
}
