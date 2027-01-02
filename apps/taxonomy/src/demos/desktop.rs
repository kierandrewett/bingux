//! The desktop: the shell's glass surfaces and compact controls (`bingux_ui::desktop`) and the
//! tokens they are made of. Every specimen sits on [`stage`], a stand-in for the wallpaper, in a
//! [`desktop_scope`] that pins the shell's density, as the shell's own surfaces are.

use bingux_ui::desktop::Tile;
use std::rc::Rc;

use bingux_ui::desktop::*;
use bingux_ui::prelude::*;
use bingux_ui::style::catalogue::PAINTS;
use bingux_ui::style::desktop::space;
use bingux_ui::style::{
    Align, Curve, DESK_CAPTION, DESK_HEADING, DESK_TEXT, DESK_TEXT_STRONG, Desk, DeskMotion,
    DeskPaint, POPUP_SHADOW, colour_to_hex, usage_paint,
};
use freya::prelude::*;

use crate::model::Spec;

/// `child` on the wallpaper stand-in, at the desktop's density.
fn on_stage(child: impl IntoElement) -> Element {
    desktop_scope(stage(child.into_element()).into_element()).into_element()
}

/// The same under the flat palette of software rendering.
fn on_flat_stage(child: impl IntoElement) -> Element {
    flat_desktop_scope(stage(child.into_element()).into_element()).into_element()
}

/// A popup card that holds `rows`, drawn in the tree.
fn card(rows: Vec<Element>) -> Element {
    popup_card(vstack(S2).children(rows))
        .width(Dim::Menu)
        .into_element()
}

// ---- Tokens ---------------------------------------------------------------

/// The desktop's tokens in a session in `scheme`, in the accent the page is showing.
fn desktop_in(scheme: Scheme, accent: &'static str) -> Tokens {
    Tokens::new(accent, scheme, false).desktop()
}

pub const COLOURS: &[Spec] = &[
    Spec::forced("Every desktop colour: glass and flat", || {
        let tokens = use_tokens();
        let glass = desktop_in(Scheme::PreferDark, tokens.accent_name);
        let flat = glass.flat_desktop();
        let chip = |colour: Color| {
            rect()
                .tw(
                    &tokens,
                    &[
                        w(Dim::Box7),
                        h(Dim::Box7),
                        rounded(Radius::Mark),
                        fill(DeskPaint::Stage.color(&glass)),
                    ],
                )
                .child(rect().tw(
                    &tokens,
                    &[w_full(), h_full(), rounded(Radius::Mark), fill(colour)],
                ))
                .into_element()
        };
        let mut column = vstack(S2).child(typography::BODY.in_ink(Ink::Muted).label(
            &tokens,
            "One set of surfaces in every GNOME colour scheme (Theme.qml); only the accent changes",
        ));
        for (name, paint) in PAINTS.iter().filter(|(name, _)| name.starts_with("Desk(")) {
            column = column.child(
                vstack(S1)
                    .child(
                        typography::BODY
                            .label(&tokens, name.to_string())
                            .max_lines(1)
                            .text_overflow(TextOverflow::Ellipsis),
                    )
                    .child(
                        hstack(S3)
                            .tw(&tokens, &[items(Align::Center)])
                            .child(chip(paint.color(&glass)))
                            .child(chip(paint.color(&flat)))
                            .child(
                                typography::CODE
                                    .in_ink(Ink::Muted)
                                    .label(&tokens, colour_to_hex(paint.color(&glass)))
                                    .max_lines(1),
                            ),
                    ),
            );
        }
        column.into_element()
    }),
    Spec::forced("The accent in each GNOME colour scheme", || {
        let tokens = use_tokens();
        let stage = DeskPaint::Stage.color(&desktop_in(Scheme::PreferDark, "blue"));
        let chip = |colour: Color| {
            rect()
                .tw(
                    &tokens,
                    &[
                        w(Dim::Box7),
                        h(Dim::Box7),
                        rounded(Radius::Mark),
                        fill(stage),
                    ],
                )
                .child(rect().tw(
                    &tokens,
                    &[w_full(), h_full(), rounded(Radius::Mark), fill(colour)],
                ))
                .into_element()
        };
        let mut column = vstack(S2).child(
            typography::BODY.in_ink(Ink::Muted).label(
                &tokens,
                "prefer-dark lifts the accent 22% towards white; default and prefer-light use it as it is (accentColorFor)",
            ),
        );
        for accent in bingux_ui::theme::accent_names() {
            let dark = desktop_in(Scheme::PreferDark, accent).accent;
            let light = desktop_in(Scheme::PreferLight, accent).accent;
            column = column.child(
                hstack(S3)
                    .tw(&tokens, &[items(Align::Center)])
                    .child(
                        rect()
                            .tw(&tokens, &[w(Dim::Box14)])
                            .child(typography::BODY.label(&tokens, accent).max_lines(1)),
                    )
                    .child(chip(dark))
                    .child(chip(light))
                    .child(
                        typography::CODE
                            .in_ink(Ink::Muted)
                            .label(
                                &tokens,
                                format!("{} / {}", colour_to_hex(dark), colour_to_hex(light)),
                            )
                            .max_lines(1),
                    ),
            );
        }
        column.into_element()
    }),
];

pub const SIZES: &[Spec] = &[
    Spec::forced("Desktop spaces", || {
        let tokens = use_tokens();
        let mut column = vstack(S2);
        for (name, value) in [
            ("PAD", space::PAD),
            ("POPUP_PAD", space::POPUP_PAD),
            ("PAD_LARGE", space::PAD_LARGE),
            ("BAR_PAD", space::BAR_PAD),
            ("BAR_INSET", space::BAR_INSET),
            ("BAR_GAP", space::BAR_GAP),
            ("TIP_X", space::TIP_X),
            ("TIP_Y", space::TIP_Y),
            ("TIP_GAP", space::TIP_GAP),
            ("TILE_PAD", space::TILE_PAD),
            ("ROW_GAP", space::ROW_GAP),
        ] {
            column = column.child(
                hstack(S3)
                    .tw(&tokens, &[items(Align::Center)])
                    .child(
                        rect()
                            .tw(&tokens, &[w(Dim::Box24)])
                            .child(typography::CODE.label(&tokens, name)),
                    )
                    .child(
                        typography::CODE
                            .in_ink(Ink::Muted)
                            .label(&tokens, format!("{} px", value.fixed_px())),
                    ),
            );
        }
        column.into_element()
    }),
    Spec::forced("Desktop type", || {
        let tokens = use_tokens();
        on_stage(
            vstack(S2)
                .child(DESK_HEADING.label(&tokens, "Heading, 16 px semibold"))
                .child(DESK_TEXT.label(&tokens, "Text, 14 px regular"))
                .child(DESK_TEXT_STRONG.label(&tokens, "Strong text, 14 px semibold"))
                .child(DESK_CAPTION.label(&tokens, "Caption, 12 px muted")),
        )
    }),
];

pub const MOTION: &[Spec] = &[Spec::forced("Durations and curves", || {
    let tokens = use_tokens();
    let mut column = vstack(S1);
    for motion in [
        DeskMotion::PopupOpen,
        DeskMotion::PopupClose,
        DeskMotion::Tooltip,
        DeskMotion::PageSlide,
        DeskMotion::MenuResize,
        DeskMotion::Quick,
        DeskMotion::StatusIndicator,
        DeskMotion::NotificationEnter,
        DeskMotion::NotificationGroup,
        DeskMotion::NotificationStack,
        DeskMotion::MediaArt,
        DeskMotion::MediaAction,
        DeskMotion::OsdClose,
        DeskMotion::OsdLevel,
        DeskMotion::CalendarFade,
        DeskMotion::CalendarPage,
        DeskMotion::SearchOpen,
        DeskMotion::SearchClose,
        DeskMotion::SearchEntrance,
        DeskMotion::LaunchEffect,
        DeskMotion::PreviewFade,
        DeskMotion::PreviewOpen,
        DeskMotion::PreviewClose,
        DeskMotion::SessionEnter,
        DeskMotion::SessionExit,
        DeskMotion::SessionFade,
        DeskMotion::SessionProgress,
        DeskMotion::Press,
        DeskMotion::SwitchTravel,
        DeskMotion::SwitchWidth,
        DeskMotion::Roll,
        DeskMotion::GridScroll,
        DeskMotion::CaptureMarker,
        DeskMotion::CapturePage,
        DeskMotion::CaptureResize,
        DeskMotion::MarqueeDwell,
        DeskMotion::MarqueeRest,
    ] {
        let curve = match motion.curve() {
            Curve::OutCubic => "out cubic",
            Curve::Linear => "linear",
        };
        column = column.child(
            typography::CODE.label(&tokens, format!("{motion:?}: {} ms, {curve}", motion.ms())),
        );
    }
    column
        .child(typography::CODE.in_ink(Ink::Muted).label(
            &tokens,
            format!(
                "Popup opens from {} scale, tooltip from {}",
                Desk::POPUP_INITIAL_SCALE,
                Desk::TOOLTIP_HIDDEN_SCALE
            ),
        ))
        .into_element()
})];

// ---- The bar --------------------------------------------------------------

/// A bar-height strip of the bar's own colour, holding `children`.
fn bar(children: Vec<Element>) -> Element {
    let tokens = use_tokens();
    rect()
        .tw(
            &tokens,
            &[
                flex_row(),
                items(Align::Center),
                gap(space::BAR_GAP),
                h(Dim::Box8),
                px(S2),
                rounded(Radius::Tile),
                bg(Paint::Desk(DeskPaint::Bar)),
                border(Line::Edge(Paint::Desk(DeskPaint::Outline))),
            ],
        )
        .children(children)
        .into_element()
}

pub const PILL: &[Spec] = &[
    Spec::live("Rest, hover and press", || {
        let tokens = use_tokens();
        on_stage(bar(vec![
            pill([DESK_TEXT.label(&tokens, "Fri 20 Dec  15:42").into_element()])
                .on_press("Clock", |_: ()| {})
                .into_element(),
            pill([
                symbolic_icon("network-wireless-signal-good-symbolic").into_element(),
                symbolic_icon("audio-volume-medium-symbolic").into_element(),
                symbolic_icon("battery-level-80-charging-symbolic").into_element(),
            ])
            .on_press("System", |_: ()| {})
            .into_element(),
        ]))
    }),
    Spec::forced("Selected and held down", || {
        let tokens = use_tokens();
        on_stage(bar(vec![
            pill([DESK_TEXT.label(&tokens, "Selected").into_element()])
                .selected(true)
                .into_element(),
            pill([DESK_TEXT.label(&tokens, "Pressed").into_element()])
                .pressed(true)
                .into_element(),
            pill([DESK_TEXT.label(&tokens, "Rest").into_element()]).into_element(),
        ]))
    }),
    Spec::forced("Flat palette", || {
        let tokens = use_tokens();
        on_flat_stage(bar(vec![
            pill([DESK_TEXT.label(&tokens, "No shadow").into_element()])
                .selected(true)
                .into_element(),
            pill([DESK_TEXT.label(&tokens, "Opaque").into_element()]).into_element(),
        ]))
    }),
];

pub const BAR_CONTROL: &[Spec] = &[Spec::forced("Every state of the face", || {
    let tokens = use_tokens();
    let mut first = hstack(S2);
    let mut second = hstack(S2);
    for (index, (name, state)) in [
        ("Rest", BarState::default()),
        (
            "Hover",
            BarState {
                hovered: true,
                ..BarState::default()
            },
        ),
        (
            "Pressed",
            BarState {
                pressed: true,
                ..BarState::default()
            },
        ),
        (
            "Selected",
            BarState {
                selected: true,
                ..BarState::default()
            },
        ),
        (
            "Focused",
            BarState {
                focused: true,
                ..BarState::default()
            },
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let face = bar_control_surface(
            state,
            DESK_CAPTION
                .in_ink(Ink::Desk(DeskPaint::Text))
                .label(&tokens, name),
        )
        .face_padding(space::BAR_INSET);
        if index < 3 {
            first = first.child(face);
        } else {
            second = second.child(face);
        }
    }
    on_stage(
        vstack(S2)
            .child(bar(vec![first.into_element()]))
            .child(bar(vec![second.into_element()])),
    )
})];

pub const ICON_BUTTON: &[Spec] = &[
    Spec::live("On the bar", || {
        on_stage(bar(vec![
            desk_icon_button("audio-volume-high-symbolic", "Volume", |_: ()| {})
                .bar()
                .into_element(),
            desk_icon_button(
                "network-wireless-signal-good-symbolic",
                "Network",
                |_: ()| {},
            )
            .bar()
            .highlighted(true)
            .into_element(),
            desk_icon_button("bluetooth-active-symbolic", "Bluetooth", |_: ()| {})
                .bar()
                .enabled(false)
                .into_element(),
        ]))
    }),
    Spec::live("In a panel", || {
        on_stage(card(vec![
            hstack(S1)
                .child(desk_icon_button(
                    "emblem-system-symbolic",
                    "Settings",
                    |_: ()| {},
                ))
                .child(
                    desk_icon_button("network-wireless-encrypted-symbolic", "Lock", |_: ()| {})
                        .highlighted(true),
                )
                .child(
                    desk_icon_button("system-shutdown-symbolic", "Power", |_: ()| {})
                        .enabled(false),
                )
                .into_element(),
        ]))
    }),
];

// ---- Controls -------------------------------------------------------------

pub const CONTROL_SURFACE: &[Spec] = &[Spec::forced(
    "Rest, hover, pressed, selected, focused",
    || {
        let tokens = use_tokens();
        let tile = |name: &str, state: ControlState| {
            rect()
                .tw(&tokens, &[w(Dim::Box14), h(Dim::Box9)])
                .child(
                    control_surface(
                        &tokens,
                        Paint::Desk(DeskPaint::Elevated),
                        state,
                        Radius::Control,
                    )
                    .tw(&tokens, &[center()])
                    .child(DESK_CAPTION.label(&tokens, name.to_string())),
                )
                .into_element()
        };
        on_stage(card(vec![
            hstack(S2)
                .children([
                    tile("Rest", ControlState::default()),
                    tile(
                        "Hover",
                        ControlState {
                            hovered: true,
                            ..ControlState::default()
                        },
                    ),
                    tile(
                        "Pressed",
                        ControlState {
                            pressed: true,
                            ..ControlState::default()
                        },
                    ),
                ])
                .into_element(),
            hstack(S2)
                .children([
                    tile(
                        "Selected",
                        ControlState {
                            selected: true,
                            ..ControlState::default()
                        },
                    ),
                    tile(
                        "Focused",
                        ControlState {
                            focused: true,
                            ..ControlState::default()
                        },
                    ),
                    tile(
                        "Disabled",
                        ControlState {
                            enabled: false,
                            ..ControlState::default()
                        },
                    ),
                ])
                .into_element(),
        ]))
    },
)];

pub const DESK_BUTTON: &[Spec] = &[
    Spec::live("Quiet, primary and danger", || {
        on_stage(card(vec![
            hstack(S2)
                .child(desk_button("Cancel", |_: ()| {}))
                .child(desk_button("Connect", |_: ()| {}).tone(ButtonTone::Primary))
                .child(desk_button("Forget", |_: ()| {}).tone(ButtonTone::Danger))
                .into_element(),
            hstack(S2)
                .child(desk_button("Flat", |_: ()| {}).flat())
                .child(desk_button("Refresh", |_: ()| {}).icon("view-refresh-symbolic"))
                .child(
                    desk_button("More", |_: ()| {})
                        .trailing_icon("go-next-symbolic")
                        .flat(),
                )
                .child(desk_button("Disabled", |_: ()| {}).enabled(false))
                .into_element(),
        ]))
    }),
    Spec::forced("Leading content", || {
        on_stage(card(vec![
            desk_button("Open settings", |_: ()| {})
                .icon("emblem-system-symbolic")
                .align_left()
                .into_element(),
        ]))
    }),
];

pub const SWITCH: &[Spec] = &[Spec::live("On, off and disabled", || {
    let mut wifi = use_state(|| true);
    let mut vpn = use_state(|| false);
    on_stage(card(vec![
        hstack(S4)
            .child(control_switch(wifi(), move |next| wifi.set(next)))
            .child(control_switch(vpn(), move |next| vpn.set(next)))
            .child(control_switch(true, |_| {}).enabled(false))
            .child(control_switch(false, |_| {}).enabled(false))
            .into_element(),
    ]))
})];

pub const SEGMENTED: &[Spec] = &[
    Spec::live("Three options", || {
        let mut mode = use_state(|| "balanced".to_string());
        on_stage(card(vec![
            segment_rail(
                vec![
                    ("saver".into(), "Saver".into()),
                    ("balanced".into(), "Balanced".into()),
                    ("performance".into(), "Performance".into()),
                ],
                &mode.read().clone(),
                move |next: String| mode.set(next),
            )
            .into_element(),
        ]))
    }),
    Spec::live("Compact", || {
        let mut range = use_state(|| "1m".to_string());
        on_stage(card(vec![
            segment_rail(
                vec![("1m".into(), "1m".into()), ("5m".into(), "5m".into())],
                &range.read().clone(),
                move |next: String| range.set(next),
            )
            .sized(88.0, 28.0)
            .small_corners()
            .into_element(),
        ]))
    }),
];

pub const PAGE_TABS: &[Spec] = &[Spec::live("Three pages", || {
    let mut page = use_state(|| "usage".to_string());
    on_stage(card(vec![
        page_tabs(
            vec![
                ("usage".into(), "Overview".into()),
                ("processes".into(), "Processes".into()),
                ("services".into(), "Services".into()),
            ],
            &page.read().clone(),
            move |next: String| page.set(next),
        )
        .into_element(),
    ]))
})];

pub const SEEK_SLIDER: &[Spec] = &[
    Spec::live("Level", || {
        let mut level = use_state(|| 0.4_f64);
        on_stage(card(vec![
            seek_slider(level(), move |next| level.set(next))
                .label("Volume")
                .into_element(),
        ]))
    }),
    Spec::live("With a boost zone", || {
        let mut level = use_state(|| 1.2_f64);
        on_stage(card(vec![
            seek_slider(level(), move |next| level.set(next))
                .range(0.0, 1.5)
                .warning_from(1.0)
                .label("Volume")
                .into_element(),
        ]))
    }),
    Spec::forced("Muted, disabled", || {
        on_stage(card(vec![
            seek_slider(0.6, |_| {}).muted(true).into_element(),
            seek_slider(0.6, |_| {}).enabled(false).into_element(),
        ]))
    }),
];

pub const SESSION_SLIDER: &[Spec] = &[Spec::live("On glass", || {
    let mut level = use_state(|| 0.5_f64);
    on_stage(card(vec![
        session_slider(level(), move |next| level.set(next))
            .labels(
                "Brightness",
                format!("{}%", (level() * 100.0).round() as i64),
            )
            .into_element(),
    ]))
})];

pub const COUNT: &[Spec] = &[Spec::live("Up and down", || {
    let mut count = use_state(|| 3_i64);
    on_stage(card(vec![
        hstack(S3)
            .tw(&use_tokens(), &[items(Align::Center)])
            .child(animated_count(count()))
            .child(desk_button("+1", move |_: ()| count.set(count() + 1)))
            .child(desk_button("-1", move |_: ()| {
                count.set((count() - 1).max(0))
            }))
            .child(desk_button("+40", move |_: ()| count.set(count() + 40)))
            .into_element(),
    ]))
})];

pub const MARQUEE: &[Spec] = &[Spec::live("Hover the row", || {
    let tokens = use_tokens();
    let mut hovered = use_state(|| false);
    on_stage(card(vec![
        rect()
            .tw(&tokens, &[w(Dim::Box24)])
            .on_pointer_enter(move |_| hovered.set(true))
            .on_pointer_leave(move |_| hovered.set(false))
            .child(
                marquee_text("A title much longer than the room the row gives it")
                    .active(hovered()),
            )
            .into_element(),
    ]))
})];

pub const METRIC_GRAPH: &[Spec] = &[Spec::forced("A filled line, a gap and two series", || {
    let tokens = use_tokens();
    let line = |scale: f64, phase: f64| {
        Rc::new(
            (0..60)
                .map(|n| {
                    let at = f64::from(n) * 1000.0;
                    // A gap of several seconds is a break in the line, not a slope across it.
                    let value = (n != 30 && n != 31 && n != 32)
                        .then(|| (50.0 + 40.0 * (f64::from(n) / 6.0 + phase).sin()) * scale);
                    (at, value)
                })
                .collect::<Vec<_>>(),
        )
    };
    on_stage(
        rect()
            .tw(&tokens, &[flex_col(), gap(S3), w(Dim::Box24)])
            .child(
                metric_graph([GraphSeries::new(line(1.0, 0.0)).ink(Paint::Accent).filled()])
                    .end(59_000.0)
                    // ui-lint: allow(a specimen's own height: the graph is as tall as its caller says)
                    .height(40.0),
            )
            .child(
                metric_graph([
                    GraphSeries::new(line(1.0, 0.0)).ink(Paint::Accent).filled(),
                    GraphSeries::new(line(0.5, 2.0)).ink(Paint::Desk(DeskPaint::Muted)),
                ])
                .end(59_000.0)
                // ui-lint: allow(a specimen's own height: the graph is as tall as its caller says)
                .height(40.0),
            ),
    )
})];

pub const METRIC_READOUTS: &[Spec] = &[Spec::forced(
    "The processor over the memory, with ten seconds of history and with none",
    || {
        let tokens = use_tokens();
        let line = |seconds: i32, base: f64| {
            Rc::new(
                (0..=seconds)
                    .map(|second| {
                        (
                            f64::from(second) * 1000.0,
                            Some(base + f64::from(second % 7) * 5.0),
                        )
                    })
                    .collect::<Vec<_>>(),
            )
        };
        let readouts = |seconds: i32| {
            vec![
                MetricReadout {
                    caption: "CPU".to_owned(),
                    value: "37%".to_owned(),
                    reserved: "100%".to_owned(),
                    number: Some((37.0, 0, "%".to_owned())),
                    points: line(seconds, 30.0),
                    end: f64::from(seconds) * 1000.0,
                    graph: seconds >= 10,
                    scale: MetricScale::Fixed(100.0),
                    accent: true,
                },
                MetricReadout {
                    caption: "RAM".to_owned(),
                    value: "4.0G".to_owned(),
                    reserved: "999G".to_owned(),
                    number: Some((4.0, 1, "G".to_owned())),
                    points: line(seconds, 40.0),
                    end: f64::from(seconds) * 1000.0,
                    graph: seconds >= 10,
                    scale: MetricScale::Fixed(100.0),
                    accent: false,
                },
            ]
        };
        on_stage(
            vstack(S3)
                .tw(&tokens, &[items(Align::Start)])
                .child(
                    pill([metric_readouts(&readouts(60))])
                        .horizontal_padding(space::BAR_PRIMARY_PAD)
                        .interactive(),
                )
                .child(
                    pill([metric_readouts(&readouts(3))])
                        .horizontal_padding(space::BAR_PRIMARY_PAD)
                        .interactive(),
                ),
        )
    },
)];

pub const DESK_TABLE: &[Spec] = &[Spec::live("Rows, a sort heading, a menu", || {
    let tokens = use_tokens();
    let mut sorted = use_state(|| 0usize);
    let rows = use_hook(|| {
        Rc::new(
            ["gnoblin", "foot", "firefox", "pipewire", "bash"]
                .iter()
                .enumerate()
                .map(|(at, name)| ((*name).to_owned(), at as f64 * 3.5))
                .collect::<Vec<_>>(),
        )
    });
    let label = |at: usize, title: &str| DeskHeading {
        label: if sorted() == at {
            format!("{title} \u{2193}")
        } else {
            title.to_owned()
        },
        sorted: sorted() == at,
    };
    on_stage(
        rect().tw(&tokens, &[w(Dim::Box24), h(Dim::Box24)]).child(
            desk_table(
                rows,
                vec![DeskColumn::flex(80.0), DeskColumn::fixed(76.0).align_end()],
                |row: &(String, f64)| row.0.clone(),
                |row, tokens| {
                    vec![
                        table_text(tokens, DESK_TEXT, row.0.clone()),
                        table_text(tokens, DESK_TEXT, format!("{:.1}%", row.1)),
                    ]
                },
            )
            .headings(vec![label(0, "Name"), label(1, "CPU")])
            .on_sort(move |column: usize| sorted.set(column))
            .row_menu(|keys: &[String]| vec![menu_item(format!("End {}", keys.len()), |()| {})])
            .label("Processes"),
        ),
    )
})];

pub const SYMBOLIC: &[Spec] = &[Spec::forced(
    "By name, with an alias and a fallback",
    || {
        let tokens = use_tokens();
        let mut row = hstack(S3).tw(&tokens, &[wrap(S3)]);
        for name in [
            "battery-level-10-symbolic",
            "battery-level-50-charging-symbolic",
            "battery-level-100-charged-symbolic",
            "network-wireless-signal-weak-symbolic",
            "audio-volume-muted-symbolic",
            "audio-headset-symbolic",
            "no-such-icon-symbolic",
        ] {
            row = row.child(symbolic_icon(name).size(IconSize::Large));
        }
        on_stage(row)
    },
)];

// ---- Popups ---------------------------------------------------------------

pub const POPUP: &[Spec] = &[
    Spec::forced("A card drawn in the tree", || {
        let tokens = use_tokens();
        on_stage(
            popup_card(
                vstack(S2)
                    .child(DESK_HEADING.label(&tokens, "Network"))
                    .child(DESK_CAPTION.label(&tokens, "Connected to Home"))
                    .child(control_switch(true, |_| {})),
            )
            .width(Dim::Menu),
        )
    }),
    Spec::forced("Flat palette", || {
        let tokens = use_tokens();
        on_flat_stage(
            popup_card(
                vstack(S2)
                    .child(DESK_HEADING.label(&tokens, "Network"))
                    .child(DESK_CAPTION.label(&tokens, "Opaque, no shadow or blur")),
            )
            .width(Dim::Menu),
        )
    }),
    Spec::forced("The chrome a host draws", || {
        let tokens = use_tokens();
        let chrome = PopupChrome::of(&tokens);
        let hex = |bytes: [u8; 4]| {
            colour_to_hex(bingux_ui::style::colour_from_argb(
                bytes[3], bytes[0], bytes[1], bytes[2],
            ))
        };
        let mut lines = vec![
            format!(
                "radius {} px, padding {} px, width {} px",
                chrome.radius, chrome.padding, chrome.width
            ),
            format!("surface {}", hex(chrome.surface)),
            format!(
                "outline {}, outside {}",
                hex(chrome.outline),
                hex(chrome.outer_outline)
            ),
            format!("blur under the card: {}", chrome.blur),
            format!(
                "opens in {} ms, closes in {} ms",
                chrome.open_ms, chrome.close_ms
            ),
            format!("shadow reaches {} px", chrome.shadow_reach()),
        ];
        for layer in &chrome.shadows {
            lines.push(format!(
                "shadow y {} blur {} spread {} at {}",
                layer.y, layer.blur, layer.spread, layer.opacity
            ));
        }
        let open = chrome.open_at(chrome.open_ms as f32 / 2.0);
        lines.push(format!(
            "half open: scale {:.3}, opacity {:.3}",
            open.scale, open.opacity
        ));
        lines.push(format!(
            "{} shadow layers in POPUP_SHADOW",
            POPUP_SHADOW.len()
        ));
        let mut column = vstack(S1);
        for line in lines {
            column = column.child(typography::CODE.label(&tokens, line));
        }
        column.into_element()
    }),
];

pub const TOOLTIP: &[Spec] = &[
    Spec::forced("A line and a wrapped line", || {
        on_stage(
            vstack(S3)
                .child(tooltip_bubble("Volume: 40%"))
                .child(tooltip_bubble(
                    "A longer explanation that does not fit on one line and so wraps inside the bubble",
                )),
        )
    }),
    Spec::forced("With details and a hint", || {
        on_stage(
            tooltip_bubble("Sound output")
                .details([
                    TooltipDetail {
                        icon: Some("org.gnome.Nautilus".into()),
                        label: "Files".into(),
                        value: "Built-in speakers".into(),
                    },
                    TooltipDetail {
                        icon: None,
                        label: "Headphones".into(),
                        value: "Connected over Bluetooth".into(),
                    },
                ])
                .supporting("Scroll to change the volume"),
        )
    }),
    Spec::forced("One line, cut short", || {
        on_stage(
            tooltip_bubble("A very long single line that is cut with an ellipsis at the end of it")
                .single_line()
                .max_width(Dim::Menu),
        )
    }),
    Spec::forced("Usage colours", || {
        let tokens = use_tokens();
        on_stage(card(vec![
            hstack(S3)
                .children([50.0, 85.0, 97.0].map(|percent| {
                    DESK_TEXT_STRONG
                        .in_ink(Ink::Desk(usage_paint(percent, DeskPaint::Text)))
                        .label(&tokens, format!("{percent}%"))
                        .into_element()
                }))
                .into_element(),
        ]))
    }),
];

pub const STATUS_INDICATOR: &[Spec] = &[Spec::live("Shown and hidden", || {
    let mut shown = use_state(|| true);
    on_stage(card(vec![
        hstack(S3)
            .tw(&use_tokens(), &[items(Align::Center)])
            .child(status_indicator(
                "network-wireless-signal-excellent-symbolic",
                "Wi-Fi",
            ))
            .child(status_indicator("audio-volume-high-symbolic", "Volume").shown(shown()))
            .child(status_indicator("bluetooth-active-symbolic", "Bluetooth").available(false))
            .child(desk_button("Toggle", move |_: ()| shown.set(!shown())))
            .into_element(),
    ]))
})];

pub const DESK_SPINNER: &[Spec] = &[Spec::live("Sizes and inks", || {
    on_stage(card(vec![
        hstack(S4)
            .tw(&use_tokens(), &[items(Align::Center)])
            .child(desk_spinner().size(16.0))
            .child(desk_spinner())
            .child(desk_spinner().size(40.0).ink(DeskPaint::Text))
            .into_element(),
    ]))
})];

pub const NOTIFICATION_BADGE: &[Spec] = &[Spec::live("Counts and the archive pulse", || {
    let mut count = use_state(|| 4_i64);
    let mut pulse = use_state(|| 0_u64);
    on_stage(card(vec![
        hstack(S3)
            .tw(&use_tokens(), &[items(Align::Center)])
            .child(notification_badge(count()).pulse(pulse()))
            .child(desk_button("+1", move |_: ()| count.set(count() + 1)))
            .child(desk_button("Pulse", move |_: ()| pulse.set(pulse() + 1)))
            .child(desk_button("+100", move |_: ()| count.set(count() + 100)))
            .into_element(),
    ]))
})];

pub const ACTIVITY_INDICATOR: &[Spec] = &[Spec::forced(
    "Recording, saving, sharing and the unfilled marks",
    || {
        on_stage(card(vec![
            hstack(S2)
                .tw(&use_tokens(), &[items(Align::Center)])
                .child(
                    activity_indicator("0:12  Stop")
                        .filled(true)
                        .colour(DeskPaint::RecordingIndicator)
                        .trailing_icon("media-playback-stop-symbolic")
                        .on_press(|_: ()| {}),
                )
                .child(
                    activity_indicator("Saving\u{2026}")
                        .filled(true)
                        .colour(DeskPaint::SavingIndicator)
                        .trailing_icon("document-save-symbolic"),
                )
                .child(
                    activity_indicator("")
                        .filled(true)
                        .colour(DeskPaint::PrivacyIndicator)
                        .icon("screen-shared-symbolic")
                        .trailing_icon("media-playback-stop-symbolic")
                        .on_press(|_: ()| {}),
                )
                .child(activity_indicator("").icon("camera-web-symbolic"))
                .child(activity_indicator("").icon("audio-input-microphone-symbolic"))
                .child(activity_indicator("").icon("find-location-symbolic"))
                .into_element(),
        ]))
    },
)];

pub const SCOPE: &[Spec] = &[Spec::forced("A stage under the shell's density", || {
    let tokens = use_tokens();
    on_stage(DESK_TEXT.label(
        &tokens,
        "Everything inside is laid out at the regular size class and a mouse, in the shell's dark palette",
    ))
})];

pub const CONTROL_ROW: &[Spec] = &[
    Spec::live("Rows", || {
        on_stage(card(vec![
            control_row("Output")
                .icon("audio-speakers-symbolic")
                .selected(true)
                .into_element(),
            control_row("Speakers")
                .subtitle("Built-in audio")
                .icon("audio-speakers-symbolic")
                .chevron()
                .into_element(),
            control_row("Shut Down")
                .icon("system-shutdown-symbolic")
                .destructive()
                .into_element(),
            control_row("Pair with this device")
                .icon("bluetooth-active-symbolic")
                .action("Pair\u{2026}", |()| {})
                .into_element(),
        ]))
    }),
    Spec::live("Tiles", || {
        on_stage(card(vec![
            hstack(S2)
                .child(
                    control_row("Bluetooth")
                        .subtitle("On")
                        .icon("bluetooth-active-symbolic")
                        .shape(RowShape::Tile)
                        .passive()
                        .toggle(true, |_: bool| {})
                        .chevron(),
                )
                .child(
                    control_row("Do not disturb")
                        .icon("notifications-disabled-symbolic")
                        .shape(RowShape::CompactTile)
                        .passive()
                        .toggle(false, |_: bool| {}),
                )
                .into_element(),
            control_row("VPN")
                .subtitle("Disconnected")
                .icon("network-vpn-symbolic")
                .surface()
                .passive()
                .chevron()
                .into_element(),
        ]))
    }),
];

pub const LIST_SECTION: &[Spec] = &[Spec::live("A titled run of rows", || {
    on_stage(card(vec![
        list_section(
            "Nearby",
            vec![
                control_row("Speakers")
                    .icon("audio-speakers-symbolic")
                    .into_element(),
                control_row("Headphones")
                    .subtitle("Connected")
                    .icon("audio-headphones-symbolic")
                    .into_element(),
            ],
        )
        .into_element(),
    ]))
})];

pub const TABLE: &[Spec] = &[Spec::live("Header, rows, a selection and a menu", || {
    let names = [("Name", 150.0), ("State", 90.0), ("OS", 80.0)];
    let columns = || {
        names
            .iter()
            .map(|(key, width)| TableColumn::new(*key, *width))
            .collect::<Vec<_>>()
    };
    let width: f32 = names.iter().map(|(_, width)| width).sum();
    let line = |name: &str, state: &str, tone: DeskPaint, system: &str| {
        rect()
            .horizontal()
            .width(Size::px(width))
            .height(Size::fill())
            .child(table_cell(name, 150.0, DeskPaint::Text))
            .child(table_cell(state, 90.0, tone))
            .child(table_cell(system, 80.0, DeskPaint::Muted))
            .into_element()
    };
    on_stage(card(vec![
        table_header(columns(), Some("Name".to_owned()), false, |_: String| {}).into_element(),
        table_row(
            line("laptop", "Online", DeskPaint::Success, "macOS"),
            width,
            34.0,
        )
        .selected(true)
        .into_element(),
        table_row(
            line("phone", "Offline", DeskPaint::Muted, "android"),
            width,
            34.0,
        )
        .menu(vec![menu_item("Copy address", |()| {})])
        .into_element(),
        table_row(
            line("server", "Online", DeskPaint::Success, "linux"),
            width,
            34.0,
        )
        .enabled(false)
        .into_element(),
    ]))
})];

pub const MEDIA_CARD: &[Spec] = &[
    Spec::live("Nothing playing", || {
        on_stage(card(vec![
            compact_media_card(CompactMediaState::default(), |_: CompactMediaAction| {})
                .into_element(),
        ]))
    }),
    Spec::live("Playing", || {
        on_stage(card(vec![
            compact_media_card(
                CompactMediaState {
                    title: "A track".to_owned(),
                    artist: "An artist".to_owned(),
                    identity: "Music".to_owned(),
                    playing: true,
                    position: 42.0,
                    length: Some(180.0),
                    can_play: true,
                    can_previous: true,
                    can_next: true,
                    can_seek: true,
                    ..CompactMediaState::default()
                },
                |_: CompactMediaAction| {},
            )
            .players(2, 0)
            .into_element(),
        ]))
    }),
];

// ---- Notifications --------------------------------------------------------

fn sample_card(summary: &str, body: &str) -> CardData {
    CardData {
        app_name: "Files".to_owned(),
        summary: summary.to_owned(),
        body: body.to_owned(),
        time: "17:00".to_owned(),
        time_spoken: "17:00".to_owned(),
        ..CardData::default()
    }
}

pub const NOTIFICATION: &[Spec] = &[
    Spec::forced("A toast with a button and its expiry ring", || {
        let mut data = sample_card("Download finished", "report.pdf was saved to Downloads");
        data.actions = vec![CardAction {
            key: "open".to_owned(),
            label: "Open".to_owned(),
        }];
        data.clickable = true;
        on_stage(notification_card(data).expiry(Some(0.4)))
    }),
    Spec::forced("A card of the history, and a group of three", || {
        on_stage(notification_history(vec![
            HistoryGroup {
                key: "files".to_owned(),
                cards: vec![
                    (
                        "a".to_owned(),
                        sample_card("Download finished", "report.pdf"),
                    ),
                    ("b".to_owned(), sample_card("Copy finished", "12 files")),
                    ("c".to_owned(), sample_card("Trash emptied", "")),
                ],
                expanded: false,
            },
            HistoryGroup {
                key: "mail".to_owned(),
                cards: vec![(
                    "d".to_owned(),
                    sample_card("New message", "Lunch on Friday?"),
                )],
                expanded: false,
            },
        ]))
    }),
    Spec::forced("An expanded group, and no notifications", || {
        on_stage(
            vstack(S4)
                .child(notification_history(vec![HistoryGroup {
                    key: "files".to_owned(),
                    cards: vec![
                        (
                            "a".to_owned(),
                            sample_card("Download finished", "report.pdf"),
                        ),
                        ("b".to_owned(), sample_card("Copy finished", "12 files")),
                    ],
                    expanded: true,
                }]))
                .child(notification_history(Vec::new())),
        )
    }),
    Spec::forced("Flat palette", || {
        on_flat_stage(notification_card(sample_card(
            "Download finished",
            "report.pdf",
        )))
    }),
];

// ---- The on-screen display ------------------------------------------------

pub const OSD: &[Spec] = &[
    Spec::forced("Volume, a muted volume and a microphone", || {
        on_stage(
            vstack(S4)
                .child(osd_card(OsdReading::new(
                    "audio-volume-medium-symbolic",
                    "Speakers",
                    0.63,
                    1.0,
                )))
                .child(osd_card(OsdReading::new(
                    "audio-volume-muted-symbolic",
                    "Speakers",
                    0.0,
                    1.0,
                )))
                .child(osd_card(OsdReading::new(
                    "microphone-sensitivity-medium-symbolic",
                    "",
                    0.63,
                    1.0,
                ))),
        )
    }),
    Spec::forced(
        "A status, an amplified level and an unavailable action",
        || {
            on_stage(
                vstack(S4)
                    .child(osd_card(OsdReading::status(
                        "display-brightness-symbolic",
                        "",
                    )))
                    .child(osd_card(OsdReading::new(
                        "audio-volume-overamplified-symbolic",
                        "Speakers",
                        1.25,
                        1.5,
                    )))
                    .child(osd_card(OsdReading::status(
                        "action-unavailable-symbolic",
                        "Brightness",
                    ))),
            )
        },
    ),
    Spec::forced("Flat palette", || {
        on_flat_stage(osd_card(OsdReading::new(
            "audio-volume-high-symbolic",
            "Speakers",
            0.8,
            1.0,
        )))
    }),
    Spec::forced("The lock screen's colours", || {
        on_stage(
            osd_card(OsdReading::new(
                "audio-volume-high-symbolic",
                "Speakers",
                0.55,
                1.0,
            ))
            .palette(bingux_ui::style::desktop::OsdPalette::session()),
        )
    }),
];

// ---- The lock screen ------------------------------------------------------

fn lock_field(text: FieldText, enabled: bool, focused: bool) -> FieldView {
    FieldView {
        prompt: "Password".to_owned(),
        text,
        enabled,
        focused,
        submit_label: "Unlock".to_owned(),
        backdrop: None,
    }
}

/// The width the card specimens are laid out at: narrower than the 480 px the lock gives it, so the sizes show.
const LOCK_CARD_WIDTH: f32 = 360.0;

fn lock_card(status: &str, error: bool, field: FieldView, retry: bool) -> Element {
    session_card(
        CardView {
            name: "Ada Lovelace".to_owned(),
            picture: None,
            status: status.to_owned(),
            error,
            field,
            retry,
            shakes: 0,
        },
        |()| {},
        |()| {},
    )
    .width(LOCK_CARD_WIDTH)
    .into_element()
}

pub const SESSION: &[Spec] = &[
    Spec::forced(
        "The card: a prompt, an answer being typed and a refusal",
        || {
            on_stage(
                vstack(S4)
                    .child(lock_card(
                        "Password:",
                        false,
                        lock_field(FieldText::Masked(0), true, true),
                        false,
                    ))
                    .child(lock_card(
                        "Password:",
                        false,
                        lock_field(FieldText::Masked(9), true, true),
                        false,
                    ))
                    .child(lock_card(
                        "Authentication failed",
                        true,
                        lock_field(FieldText::Masked(0), false, false),
                        true,
                    )),
            )
        },
    ),
    Spec::forced("An answer that is shown, the clock and the avatar", || {
        on_stage(
            vstack(S4)
                .child(session_field(
                    lock_field(FieldText::Visible("123456".to_owned()), true, true),
                    |()| {},
                ))
                .child(session_clock(ClockFace {
                    date: "Sun 20 Dec".to_owned(),
                    time: "5:44".to_owned(),
                    period: Some("PM".to_owned()),
                }))
                .child(session_avatar("Ada Lovelace", None)),
        )
    }),
    Spec::forced("The keyboard layout selector on the lock's bar", || {
        let layouts = |current: Option<usize>, busy: bool| LayoutView {
            choices: vec![
                LayoutChoice {
                    short: "en".to_owned(),
                    name: "English (UK)".to_owned(),
                },
                LayoutChoice {
                    short: "de".to_owned(),
                    name: "German".to_owned(),
                },
            ],
            current,
            busy,
            error: None,
            cycling: None,
        };
        on_stage(
            hstack(S4)
                .child(session_layout_pill(layouts(Some(0), false), |_| {}, |_| {}))
                .child(session_layout_pill(layouts(Some(1), false), |_| {}, |_| {}))
                .child(session_layout_pill(layouts(None, true), |_| {}, |_| {})),
        )
    }),
    Spec::forced("Flat palette", || {
        on_flat_stage(lock_card(
            "Password:",
            false,
            lock_field(FieldText::Masked(4), true, true),
            false,
        ))
    }),
];

// ---- The login screen -----------------------------------------------------

fn greeter_rows() -> Vec<AccountRow> {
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
        row(1003, "Dana Frost", "Unavailable", false, false, false),
    ]
}

fn greeter_progress(
    label: &str,
    count: &str,
    percent: u32,
    failed: bool,
    indeterminate: bool,
) -> Element {
    session_progress(
        ProgressView {
            label: label.to_owned(),
            count: count.to_owned(),
            percent,
            indeterminate,
            failed,
            detail: None,
            actions: true,
        },
        |_| {},
    )
    .into_element()
}

/// The specimen's 16:9 display, a laptop's, under a 32 px bar.
const KIOSK_DISPLAY: (f32, f32) = (1280.0, 800.0);

fn kiosk_specimen(wide: bool) -> Element {
    let metrics = if wide {
        KioskMetrics::wide(KIOSK_DISPLAY, 32.0)
    } else {
        KioskMetrics::compact(KIOSK_DISPLAY, 32.0, 120.0)
    };
    let chrome = KioskChrome {
        title: "Welcome to Bingux".to_owned(),
        lead: "Choose a language for the installer and the installed system.".to_owned(),
        back: true,
        primary: "Continue".to_owned(),
        secondary: "Try Bingux".to_owned(),
        secondary_visible: true,
        ..KioskChrome::default()
    };
    let body = rect()
        .width(Size::fill())
        .child(
            kiosk_option("English (United Kingdom)", 1.0, |()| {})
                .selected(true)
                .ticked(true),
        )
        .child(kiosk_option("Deutsch (Deutschland)", 1.0, |()| {}).detail("German"));
    desktop_scope(
        kiosk_screen(
            metrics,
            kiosk_card(metrics, chrome, body, |_: KioskEvent| {}),
        )
        .into_element(),
    )
    .into_element()
}

pub const KIOSK: &[Spec] = &[
    Spec::forced("The wide card on a screen", || kiosk_specimen(true)),
    Spec::forced("The compact card on a narrow screen", || {
        kiosk_specimen(false)
    }),
    Spec::live("A page change fades and slides", || {
        let tokens = use_tokens();
        let mut second = use_state(|| false);
        let page = |text: &'static str| kiosk_text(text, 1.0).tone(KioskTone::Text).into_element();
        on_stage(
            rect()
                .tw(&tokens, &[flex_col(), gap(S4), w(Dim::Menu)])
                .child(session_button("Next page", move |()| second.set(!second())))
                .child(
                    rect()
                        // ui-lint: allow(a specimen's own size: the stack fills the room it is given)
                        .height(Size::px(60.0))
                        .child(kiosk_page_stack(
                            if second() { "two" } else { "one" },
                            true,
                            if second() {
                                page("The second page")
                            } else {
                                page("The first page")
                            },
                        )),
                ),
        )
    }),
    Spec::forced("Notices, one for each tone", || {
        let tokens = use_tokens();
        on_stage(
            rect()
                .tw(&tokens, &[flex_col(), gap(S2), w(Dim::Menu)])
                .child(kiosk_notice(
                    KioskTone::Info,
                    "Good to know",
                    "Nothing is written until you confirm.",
                    1.0,
                ))
                .child(kiosk_notice(
                    KioskTone::Success,
                    "Ready",
                    "The disk has room.",
                    1.0,
                ))
                .child(kiosk_notice(
                    KioskTone::Warning,
                    "Check the clock",
                    "The time zone is a guess.",
                    1.0,
                ))
                .child(kiosk_notice(
                    KioskTone::Danger,
                    "This erases data",
                    "Installing erases the whole disk.",
                    1.0,
                )),
        )
    }),
    Spec::live("Choice rows, a switch row and a field", || {
        let tokens = use_tokens();
        let mut name = use_state(|| "bingux".to_owned());
        let mut on = use_state(|| true);
        on_stage(
            rect()
                .tw(&tokens, &[flex_col(), gap(S2), w(Dim::Menu)])
                .child(
                    kiosk_option("English (United Kingdom)", 1.0, |()| {})
                        .selected(true)
                        .ticked(true),
                )
                .child(
                    kiosk_option("Keyboard", 1.0, |()| {})
                        .detail("Not available")
                        .enabled(false),
                )
                .child(
                    kiosk_switch_row("Set the clock automatically", on(), 1.0, move |value| {
                        on.set(value)
                    })
                    .note("Uses the network."),
                )
                .child(
                    kiosk_field(name.read().clone(), 1.0, move |text: String| name.set(text))
                        .caption("Computer name")
                        .placeholder("bingux"),
                ),
        )
    }),
    Spec::forced("A badge and the chips of what a card holds", || {
        on_stage(
            vstack(S2).child(kiosk_badge("Selected", 1.0)).child(
                hstack(S2)
                    .child(kiosk_chip("sda1  vfat  512 MiB", 1.0))
                    .child(kiosk_chip("sda2  ntfs  200 GiB  Windows 11", 1.0))
                    .child(
                        kiosk_chip("free 150 GiB", 1.0)
                            .tone(KioskTone::Muted)
                            .outlined(),
                    ),
            ),
        )
    }),
    Spec::forced("A scrolling body and the install log", || {
        let tokens = use_tokens();
        let rows = rect()
            .width(Size::fill())
            .children((0..12).map(|row| kiosk_text(format!("Row {row}"), 1.0).into_element()));
        let lines: Vec<String> = (0..40).map(|n| format!("[copy] line {n}")).collect();
        on_stage(
            rect()
                .tw(&tokens, &[flex_col(), gap(S4), w(Dim::Menu)])
                .child(
                    rect()
                        // ui-lint: allow(a specimen's own size: the body is as tall as the page it scrolls in)
                        .height(Size::px(120.0))
                        .child(kiosk_scroll(rows, 1.0)),
                )
                .child(kiosk_log(Rc::new(lines), 1.0, 120.0)),
        )
    }),
];

pub const GREETER: &[Spec] = &[
    Spec::forced("The buttons and the network mark of the corners", || {
        on_stage(
            hstack(S2)
                .child(session_button("Switch user", |()| {}).icon("avatar-default-symbolic"))
                .child(session_button("Back to Alex Morgan", |()| {}).icon("go-previous-symbolic"))
                .child(session_button("Retry", |()| {}).primary(true))
                .child(
                    session_button("", |()| {})
                        .icon("system-shutdown-symbolic")
                        .name("Power options"),
                )
                .child(session_button("Disabled", |()| {}).enabled(false))
                .child(session_network_pill(NetworkState::Wired))
                .child(session_network_pill(NetworkState::Wifi))
                .child(session_network_pill(NetworkState::Offline)),
        )
    }),
    Spec::forced("Startup progress: working, counted and failed", || {
        let tokens = use_tokens();
        on_stage(
            rect()
                .tw(&tokens, &[flex_col(), gap(S4), w(Dim::Menu)])
                .child(greeter_progress("Authenticating", "", 0, false, true))
                .child(greeter_progress(
                    "Preparing displays",
                    "1 of 2",
                    45,
                    false,
                    false,
                ))
                .child(greeter_progress(
                    "The desktop did not start in time",
                    "",
                    40,
                    true,
                    false,
                )),
        )
    }),
    Spec::live("The account list", || {
        let tokens = use_tokens();
        let mut open = use_state(|| true);
        on_stage(
            rect()
                .tw(&tokens, &[flex_col(), gap(S2)])
                .child(session_button(
                    if open() {
                        "Close the list"
                    } else {
                        "Open the list"
                    },
                    move |()| open.set(!open()),
                ))
                .child(
                    rect()
                        // ui-lint: allow(a specimen's own size: the sheet is placed against the surface it is drawn in)
                        .width(Size::px(520.0))
                        // ui-lint: allow(a specimen's own size: the sheet is placed against the surface it is drawn in)
                        .height(Size::px(360.0))
                        .child(account_sheet(
                            SheetView {
                                open: open(),
                                rows: greeter_rows(),
                            },
                            move |event: SheetEvent| {
                                if event == SheetEvent::Dismiss {
                                    open.set(false);
                                }
                            },
                        )),
                ),
        )
    }),
    Spec::live("The power panel", || {
        let tokens = use_tokens();
        let mut open = use_state(|| true);
        on_stage(
            rect()
                .tw(&tokens, &[flex_col(), gap(S2)])
                .child(session_button("Power options", move |()| open.set(!open())))
                .child(
                    rect()
                        // ui-lint: allow(a specimen's own size: the panel is placed against the surface it is drawn in)
                        .width(Size::px(520.0))
                        // ui-lint: allow(a specimen's own size: the panel is placed against the surface it is drawn in)
                        .height(Size::px(300.0))
                        .child(power_panel(
                            PowerView { open: open() },
                            move |event: PowerEvent| {
                                if event == PowerEvent::Dismiss {
                                    open.set(false);
                                }
                            },
                        )),
                ),
        )
    }),
    Spec::forced("The light scheme and a flat palette", || {
        let tokens = use_tokens();
        let card = |scheme_light: bool| {
            session_look(
                SessionLook {
                    light: scheme_light,
                    accent: None,
                    reduce_motion: false,
                    wallpaper_shown: false,
                },
                rect()
                    .tw(&tokens, &[flex_col(), items(Align::Center), gap(S2)])
                    .child(session_spinner(false))
                    .child(rect().tw(&tokens, &[w(Dim::MenuList)]).child(session_card(
                        CardView {
                            name: "Robin Chen".to_owned(),
                            picture: None,
                            status: "Enter your password to sign in".to_owned(),
                            error: false,
                            field: FieldView {
                                prompt: "Password".to_owned(),
                                text: FieldText::Masked(0),
                                enabled: true,
                                focused: false,
                                submit_label: "Sign in".to_owned(),
                                backdrop: None,
                            },
                            retry: false,
                            shakes: 0,
                        },
                        |()| {},
                        |()| {},
                    ))),
            )
            .into_element()
        };
        on_flat_stage(hstack(S4).child(card(false)).child(card(true)))
    }),
];

// ---- The emoji picker -----------------------------------------------------

/// A page of emoji for a specimen: the glyph and its name.
fn emoji_sample(count: usize) -> std::rc::Rc<Vec<EmojiCell>> {
    const ROWS: [(&str, &str); 24] = [
        ("😀", "grinning face"),
        ("😃", "grinning face with big eyes"),
        ("😄", "grinning face with smiling eyes"),
        ("😁", "beaming face with smiling eyes"),
        ("😆", "grinning squinting face"),
        ("😅", "grinning face with sweat"),
        ("🤣", "rolling on the floor laughing"),
        ("😂", "face with tears of joy"),
        ("🙂", "slightly smiling face"),
        ("🙃", "upside-down face"),
        ("😉", "winking face"),
        ("😊", "smiling face with smiling eyes"),
        ("😇", "smiling face with halo"),
        ("🥰", "smiling face with hearts"),
        ("😍", "smiling face with heart-eyes"),
        ("🤩", "star-struck"),
        ("😘", "face blowing a kiss"),
        ("😗", "kissing face"),
        ("☺️", "smiling face"),
        ("😚", "kissing face with closed eyes"),
        ("😙", "kissing face with smiling eyes"),
        ("🥲", "smiling face with tear"),
        ("😋", "face savoring food"),
        ("😛", "face with tongue"),
    ];
    std::rc::Rc::new(
        ROWS.iter()
            .cycle()
            .take(count)
            .map(|(emoji, name)| EmojiCell {
                emoji: (*emoji).to_string(),
                name: (*name).to_string(),
            })
            .collect(),
    )
}

fn emoji_view(cells: std::rc::Rc<Vec<EmojiCell>>) -> EmojiView {
    EmojiView {
        query: String::new(),
        cells,
        selected: 0,
        category: String::new(),
        tone: 0,
        tone_open: false,
        focus: EmojiFocus::Search,
        error: String::new(),
        empty: "No matching emoji".to_string(),
        hint: "Enter to insert".to_string(),
        reveal: 0,
        reset: 0,
    }
}

fn emoji_actions() -> EmojiActions {
    EmojiActions {
        on_query: EventHandler::new(|_: String| {}),
        on_hover: EventHandler::new(|_: usize| {}),
        on_choose: EventHandler::new(|_: usize| {}),
        on_category: EventHandler::new(|_: String| {}),
        on_tone_button: EventHandler::new(|()| {}),
        on_tone: EventHandler::new(|_: usize| {}),
        on_outside: EventHandler::new(|()| {}),
    }
}

fn emoji_card(view: EmojiView) -> Element {
    popup_card(emoji_picker(view, emoji_actions()).into_element())
        .draw(ChromeDraw::Tree)
        .width_px(EMOJI_CARD_WIDTH)
        .height_px(EMOJI_CARD_HEIGHT)
        .into_element()
}

pub const EMOJI: &[Spec] = &[
    Spec::forced("All emoji, the first chosen", || {
        on_stage(emoji_card(emoji_view(emoji_sample(64))))
    }),
    Spec::forced("The skin-tone row open, a tone chosen", || {
        let mut view = emoji_view(emoji_sample(64));
        view.tone = 3;
        view.tone_open = true;
        view.focus = EmojiFocus::ToneOption(3);
        on_stage(emoji_card(view))
    }),
    Spec::forced("The keyboard on a category, an emoji chosen", || {
        let mut view = emoji_view(emoji_sample(64));
        view.category = "Smileys & Emotion".to_string();
        view.selected = 9;
        view.focus = EmojiFocus::Category;
        on_stage(emoji_card(view))
    }),
    Spec::forced("No results and an error", || {
        let mut view = emoji_view(std::rc::Rc::new(Vec::new()));
        view.query = "zzz".to_string();
        let mut broken = emoji_view(std::rc::Rc::new(Vec::new()));
        broken.error = "Could not load emoji.".to_string();
        on_stage(vstack(S4).child(emoji_card(view)).child(emoji_card(broken)))
    }),
    Spec::forced("Flat palette", || {
        on_flat_stage(emoji_card(emoji_view(emoji_sample(64))))
    }),
];

// ---- The capture tool -------------------------------------------------------

/// The output a capture specimen stands for, and the close button's side.
const CAPTURE_OUTPUT: (f32, f32) = (480.0, 300.0);
const CAPTURE_CLOSE: f32 = 32.0;

fn capture_view(target: CaptureTarget) -> CaptureOverlayView {
    CaptureOverlayView {
        size: CAPTURE_OUTPUT,
        active: true,
        target,
        region: CaptureRect::new(120.0, 70.0, 240.0, 150.0),
        window: None,
        top: 0.0,
        message: String::new(),
        handle: None,
        picture: None,
    }
}

/// An output's worth of the desktop under a selector: the stage colour, which a shade reads over.
fn capture_output(child: impl IntoElement) -> Element {
    rect()
        .width(Size::px(CAPTURE_OUTPUT.0))
        .height(Size::px(CAPTURE_OUTPUT.1))
        .tw(&use_tokens(), &[bg(Paint::Desk(DeskPaint::Stage))])
        .child(child)
        .into_element()
}

fn capture_toolbar_view(pages: CapturePages, options: CaptureOptionsView) -> CaptureToolbarView {
    CaptureToolbarView {
        target: CaptureTarget::Region,
        kind: if options.video {
            CaptureKind::Recording
        } else {
            CaptureKind::Screenshot
        },
        window_enabled: true,
        kind_enabled: true,
        ready: true,
        shutter_enabled: true,
        cursor: false,
        pages,
        options,
    }
}

pub const CAPTURE: &[Spec] = &[
    Spec::forced("The selector over a region, a handle lit", || {
        let mut view = capture_view(CaptureTarget::Region);
        view.handle = Some(0);
        on_stage(capture_output(capture_overlay(view)))
    }),
    Spec::forced("The screen target", || {
        on_stage(capture_output(capture_overlay(capture_view(
            CaptureTarget::Screen,
        ))))
    }),
    Spec::forced("A window chosen, and a message", || {
        let mut view = capture_view(CaptureTarget::Window);
        view.window = Some(CaptureWindowView {
            rect: CaptureRect::new(60.0, 50.0, 300.0, 180.0),
            title: "Files".to_string(),
            icon: "org.gnome.Nautilus".to_string(),
        });
        view.message = "Live preview".to_string();
        on_stage(capture_output(capture_overlay(view)))
    }),
    Spec::forced("The recording guide", || {
        on_stage(capture_output(capture_guide(CaptureGuideView {
            size: CAPTURE_OUTPUT,
            region: CaptureRect::new(120.0, 70.0, 240.0, 150.0),
        })))
    }),
    Spec::forced("The toolbar, compact", || {
        on_stage(
            popup_card(
                capture_toolbar(
                    capture_toolbar_view(CapturePages::compact(), CaptureOptionsView::default()),
                    CaptureToolbarActions::inert(),
                )
                .into_element(),
            )
            .draw(ChromeDraw::Tree)
            .width_px(CAPTURE_COMPACT_WIDTH)
            .height_px(CAPTURE_COMPACT_HEIGHT),
        )
    }),
    Spec::forced(
        "The settings page, a screenshot's and a recording's",
        || {
            let shot = CaptureOptionsView::default();
            let video = CaptureOptionsView {
                video: true,
                audio_available: true,
                advanced: true,
                ..CaptureOptionsView::default()
            };
            let page = |options: CaptureOptionsView| {
                let height = capture_settings_height(&options);
                capture_toolbar(
                    capture_toolbar_view(CapturePages::settings(height), options),
                    CaptureToolbarActions::inert(),
                )
                .into_element()
            };
            on_stage(hstack(S4).child(page(shot)).child(page(video)))
        },
    ),
    Spec::forced("The close button", || {
        on_stage(
            rect()
                .width(Size::px(CAPTURE_CLOSE))
                .height(Size::px(CAPTURE_CLOSE))
                .child(capture_close_button(
                    EventHandler::new(|()| {}),
                    EventHandler::new(|_: Option<(AnchorRect, String)>| {}),
                )),
        )
    }),
    Spec::forced("Flat palette", || {
        on_flat_stage(capture_output(capture_overlay(capture_view(
            CaptureTarget::Region,
        ))))
    }),
];

// ---- Menus ----------------------------------------------------------------

/// A tray item's menu: plain rows, a ticked one, a submenu, a disabled one, two separators.
fn tray_menu() -> DeskMenu {
    desk_menu(vec![
        desk_menu_item("Open Mail", |_| {}),
        desk_menu_item("Preferences…", |_| {}),
        desk_menu_separator(),
        desk_menu_item("Do not disturb", |_| {}).checked(true),
        desk_submenu(
            "Share",
            vec![
                desk_menu_item("Mail", |_| {}),
                desk_menu_item("Messages", |_| {}),
                desk_menu_item("Copy link", |_| {}),
            ],
        ),
        desk_menu_item("Unavailable action", |_| {}).disabled(),
        desk_menu_separator(),
        desk_menu_item("Quit", |_| {}),
    ])
}

/// The desktop's menu: compact rows.
fn desktop_menu() -> DeskMenu {
    desk_menu(vec![
        desk_menu_item("Open Terminal", |_| {}),
        desk_menu_item("Bingux Settings", |_| {}),
        desk_menu_item("Display Settings", |_| {}),
        desk_menu_item("Change Background\u{2026}", |_| {}),
    ])
    .compact()
}

/// The window menu: compact rows with ticks and disabled rows.
fn window_menu() -> DeskMenu {
    desk_menu(vec![
        desk_menu_item("Hide", |_| {}),
        desk_menu_item("Maximize", |_| {}),
        desk_menu_item("Move", |_| {}),
        desk_menu_item("Resize", |_| {}).disabled(),
        desk_menu_separator(),
        desk_menu_item("Always on Top", |_| {}).checked(true),
        desk_menu_item("Always on visible workspace", |_| {}),
        desk_menu_separator(),
        desk_menu_item("Close", |_| {}),
    ])
    .compact()
}

/// The dock's app menu: a stack with a section, a window row with its buttons, one that is
/// loading.
fn dock_menu() -> DeskMenu {
    desk_menu(vec![
        desk_menu_item("Pin to dock", |_| {}),
        desk_menu_item("Launch new…", |_| {}),
        desk_menu_separator(),
        desk_menu_section("Terminal"),
        desk_menu_item("New window", |_| {}),
        desk_menu_separator(),
        desk_menu_section("Open windows"),
        desk_menu_item("user@host: ~", |_| {})
            .icon("org.gnome.Console")
            .selected(true)
            .button(desk_row_button(RowGlyph::More, "Window actions", |_| {}))
            .button(desk_row_button(RowGlyph::Close, "Close", |_| {})),
        desk_menu_item("Loading…", |_| {})
            .icon("org.gnome.Console")
            .loading(true),
    ])
    .stack()
    .compact()
    .fixed_width(280.0)
}

pub const MENU: &[Spec] = &[
    Spec::live(
        "A tray menu: rows, a tick, a submenu, a disabled row",
        || on_stage(desk_menu_card(tray_menu())),
    ),
    Spec::forced("The keyboard's row in a list", || {
        on_stage(desk_menu_card(tray_menu()).at(vec![], Some(1)))
    }),
    Spec::forced("A submenu is a page under a Back button", || {
        on_stage(desk_menu_card(tray_menu()).at(vec![4], None))
    }),
    Spec::forced("The same page with its first row lit", || {
        on_stage(desk_menu_card(tray_menu()).at(vec![4], Some(0)))
    }),
    Spec::forced("Compact rows: the desktop's menu", || {
        on_stage(desk_menu_card(desktop_menu()))
    }),
    Spec::forced("Compact rows: ticks after the label, disabled rows", || {
        on_stage(desk_menu_card(window_menu()))
    }),
    Spec::live(
        "The dock's app menu: sections, a window row, a loading row",
        || on_stage(desk_menu_card(dock_menu())),
    ),
    Spec::forced(
        "The dock's menu with the keyboard on a row (a ring)",
        || on_stage(desk_menu_card(dock_menu()).at(vec![], Some(7))),
    ),
    Spec::forced("The keyboard on a window row's button", || {
        on_stage(desk_menu_card(dock_menu()).at(vec![], Some(7)).button(1))
    }),
    Spec::forced("Flat palette: no shadow, opaque", || {
        on_flat_stage(desk_menu_card(tray_menu()).at(vec![], Some(0)))
    }),
    Spec::forced("The chrome a host draws", || {
        on_stage(desk_menu_card(tray_menu()).draw(ChromeDraw::Host))
    }),
    Spec::live("Opened at the pointer (right click)", || {
        let tokens = use_tokens();
        let overlays = use_overlays();
        on_stage(
            rect()
                .tw(
                    &tokens,
                    &[
                        w_full(),
                        h(Dim::Box24),
                        items(Align::Center),
                        justify(Align::Center),
                    ],
                )
                .on_pointer_down(move |event: Event<PointerEventData>| {
                    if matches!(
                        event.data(),
                        PointerEventData::Mouse(mouse) if mouse.button == Some(MouseButton::Right)
                    ) {
                        let at = event.global_location();
                        overlays.show_desk_menu(
                            DeskMenuAt::Desktop((at.x as f32, at.y as f32)),
                            desktop_menu(),
                        );
                    }
                })
                .child(DESK_CAPTION.label(&tokens, "Right-click for actions")),
        )
    }),
    Spec::forced("Where each kind of menu goes, and how it opens", || {
        let tokens = use_tokens();
        let motion = desktop_menu().motion(
            &tokens,
            DeskMenuAt::Below(AnchorRect::default()),
            (220.0, 160.0),
        );
        let mut lines = vec![
            "Desktop(point): corner at the pointer, slides, never flips".to_string(),
            "Point(point): 1 px clear of it, flips at an edge".to_string(),
            "Below(rect): 8 px under a control, right edges aligned".to_string(),
            "Above(rect): 8 px over a tile, centred".to_string(),
            format!(
                "kept clear: {} px at the sides, {} above, {} below",
                SAFE_AREA.left, SAFE_AREA.top, SAFE_AREA.bottom
            ),
            format!(
                "opens in {} ms from scale {} about {:?}, closes in {} ms",
                motion.open_ms, motion.from_scale, motion.origin, motion.close_ms
            ),
            "no pivot in the host: fades only".to_string(),
        ];
        let mut column = vstack(S1);
        for line in lines.drain(..) {
            column = column.child(typography::CODE.label(&tokens, line));
        }
        column.into_element()
    }),
];

// ---- The dock's tiles --------------------------------------------------------

/// A tile at `index` of the row: 72 px slots, 4 apart, with a section's 12 px added after `after_divider` tiles.
fn dock_tile(
    id: &str,
    index: usize,
    after_divider: bool,
    plate: Plate,
    body: Body,
    indicators: Indicators,
) -> Tile {
    Tile {
        id: id.to_owned(),
        x: index as f32 * 76.0 + if after_divider { 12.0 } else { 0.0 },
        slot: 72.0,
        shift: 0.0,
        slide: 0.0,
        opacity: 1.0,
        scale: 1.0,
        plate,
        ring: 0.0,
        body,
        indicators,
        name: id.to_owned(),
        description: String::new(),
    }
}

/// An app tile's body. `effects` is what the dock asks for on a renderer that draws the glass palette: the icon's shadow,
/// the ring cut round a badge and the grey of a failed launch; the flat palette of software rendering draws none.
fn dock_app(icon: &str, badges: Badges, effects: bool) -> Body {
    Body::App(AppBody {
        icon: icon.to_owned(),
        show_icon: true,
        label: None,
        faded: false,
        badges,
        effects,
    })
}

/// The dots of an app with `windows` windows, the `active`th one focused (`DockWindowIndicators.qml`).
fn dock_dots(windows: usize, active: usize) -> Indicators {
    let mut x = 0.0;
    let dots: Vec<Dot> = (0..windows)
        .map(|index| {
            let focused = index == active;
            let slot = if focused { 20.0 } else { 10.0 };
            let dot = Dot {
                x,
                slot,
                width: if focused { 16.0 } else { 6.0 },
                mix: if focused { 1.0 } else { 0.0 },
                opacity: 1.0,
                scale: 1.0,
            };
            x += slot;
            dot
        })
        .collect();
    Indicators {
        width: x,
        pill: None,
        dots_opacity: 1.0,
        dots,
        viewport: (0.0, x),
        scroll: 0.0,
        more_before: 0.0,
        more_after: 0.0,
        label: format!("{windows} windows"),
    }
}

/// The strip in its surface, with the fill the picture holds (the host adds the outlines and the blur).
fn dock_surface(tiles: Vec<Tile>, divider: Option<(f32, f32)>) -> Element {
    let width = tiles.last().map_or(0.0, |tile| tile.x + tile.slot) + 16.0;
    filled_dock_strip(dock_strip(DockStrip {
        icon: 56.0,
        item: 72.0,
        width,
        height: 88.0,
        origin: 8.0,
        tiles,
        divider,
        accent: None,
    }))
    .into_element()
}

fn dock_row(plates: [Plate; 3], effects: bool) -> Element {
    let [first, second, third] = plates;
    dock_surface(
        vec![
            dock_tile(
                "files",
                0,
                false,
                first,
                dock_app("system-file-manager", Badges::default(), effects),
                dock_dots(1, 0),
            ),
            dock_tile(
                "terminal",
                1,
                false,
                second,
                dock_app("utilities-terminal", Badges::default(), effects),
                dock_dots(3, 1),
            ),
            dock_tile(
                "browser",
                2,
                true,
                third,
                dock_app("web-browser", Badges::default(), effects),
                Indicators::default(),
            ),
        ],
        Some((152.0 + 6.0, 1.0)),
    )
}

pub const DOCK_STRIP: &[Spec] = &[
    Spec::live(
        "Pinned and running apps: dots under the running ones, a divider",
        || on_stage(dock_row([Plate::Active, Plate::Clear, Plate::Clear], true)),
    ),
    Spec::forced(
        "A tile's plate: hover, held down, the focused app's",
        || {
            on_stage(dock_row(
                [Plate::Hover, Plate::Pressed, Plate::Active],
                true,
            ))
        },
    ),
    Spec::forced(
        "Badges: notifications, sound, a failed launch, a pin",
        || {
            on_stage(dock_surface(
                vec![
                    dock_tile(
                        "mail",
                        0,
                        false,
                        Plate::Clear,
                        dock_app(
                            "mail-unread",
                            Badges {
                                notifications: (7, 1.0),
                                ..Badges::default()
                            },
                            true,
                        ),
                        Indicators::default(),
                    ),
                    dock_tile(
                        "music",
                        1,
                        false,
                        Plate::Clear,
                        dock_app(
                            "multimedia-player",
                            Badges {
                                audio: 1.0,
                                ..Badges::default()
                            },
                            true,
                        ),
                        dock_dots(1, 0),
                    ),
                    dock_tile(
                        "broken",
                        2,
                        false,
                        Plate::Clear,
                        Body::App(AppBody {
                            icon: "application-x-executable".to_owned(),
                            show_icon: true,
                            label: None,
                            faded: true,
                            badges: Badges {
                                failure: 1.0,
                                ..Badges::default()
                            },
                            effects: true,
                        }),
                        Indicators::default(),
                    ),
                    dock_tile(
                        "new",
                        3,
                        false,
                        Plate::Clear,
                        dock_app(
                            "text-editor",
                            Badges {
                                pin: 1.0,
                                ..Badges::default()
                            },
                            true,
                        ),
                        Indicators::default(),
                    ),
                ],
                None,
            ))
        },
    ),
    Spec::forced("A tile that is a text label and an icon", || {
        on_stage(dock_surface(
            vec![dock_tile(
                "files",
                0,
                false,
                Plate::Clear,
                Body::App(AppBody {
                    icon: "system-file-manager".to_owned(),
                    show_icon: true,
                    label: Some("Files".to_owned()),
                    faded: false,
                    badges: Badges::default(),
                    effects: true,
                }),
                Indicators::default(),
            )],
            None,
        ))
    }),
    Spec::forced("Flat palette: the software renderer's opaque dock", || {
        on_flat_stage(dock_row([Plate::Active, Plate::Hover, Plate::Clear], false))
    }),
];

fn folder_cell(name: &str, plate: CellPlate) -> CardCell {
    CardCell {
        icon: "utilities-terminal".into(),
        name: name.into(),
        plate,
        focused: false,
        lifted: false,
        indicators: Indicators::default(),
        remove: None,
    }
}

fn folder_view(count: usize, pages: usize, options: f32, plates: &[CellPlate]) -> FolderCardView {
    let names = [
        "Terminal", "Files", "Music", "Notes", "Mail", "Maps", "Photos", "Clock", "Calendar",
    ];
    FolderCardView {
        geometry: CardGeometry::new(56.0, pages, count.min(FOLDER_PAGE_SIZE), options),
        name: "Tools".into(),
        rename: None,
        name_hover: false,
        count: format!("{count} apps"),
        count_strong: false,
        colour: "blue".into(),
        options_hover: false,
        pages: vec![CardPage {
            shift: 0.0,
            cells: (0..count.min(FOLDER_PAGE_SIZE))
                .map(|index| folder_cell(names[index % names.len()], plates[index % plates.len()]))
                .collect(),
        }],
        page: 0,
        swatches: [
            "blue", "teal", "green", "yellow", "orange", "red", "pink", "purple", "slate",
        ]
        .map(str::to_owned)
        .to_vec(),
        flight: 1.0,
        flying: Vec::new(),
        carried: Vec::new(),
        options_target: None,
        ungroup_label: "Ungroup".into(),
    }
}

/// The card in its material: the host draws the fill, so the specimen does.
fn folder_surface(view: FolderCardView) -> Element {
    let tokens = use_tokens();
    let chrome = FolderChrome::of(&tokens);
    let (width, height) = (view.geometry.width(), view.geometry.height());
    rect()
        .width(Size::px(width))
        .height(Size::px(height))
        .tw(
            &tokens,
            &[
                rounded_px(chrome.radius),
                fill(DeskPaint::Popup.color(&tokens)),
            ],
        )
        .child(folder_card(view))
        .into_element()
}

pub const FOLDER_CARD: &[Spec] = &[
    Spec::live(
        "An open folder: its apps in a grid, the focused one's plate",
        || {
            on_stage(folder_surface(folder_view(
                4,
                1,
                0.0,
                &[
                    CellPlate::Active,
                    CellPlate::Clear,
                    CellPlate::Clear,
                    CellPlate::Clear,
                ],
            )))
        },
    ),
    Spec::forced(
        "A plate under the pointer, and where a drag would drop",
        || {
            on_stage(folder_surface(folder_view(
                4,
                1,
                0.0,
                &[
                    CellPlate::Hover,
                    CellPlate::Drop,
                    CellPlate::Clear,
                    CellPlate::Clear,
                ],
            )))
        },
    ),
    Spec::forced("Nine apps and a second page: the dots", || {
        on_stage(folder_surface(folder_view(9, 2, 0.0, &[CellPlate::Clear])))
    }),
    Spec::forced("The options: the colours and Ungroup", || {
        on_stage(folder_surface(folder_view(4, 1, 1.0, &[CellPlate::Clear])))
    }),
];

pub const MENU_CARDS: &[Spec] = &[
    Spec::live("A player: art, title, a seek bar and three buttons", || {
        on_stage(rect().width(Size::px(MENU_CARD_WIDTH)).child(media_card(
            MediaView {
                title: "A song".into(),
                artist: "A band".into(),
                art: String::new(),
                playing: true,
                position: 83.0,
                length: 241.0,
                can_previous: true,
                can_toggle: true,
                can_next: true,
                can_seek: true,
                seeks: false,
            },
            |_: MediaAction| {},
        )))
    }),
    Spec::forced("A player of long video: the buttons seek", || {
        on_stage(rect().width(Size::px(MENU_CARD_WIDTH)).child(media_card(
            MediaView {
                title: "A film".into(),
                artist: "Video".into(),
                art: String::new(),
                playing: false,
                position: 1200.0,
                length: 7200.0,
                can_previous: true,
                can_toggle: true,
                can_next: false,
                can_seek: true,
                seeks: true,
            },
            |_: MediaAction| {},
        )))
    }),
    Spec::forced(
        "A notification of the app: the header, the text and a button",
        || {
            on_stage(
                rect().width(Size::px(MENU_CARD_WIDTH)).child(
                    notification_card(CardData {
                        app_name: "Mail".into(),
                        icon: "mail-unread".into(),
                        summary: "Lunch".into(),
                        body: "One o'clock, as usual. Bring the notes from the last meeting."
                            .into(),
                        time: "13:05".into(),
                        time_spoken: "13:05".into(),
                        actions: vec![CardAction {
                            key: "reply".into(),
                            label: "Reply".into(),
                        }],
                        clickable: true,
                        ..CardData::default()
                    })
                    .in_menu(MENU_CARD_WIDTH),
                ),
            )
        },
    ),
    Spec::forced(
        "A small picture stretches a short card to the header, the gap and the picture",
        || {
            on_stage(
                rect().width(Size::px(MENU_CARD_WIDTH)).child(
                    notification_card(CardData {
                        app_name: "Mail".into(),
                        icon: "mail-unread".into(),
                        summary: "Lunch".into(),
                        time: "13:05".into(),
                        time_spoken: "13:05".into(),
                        image: Some("/nonexistent/picture.png".into()),
                        ..CardData::default()
                    })
                    .in_menu(MENU_CARD_WIDTH),
                ),
            )
        },
    ),
    Spec::forced(
        "Five notifications: the list stops at 320 px and scrolls",
        || {
            let cards = (0..5)
                .map(|n| {
                    (
                        n,
                        notification_card(CardData {
                            app_name: "Mail".into(),
                            icon: "mail-unread".into(),
                            summary: format!("Message {n}"),
                            body: "One o'clock, as usual.".into(),
                            time: "13:05".into(),
                            time_spoken: "13:05".into(),
                            ..CardData::default()
                        })
                        .in_menu(MENU_CARD_WIDTH),
                    )
                })
                .collect();
            on_stage(notification_list(304.0, cards))
        },
    ),
];

// ---- The launcher ---------------------------------------------------------

fn plain(text: &str) -> Vec<MarqueeRun> {
    vec![MarqueeRun::plain(text)]
}

fn matched(before: &str, hit: &str, after: &str) -> Vec<MarqueeRun> {
    let mut runs = Vec::new();
    for (text, accent) in [(before, false), (hit, true), (after, false)] {
        if !text.is_empty() {
            runs.push(MarqueeRun {
                text: text.to_owned(),
                accent,
            });
        }
    }
    runs
}

pub const SEARCH_ROWS: &[Spec] = &[
    Spec::forced("An application row, selected, and one at rest", || {
        on_stage(
            vstack(S1)
                .child(
                    search_row(RowKind::Standard)
                        .icon(RowIcon::Symbolic("folder-symbolic".to_owned()))
                        .title(matched("", "Fi", "les"))
                        .subtitle(plain("Browse files and folders"))
                        .selected(true),
                )
                .child(
                    search_row(RowKind::Standard)
                        .icon(RowIcon::Symbolic("web-browser-symbolic".to_owned()))
                        .title(matched("", "Fi", "refox"))
                        .subtitle(plain("Browse the web")),
                ),
        )
    }),
    Spec::forced(
        "A result that is dimmed while the next query is awaited",
        || {
            on_stage(
                search_row(RowKind::Standard)
                    .icon(RowIcon::Symbolic("folder-symbolic".to_owned()))
                    .title(plain("Files"))
                    .subtitle(plain("Browse files and folders"))
                    .selected(true)
                    .enabled(false),
            )
        },
    ),
    Spec::forced("A web search, a calculation and the weather", || {
        on_stage(
            vstack(S1)
                .child(
                    search_row(RowKind::Web)
                        .icon(RowIcon::Symbolic("system-search-symbolic".to_owned()))
                        .title(plain("rust lifetimes"))
                        .engine("DuckDuckGo"),
                )
                .child(
                    search_row(RowKind::Calculation)
                        .icon(RowIcon::Symbolic(
                            "accessories-calculator-symbolic".to_owned(),
                        ))
                        .title(plain("42"))
                        .subtitle(plain("6 * 7")),
                )
                .child(
                    search_row(RowKind::Weather)
                        .icon(RowIcon::Symbolic("weather-clear-symbolic".to_owned()))
                        .title(plain("Weather"))
                        .subtitle(plain("Clear sky: 14 C (feels like 12 C), wind 9 km/h"))
                        .provider("Weather"),
                ),
        )
    }),
    Spec::forced(
        "A file row with a preview on offer, closed and open",
        || {
            on_stage(
                vstack(S1)
                    .child(
                        search_row(RowKind::Standard)
                            .icon(RowIcon::Symbolic("text-x-generic-symbolic".to_owned()))
                            .title(plain("notes.txt"))
                            .subtitle(plain("/home/user/notes.txt"))
                            .selected(true)
                            .preview(Some(RowPreview {
                                label: "Preview".to_owned(),
                                open: false,
                            })),
                    )
                    .child(
                        search_row(RowKind::Standard)
                            .icon(RowIcon::Symbolic("text-x-generic-symbolic".to_owned()))
                            .title(plain("notes.txt"))
                            .subtitle(plain("/home/user/notes.txt"))
                            .selected(true)
                            .preview(Some(RowPreview {
                                label: "Hide".to_owned(),
                                open: true,
                            })),
                    ),
            )
        },
    ),
];

pub const SEARCH_INPUT: &[Spec] = &[Spec::forced(
    "Empty, and typed with a hint and a status",
    || {
        on_stage(
            vstack(S1)
                .child(search_input(use_state(String::new)).placeholder("Search apps, files, web…"))
                .child(
                    search_input(use_state(|| "fi".to_owned()))
                        .hint("les")
                        .status("Searching")
                        .clear_label("Clear search"),
                ),
        )
    },
)];

pub const STATE_MESSAGES: &[Spec] = &[
    Spec::forced("Neutral, warning and danger", || {
        on_stage(
            vstack(S1)
                .child(
                    state_message(StateTone::Neutral, "system-search-symbolic", "No results")
                        .detail("Try a different word, or fewer words."),
                )
                .child(
                    state_message(
                        StateTone::Warning,
                        "network-offline-symbolic",
                        "Search is not available",
                    )
                    .detail("Search keeps trying to reconnect."),
                )
                .child(
                    state_message(StateTone::Danger, "dialog-error-symbolic", "Search failed")
                        .action("Try again", |()| {}),
                ),
        )
    }),
    Spec::live("Loading, without a glyph and stacked", || {
        on_stage(card(vec![
            state_message(StateTone::Neutral, "", "No paired devices").into_element(),
            state_message(StateTone::Neutral, "", "Looking for networks\u{2026}")
                .loading()
                .into_element(),
            state_message(
                StateTone::Danger,
                "dialog-error-symbolic",
                "Could not load connections",
            )
            .detail("Open Network settings to manage them.")
            .action("Try again", |()| {})
            .stacked()
            .into_element(),
        ]))
    }),
];

pub const SEARCH_PREVIEW: &[Spec] = &[Spec::forced("Loading, a message and text", || {
    on_stage(
        hstack(S4)
            .child(
                rect()
                    .tw_layout(&[w(Dim::DeskPreviewWidth), h(Dim::DeskPreviewHeight)])
                    .child(search_preview("report.pdf").summary("PDF document · 1.2 MiB")),
            )
            .child(
                rect()
                    .tw_layout(&[w(Dim::DeskPreviewWidth), h(Dim::DeskPreviewHeight)])
                    .child(
                        search_preview("archive.zip")
                            .body(PaneBody::Message(
                                "This file is too large to preview (20 MB limit).".to_owned(),
                            ))
                            .summary("ZIP archive · 40.0 MiB"),
                    ),
            )
            .child(
                rect()
                    .tw_layout(&[w(Dim::DeskPreviewWidth), h(Dim::DeskPreviewHeight)])
                    .child(
                        search_preview("notes.txt")
                            .summary("Plain text · 812 B")
                            .body(PaneBody::Text {
                                text: "A line of the file.\nAnother line.".to_owned(),
                                plain: true,
                            })
                            .label("Preview")
                            .controls_enabled(true)
                            .facts(vec![
                                PaneFact {
                                    label: "Modified".to_owned(),
                                    value: "21 Dec 2026, 10:00".to_owned(),
                                    middle: false,
                                },
                                PaneFact {
                                    label: "Where".to_owned(),
                                    value: "/home/user/Documents".to_owned(),
                                    middle: true,
                                },
                            ]),
                    ),
            ),
    )
})];

/// The side of the icon the burst specimen draws, before the burst grows it.
const BURST_ICON: f32 = 34.0;

pub const ICON_BURST: &[Spec] = &[Spec::forced("An icon at the start of its burst", || {
    on_stage(
        rect()
            .width(Size::px(burst_edge(BURST_ICON)))
            .height(Size::px(burst_edge(BURST_ICON)))
            .child(icon_burst(
                RowIcon::Symbolic("folder-symbolic".to_owned()),
                BURST_ICON,
            )),
    )
})];

// ---- The window switcher, the dialog and the display label ---------------------

/// The sizes of the windows of a strip: 16:9, a tall one and one that reports none.
const STRIP_SIZES: [(f32, f32); 3] = [(1280.0, 720.0), (600.0, 800.0), (0.0, 0.0)];

/// The cards of a strip, whose pictures are not there: the application's icon stands in for each.
fn strip_cards() -> Vec<SwitcherCard> {
    [
        ("Terminal", "org.gnome.Console"),
        ("Notes", "org.gnome.TextEditor"),
        (
            "A window with a rather long title that has to be cut",
            "org.gnome.Nautilus",
        ),
    ]
    .into_iter()
    .map(|(title, icon)| {
        let mut card = SwitcherCard::new(title, icon);
        card.placeholder = true;
        card
    })
    .collect()
}

/// The width of the output a specimen strip is laid out for: a strip is at most 40 % of its output wide
/// (`WindowSwitcher.qml:45`), and the page's column leaves 383 px inside the stage, so a 900 px output gives a strip of at most
/// 360 px. On a 1920 px output the strip would be wider than the column and the column would clip its cards.
const STRIP_OUTPUT_WIDTH: f32 = 900.0;

/// A strip of `cards` for windows of `sizes` on a `STRIP_OUTPUT_WIDTH` wide output, with card `selected` chosen.
fn strip(cards: Vec<SwitcherCard>, sizes: &[(f32, f32)], selected: usize) -> Element {
    window_switcher(
        cards,
        switcher_layout(sizes, Some(STRIP_OUTPUT_WIDTH)),
        selected,
    )
    .animated(false)
    .draw(ChromeDraw::Tree)
    .into_element()
}

pub const SWITCHER: &[Spec] = &[
    Spec::forced("Three windows, the second chosen", || {
        on_stage(strip(strip_cards(), &STRIP_SIZES, 1))
    }),
    Spec::forced("The audio and the notification badges on the icon", || {
        let mut cards = strip_cards();
        cards[0].audio = true;
        cards[1].notifications = 3;
        on_stage(strip(cards, &STRIP_SIZES, 0))
    }),
    Spec::forced("Nine windows wrap into rows", || {
        let cards = (1..=9)
            .map(|number| {
                let mut card = SwitcherCard::new(format!("Window {number}"), "org.gnome.Console");
                card.placeholder = true;
                card
            })
            .collect();
        on_stage(strip(cards, &[(600.0, 800.0); 9], 4))
    }),
    Spec::forced("Flat palette: opaque, no shadow", || {
        on_flat_stage(strip(strip_cards(), &STRIP_SIZES, 1))
    }),
];

/// A dialog specimen's width: the page's column leaves 383 px inside the stage, and the shell's dialog is 420 (480 for the
/// introduction), so the specimens are narrower than the card is.
const DIALOG_SPECIMEN_WIDTH: f32 = 380.0;

pub const DIALOG: &[Spec] = &[
    Spec::forced("A danger dialog: the safe button has the keyboard", || {
        on_stage(
            desk_dialog(
                "\u{201c}Notes\u{201d} is not responding",
                "You can wait for it to respond, or force it to quit. Unsaved work in this application is lost.",
            )
            .danger()
            .secondary("Wait", |()| {})
            .primary("Force Quit", |()| {})
            // ui-lint: allow(the specimen fits the page's column)
            .width(DIALOG_SPECIMEN_WIDTH)
            .draw(ChromeDraw::Tree),
        )
    }),
    Spec::forced("A disabled primary button", || {
        on_stage(
            desk_dialog(
                "Save the changes?",
                "They are lost if you close without saving.",
            )
            .secondary("Cancel", |()| {})
            .primary("Save", |()| {})
            .primary_enabled(false)
            // ui-lint: allow(the specimen fits the page's column)
            .width(DIALOG_SPECIMEN_WIDTH)
            .draw(ChromeDraw::Tree),
        )
    }),
    Spec::forced("A list of shortcuts, as the first-login card has", || {
        on_stage(
            desk_dialog(
                "Welcome to Bingux",
                "These shortcuts are set up for this desktop. You can open this again from Settings.",
            )
            .rows([
                ("Super", "Tap on its own to open search for apps, files and settings."),
                ("Alt + Tab", "Switch windows. Add Shift to go backwards."),
                ("Right-click wallpaper", "Change the background or display settings."),
            ])
            .secondary("Open Settings", |()| {})
            .primary("Got it", |()| {})
            // ui-lint: allow(the specimen fits the page's column, 383 px inside the stage, the card is 420 or 480 in the shell)
            .width(DIALOG_SPECIMEN_WIDTH)
            .draw(ChromeDraw::Tree),
        )
    }),
    Spec::forced("Switch rows: one on, one off, one without keys", || {
        on_stage(
            desk_dialog("Allow shortcuts for Recorder", "")
                .switch_rows([
                    desk_dialog_switch_row("Start recording", "CTRL+F9", true, |_: bool| {}),
                    desk_dialog_switch_row("Stop recording", "CTRL+F10", false, |_: bool| {}),
                    desk_dialog_switch_row("Pause", "No shortcut suggested", false, |_: bool| {})
                        .enabled(false),
                ])
                .secondary("Deny", |()| {})
                .primary("Allow", |()| {})
                // ui-lint: allow(the specimen fits the page's column)
                .width(DIALOG_SPECIMEN_WIDTH)
                .draw(ChromeDraw::Tree),
        )
    }),
    Spec::forced(
        "A title and a body and no buttons: the move and resize hint",
        || {
            on_stage(
                desk_dialog(
                    "Move",
                    "Arrow keys move the window. Return keeps it, Escape puts it back.",
                )
                // ui-lint: allow(the specimen fits the page's column)
                .width(DIALOG_SPECIMEN_WIDTH)
                .draw(ChromeDraw::Tree),
            )
        },
    ),
    Spec::forced("Flat palette: opaque, no shadow", || {
        on_flat_stage(
            desk_dialog("Quit the application?", "Unsaved work is lost.")
                .danger()
                .secondary("Wait", |()| {})
                .primary("Force Quit", |()| {})
                // ui-lint: allow(the specimen fits the page's column)
                .width(DIALOG_SPECIMEN_WIDTH)
                .draw(ChromeDraw::Tree),
        )
    }),
];

pub const LABEL: &[Spec] = &[
    Spec::forced("A number over a connector's name", || {
        on_stage(display_label(1, "HDMI-A-1").draw(ChromeDraw::Tree))
    }),
    Spec::forced("Two digits and a long name widen the card", || {
        on_stage(display_label(12, "DisplayPort-1-long-name").draw(ChromeDraw::Tree))
    }),
    Spec::forced("Flat palette: opaque, no shadow", || {
        on_flat_stage(display_label(2, "DP-1").draw(ChromeDraw::Tree))
    }),
];

pub const WORKSPACE_CHANGE: &[Spec] = &[
    Spec::forced("A number over the workspace's name", || {
        on_stage(workspace_change_card(2, "Work").draw(ChromeDraw::Tree))
    }),
    Spec::forced("A long name is cut short", || {
        on_stage(
            workspace_change_card(12, "A workspace whose name is far too long for its card")
                // ui-lint: allow(the specimen fits the page's column)
                .width(280.0)
                .draw(ChromeDraw::Tree),
        )
    }),
    Spec::forced("Flat palette: opaque, no shadow", || {
        on_flat_stage(workspace_change_card(1, "Main").draw(ChromeDraw::Tree))
    }),
];
