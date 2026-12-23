//! The Storage page and the Account page (`InstallerStoragePage.qml`, `InstallerAccountPage.qml`).

use bingux_ui::desktop::{
    KioskTone, desk_button, kiosk_field, kiosk_notice, kiosk_option, kiosk_scroll,
    kiosk_switch_row, kiosk_text,
};
use bingux_ui::embed::view::*;
use bingux_ui::style::{DeskPaint, Paint};

use super::{Cx, GAP, column, row};
use crate::schema::password_strength;
use crate::state::{AVATARS, Storage};
use crate::wizard::Msg;

/// The detail line of a choice the probe does not list.
const NOT_HERE: &str = "Not available on this computer";

fn offered_detail(offered: bool, text: &str) -> String {
    if offered {
        text.to_owned()
    } else {
        NOT_HERE.to_owned()
    }
}

/// Root file system, swap and encryption, one column each.
pub fn storage(cx: &Cx) -> Element {
    let w = &cx.w;
    let state = &w.state;
    let width = cx.content_width();
    let third = (width - 2.0 * (GAP * 2.0)) / 3.0;
    let last = width - 2.0 * third - 2.0 * (GAP * 2.0);
    let heading = |text: &str| kiosk_text(text, cx.ui).tone(KioskTone::Text);

    let filesystem = |name: &'static str, label: &str, detail: &str| {
        let offered = state.offers("filesystems", name);
        kiosk_option(label, cx.ui, cx.send(Msg::Filesystem(name)))
            .enabled(offered)
            .detail(offered_detail(offered, detail))
            .selected(state.filesystem == name)
            .ticked(state.filesystem == name)
    };
    let fs_column = column(cx.sc(10.0))
        .width(Size::px(third))
        .child(heading("Root file system"))
        .child(filesystem(
            "ext4",
            "ext4 (recommended)",
            "Simple and well tested",
        ))
        .child(filesystem("btrfs", "btrfs", "Subvolumes for / and /home"))
        .child(filesystem("xfs", "XFS", "Cannot be shrunk later"));

    let manual = state.storage == Storage::Manual;
    let effective = state.effective_swap().to_owned();
    let swap_option = |name: &'static str, label: &str, detail: String, enabled: bool| {
        kiosk_option(label, cx.ui, cx.send(Msg::Swap(name)))
            .enabled(enabled)
            .detail(detail)
            .selected(effective == name)
            .ticked(effective == name)
    };
    let mut swap = column(cx.sc(10.0))
        .width(Size::px(third))
        .child(heading("Swap"))
        .child(swap_option(
            "none",
            "No swap",
            "Nothing is reserved".to_owned(),
            state.offers("swap", "none"),
        ))
        .child(swap_option(
            "zram",
            "zram",
            offered_detail(state.offers("swap", "zram"), "Compressed swap in RAM"),
            state.offers("swap", "zram"),
        ))
        .child(swap_option(
            "file",
            "Swap file",
            offered_detail(
                state.offers("swap", "file"),
                "A file on the root file system",
            ),
            state.offers("swap", "file"),
        ))
        .child(swap_option(
            "partition",
            "Swap partition",
            if manual {
                "Set on the Partitions page".to_owned()
            } else {
                offered_detail(
                    state.offers("swap", "partition"),
                    "Its own partition on the disk",
                )
            },
            !manual && state.offers("swap", "partition"),
        ));
    if !manual && (state.swap == "file" || state.swap == "partition") {
        let mut sizes = rect()
            .width(Size::px(third))
            .direction(Direction::Horizontal)
            .content(Content::wrap())
            .spacing(GAP);
        for gib in [2_u64, 4, 8, 16] {
            let button = desk_button(format!("{gib} GiB"), cx.send(Msg::SwapGib(gib)));
            sizes = sizes.child(if state.swap_gib == gib {
                button
            } else {
                button.flat()
            });
        }
        swap = swap.child(heading("Swap size")).child(sizes);
    }

    let bios = state.probe.firmware == "bios";
    let offered = state.encryption_offered();
    let home_own = manual && state.manual_has_role("home");
    let note = if state.probe.firmware.is_empty() {
        "Checking the firmware."
    } else if !offered {
        if bios {
            "Encryption is not available with BIOS firmware."
        } else {
            "Encryption is not available with UEFI firmware."
        }
    } else if home_own && !state.encryption {
        "A separate home partition on the Partitions page cannot be encrypted. Remove it to encrypt the system."
    } else if bios {
        "You type the passphrase at every start. /boot stays unencrypted, so only the root is encrypted."
    } else {
        "You type the passphrase at every start. Bingux cannot recover a lost passphrase."
    };
    let pass_error = w.passphrase_error();
    let confirm_error = w.passphrase_confirm_error();
    let mut encryption = column(cx.sc(10.0))
        .width(Size::px(last))
        .child(heading("Encryption"))
        .child(
            kiosk_switch_row(
                "Encrypt the system disk (LUKS2)",
                state.encryption,
                cx.ui,
                cx.send_with(Msg::Encryption),
            )
            .note(note)
            .enabled(offered && (state.encryption || !home_own)),
        );
    if state.encryption {
        let typed = !state.passphrase.is_empty();
        let confirmed = !w.passphrase_confirm.is_empty();
        encryption = encryption
            .child(
                kiosk_field(
                    state.passphrase.clone(),
                    cx.ui,
                    cx.send_with(Msg::Passphrase),
                )
                .caption("Passphrase")
                .password()
                .invalid(typed && !pass_error.is_empty())
                .message(if typed { pass_error } else { String::new() }),
            )
            .child(
                kiosk_field(
                    w.passphrase_confirm.clone(),
                    cx.ui,
                    cx.send_with(Msg::PassphraseConfirm),
                )
                .caption("Confirm passphrase")
                .password()
                .invalid(confirmed && !confirm_error.is_empty())
                .message(if confirmed { confirm_error } else { "" })
                .on_submit(cx.send(Msg::Primary)),
            );
    }
    let mut body = column(cx.sc(14.0)).child(
        row(GAP * 2.0)
            .child(fs_column)
            .child(swap)
            .child(encryption),
    );
    if !w.layout_ok() {
        body = body.child(kiosk_notice(
            KioskTone::Danger,
            "The partitions do not fit this choice",
            w.layout_problem(),
            cx.ui,
        ));
    }
    kiosk_scroll(body, cx.ui).into_element()
}

/// One avatar circle.
fn avatar(cx: &Cx, index: usize) -> Element {
    let name = AVATARS[index];
    let chosen = cx.w.state.avatar == name;
    let accent = Paint::Accent.color(&cx.tokens);
    let size = cx.sc(64.0);
    let svg = crate::assets::avatar(index);
    rect()
        .width(Size::px(size))
        .height(Size::px(size))
        .corner_radius(size / 2.0)
        .background(if chosen {
            accent.with_af32(0.18)
        } else {
            DeskPaint::Elevated.color(&cx.tokens)
        })
        .border(
            Border::new()
                .width(if chosen { 3.0 } else { 1.0 })
                .alignment(BorderAlignment::Inner)
                .fill(if chosen {
                    accent
                } else {
                    Color::WHITE.with_af32(0.16)
                }),
        )
        .padding(Gaps::new(cx.sc(6.0), cx.sc(6.0), cx.sc(6.0), cx.sc(6.0)))
        .cursor(CursorIcon::Pointer)
        .a11y_role(AccessibilityRole::Button)
        .a11y_alt(format!("Picture {}", index + 1))
        .on_press({
            let send = cx.send(Msg::Avatar(index));
            move |event: Event<PressEventData>| {
                event.stop_propagation();
                send.call(());
            }
        })
        .child(
            SvgViewer::new(ImageSource::from((svg.as_ptr() as usize, svg)))
                .width(Size::px(size - 2.0 * cx.sc(6.0)))
                .height(Size::px(size - 2.0 * cx.sc(6.0))),
        )
        .into_element()
}

/// The first user: name, username, password, picture, automatic log in and the optional root password.
pub fn account(cx: &Cx) -> Element {
    let w = &cx.w;
    let state = &w.state;
    let inner = cx.metrics.inner().0;
    // The columns share the page's width, not the scrolling body's (`InstallerAccountPage.qml:17`).
    let half = ((inner - GAP * 2.0) / 2.0).round();
    let strength = password_strength(&state.password);
    let meter = if strength.score <= 1 {
        DeskPaint::Danger
    } else if strength.score == 2 {
        DeskPaint::Warning
    } else {
        DeskPaint::Success
    }
    .color(&cx.tokens);
    let name_error = w.name_error();
    let user_error = w.username_error();
    let pass_error = w.password_error();
    let typed_pass = !state.password.is_empty();
    let confirm_error = w.confirm_error();
    let typed_confirm = !w.password_confirm.is_empty();

    let mut left = column(cx.sc(12.0))
        .width(Size::px(half))
        .child(
            kiosk_field(state.full_name.clone(), cx.ui, cx.send_with(Msg::FullName))
                .caption("Full name")
                .placeholder("Ada Lovelace")
                .invalid(!name_error.is_empty())
                .message(name_error)
                .max_length(128),
        )
        .child(
            kiosk_field(state.username.clone(), cx.ui, cx.send_with(Msg::Username))
                .caption("Username")
                .placeholder("ada")
                .invalid(!user_error.is_empty())
                .message(user_error)
                .max_length(32),
        )
        .child(
            kiosk_field(state.password.clone(), cx.ui, cx.send_with(Msg::Password))
                .caption("Password")
                .placeholder("At least 8 characters")
                .password()
                .invalid(typed_pass && !pass_error.is_empty())
                .message(if typed_pass {
                    pass_error
                } else {
                    String::new()
                }),
        );
    if typed_pass {
        let mut segments = row(6.0);
        let segment_width = (half - 18.0) / 4.0;
        for index in 0..4 {
            segments = segments.child(
                rect()
                    .width(Size::px(segment_width))
                    .height(Size::px(cx.sc(8.0)))
                    .corner_radius(cx.sc(8.0) / 2.0)
                    .background(if index < strength.score {
                        meter
                    } else {
                        Color::WHITE.with_af32(0.12)
                    }),
            );
        }
        left = left.child(segments).child(
            kiosk_text(format!("Password strength: {}", strength.label), cx.ui)
                .size(16.0)
                .semibold()
                .tone(match strength.score {
                    0 | 1 => KioskTone::Danger,
                    2 => KioskTone::Warning,
                    _ => KioskTone::Success,
                }),
        );
    }

    let mut avatars = row(cx.sc(12.0));
    for index in 0..AVATARS.len() {
        avatars = avatars.child(avatar(cx, index));
    }
    let username_set = !state.username.is_empty();
    let right = column(cx.sc(12.0))
        .width(Size::px(half))
        .child(
            kiosk_field(
                w.password_confirm.clone(),
                cx.ui,
                cx.send_with(Msg::PasswordConfirm),
            )
            .caption("Confirm password")
            .password()
            .invalid(typed_confirm && !confirm_error.is_empty())
            .message(if typed_confirm { confirm_error } else { "" }),
        )
        .child(kiosk_text("Picture (shown on this screen only)", cx.ui).size(15.0))
        .child(avatars)
        .child(
            kiosk_switch_row(
                "Log in automatically",
                state.auto_login && username_set,
                cx.ui,
                cx.send_with(Msg::AutoLogin),
            )
            .note(if username_set {
                format!("Starts {}'s desktop at boot.", state.username)
            } else {
                "Enter a username first.".to_owned()
            })
            .enabled(username_set),
        )
        .child(
            kiosk_switch_row(
                "Set a root password",
                state.root_password_set,
                cx.ui,
                cx.send_with(Msg::RootSet),
            )
            .note("Leave it off to lock the root account."),
        );

    let mut body = column(cx.sc(16.0)).child(row(GAP * 2.0).child(left).child(right));
    if state.root_password_set {
        let root_error = w.root_error();
        let root_confirm_error = w.root_confirm_error();
        let typed = !state.root_password.is_empty();
        let typed_confirm = !w.root_confirm.is_empty();
        body = body.child(
            row(GAP * 2.0)
                .child(
                    rect().width(Size::px(half)).child(
                        kiosk_field(
                            state.root_password.clone(),
                            cx.ui,
                            cx.send_with(Msg::RootPassword),
                        )
                        .caption("Root password")
                        .placeholder("At least 8 characters")
                        .password()
                        .invalid(typed && !root_error.is_empty())
                        .message(if typed {
                            root_error
                        } else {
                            String::new()
                        }),
                    ),
                )
                .child(
                    rect().width(Size::px(half)).child(
                        kiosk_field(
                            w.root_confirm.clone(),
                            cx.ui,
                            cx.send_with(Msg::RootConfirm),
                        )
                        .caption("Confirm root password")
                        .password()
                        .invalid(typed_confirm && !root_confirm_error.is_empty())
                        .message(if typed_confirm {
                            root_confirm_error
                        } else {
                            ""
                        }),
                    ),
                ),
        );
    }
    kiosk_scroll(body, cx.ui).into_element()
}
