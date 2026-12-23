//! The calendar popup's content (`CalendarPopup.qml`, `CalendarMonthGrid.qml`, `CalendarPeriodPicker.qml`): today's date and the
//! Open Calendar button, the month card with its heading, Today and arrows, the 6 by 7 grid of 40 px cells or the period
//! picker, and the agenda of the selected day.

use std::rc::Rc;

use bingux_ui::calendar::Date;
use bingux_ui::component::ComponentName;
use bingux_ui::desktop::{desk_button, desk_icon_button};
use bingux_ui::embed::view::*;
use bingux_ui::motion::{slide_pages, use_tween};
use bingux_ui::prelude::use_tokens;
use bingux_ui::style::desktop::space;
use bingux_ui::style::{
    Align, DESK_CAPTION, DESK_HEADING, DESK_TEXT, DESK_TEXT_STRONG, DeskPaint, Paint, Radius, S2,
    S3, Tw, bg, clip, flex_col, flex_row, gap, grow_children, items, p, rounded, w_full,
};
use bingux_ui::surface::tokens_now;

use super::state_message::{StateMessage, Tone};
use super::{Actions, CalendarCommand, Ctx};
use crate::calendar::Event as Appointment;
use crate::calendar_state::{View, event_time};

/// The popup's width (`popupWidth`).
pub const WIDTH: f64 = 384.0;
/// `Theme.motion`, in milliseconds.
const MOTION_MS: u64 = 120;
/// The agenda card's height (`Theme.calendarAgendaHeight`).
pub const AGENDA: f32 = 144.0;
/// The row of weekday names (`DayOfWeekRow`: its 12 px text and the 6 px its style pads above and below).
const WEEKDAYS: f32 = 27.0;
/// The date heading: the weekday over the day and month, 12 px and 24 px text 4 px apart (`dateHeading`).
const HEADING: f32 = 49.0;

/// Names a month and a weekday the way the person's locale writes them.
fn month_name(month: u8) -> String {
    bingux_ui::calendar::date::month_name(month)
}

/// The calendar root.
#[derive(Clone, PartialEq)]
pub struct Calendar {
    pub ctx: Ctx,
}

impl Component for Calendar {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let view = self.ctx.model().calendar.read().clone();
        let actions = Rc::clone(self.ctx.actions());
        let today = view.today;
        let heading = rect()
            .height(Size::px(HEADING))
            .tw(
                &tokens,
                &[flex_row(), items(Align::Center), w_full(), grow_children()],
            )
            .child(
                rect()
                    .width(Size::flex(1.0))
                    .tw(&tokens, &[flex_col(), gap(bingux_ui::style::S1)])
                    .child(DESK_CAPTION.label(&tokens, today.weekday().name()))
                    .child(
                        bingux_ui::typography::TextStyle {
                            size: bingux_ui::style::TextSize::Stat,
                            ..DESK_TEXT_STRONG
                        }
                        .label(
                            &tokens,
                            format!("{} {}", today.day, month_name(today.month)),
                        ),
                    ),
            )
            .child({
                let open = Rc::clone(&actions);
                desk_icon_button("x-office-calendar-symbolic", "Open Calendar", move |()| {
                    open.calendar(CalendarCommand::OpenApp);
                })
            });
        rect()
            .tw(&tokens, &[flex_col(), gap(S3), w_full()])
            .child(heading)
            .child(month_card(&view, &self.ctx))
            .child(agenda_heading(&view))
            .child(agenda_card(&view, &actions))
    }
}

/// How opaque the Today button is while it has nowhere to go (`CalendarPopup.qml`: `opacity: enabled ? 1 : 0.45`, fading over
/// `Theme.motion`).
const TODAY_DISABLED_OPACITY: f32 = 0.45;

/// The Today button: the whole button, fill and label, fades to 45 % when the selected day is today.
#[derive(Clone, PartialEq)]
struct TodayButton {
    enabled: bool,
    ctx: Ctx,
}

impl Component for TodayButton {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let go = Rc::clone(self.ctx.actions());
        let opacity = use_tween(
            if self.enabled {
                1.0
            } else {
                TODAY_DISABLED_OPACITY
            },
            tokens.motion(MOTION_MS),
        );
        rect().opacity(opacity).child(
            desk_button("Today", move |()| go.calendar(CalendarCommand::Today))
                .short()
                .horizontal_padding(S2)
                .enabled(self.enabled),
        )
    }
}

fn month_card(view: &View, ctx: &Ctx) -> Element {
    let actions = ctx.actions();
    let tokens = tokens_now();
    let period = {
        let broaden = Rc::clone(actions);
        // `implicitHeight: 32` and `horizontalPadding: 8` on the heading and Today.
        let mut button = desk_button(view.title(&month_name(view.selected.month)), move |()| {
            broaden.calendar(CalendarCommand::Broaden)
        })
        .short()
        .horizontal_padding(S2)
        .flat()
        .align_left();
        if view.level >= 3 {
            button = button.enabled(false);
        }
        button
    };
    let today_button = TodayButton {
        enabled: view.away_from_today(),
        ctx: ctx.clone(),
    };
    let word = ["month", "year", "decade", "century"][usize::from(view.level.min(3))];
    let (previous, next) = {
        let (a, b) = (Rc::clone(actions), Rc::clone(actions));
        (
            desk_icon_button(
                "go-previous-symbolic",
                format!("Previous {word}"),
                move |()| {
                    a.calendar(CalendarCommand::Shift(-1));
                },
            ),
            desk_icon_button("go-next-symbolic", format!("Next {word}"), move |()| {
                b.calendar(CalendarCommand::Shift(1));
            }),
        )
    };
    let header = rect()
        .tw(
            &tokens,
            &[
                flex_row(),
                items(Align::Center),
                gap(bingux_ui::style::S1),
                w_full(),
                grow_children(),
            ],
        )
        .child(period)
        .child(rect().width(Size::flex(1.0)))
        .child(today_button)
        .child(previous)
        .child(next);
    let body: Element = if view.level == 0 {
        DayGrid {
            view: view.clone(),
            ctx: ctx.clone(),
        }
        .into_element()
    } else {
        period_grid(view, actions)
    };
    rect()
        .tw(
            &tokens,
            &[
                flex_col(),
                gap(S2),
                w_full(),
                p(S3),
                clip(),
                rounded(Radius::Card),
                bg(Paint::Desk(DeskPaint::Elevated)),
            ],
        )
        .child(header)
        .child(body)
        .into_element()
}

/// The weekday names and the six rows of days, which slide to the next month and answer the arrow keys.
#[derive(Clone, PartialEq)]
struct DayGrid {
    view: View,
    ctx: Ctx,
}

/// The month a date is in, as a number that orders months.
fn month_key(date: Date) -> i64 {
    i64::from(date.year) * 12 + i64::from(date.month)
}

impl Component for DayGrid {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let actions = Rc::clone(self.ctx.actions());
        let view = &self.view;
        let id = use_a11y();
        let focus = use_focus(id);
        // The grid has the keyboard when the popup opens (`grid.forceActiveFocus()`).
        use_side_effect_with_deps(&(), move |()| id.request_focus());
        // Which side the next month comes from: the way the month moved last.
        let shown = use_hook(|| Rc::new(std::cell::Cell::new((month_key(view.month()), 1))));
        let (before, mut side) = shown.get();
        let now = month_key(view.month());
        if now != before {
            side = if now > before { 1 } else { -1 };
            shown.set((now, side));
        }
        let first = bingux_ui::calendar::Weekday::Mon;
        let names = rect()
            .tw(&tokens, &[flex_row(), w_full(), grow_children()])
            .children((0..7).map(|column| {
                rect()
                    .width(Size::flex(1.0))
                    .height(Size::px(WEEKDAYS))
                    .tw(&tokens, &[bingux_ui::style::center()])
                    .child(DESK_CAPTION.label(&tokens, first.plus(column).short()))
                    .into_element()
            }));
        let keys = {
            let (selected, today) = (view.selected, view.today);
            move |event: Event<KeyboardEventData>| {
                let command = match &event.key {
                    Key::Named(NamedKey::ArrowLeft) => {
                        CalendarCommand::Select(selected.add_days(-1))
                    }
                    Key::Named(NamedKey::ArrowRight) => {
                        CalendarCommand::Select(selected.add_days(1))
                    }
                    Key::Named(NamedKey::ArrowUp) => CalendarCommand::Select(selected.add_days(-7)),
                    Key::Named(NamedKey::ArrowDown) => {
                        CalendarCommand::Select(selected.add_days(7))
                    }
                    Key::Named(NamedKey::Home) => CalendarCommand::Select(today),
                    Key::Named(key @ (NamedKey::PageUp | NamedKey::PageDown)) => {
                        let step = if event.modifiers.contains(Modifiers::CONTROL) {
                            12
                        } else {
                            1
                        };
                        CalendarCommand::ShiftMonth(if *key == NamedKey::PageUp {
                            -step
                        } else {
                            step
                        })
                    }
                    _ => return,
                };
                event.stop_propagation();
                actions.calendar(command);
            }
        };
        let rows = self.rows(focus() == Focus::Keyboard);
        let grid = rect()
            .a11y_id(id)
            .a11y_focusable(true)
            .on_key_down(keys)
            .tw(&tokens, &[flex_col(), w_full()])
            .height(Size::px(240.0))
            .children(rows)
            .into_element();
        rect()
            .tw(&tokens, &[flex_col(), gap(S2), w_full()])
            .child(names)
            .child(
                rect()
                    .height(Size::px(240.0))
                    .child(slide_pages(now as u64, grid).direction(side)),
            )
    }
}

impl DayGrid {
    /// The six rows of days; `keyboard` says the grid is focused from the keyboard, which rings the selected day.
    fn rows(&self, keyboard: bool) -> Vec<Element> {
        let tokens = tokens_now();
        let view = &self.view;
        let month = view.month();
        let start = month
            .first_of_month()
            .week_start(bingux_ui::calendar::Weekday::Mon);
        let marked: Vec<Date> = (0..42)
            .map(|offset| start.add_days(offset))
            .filter(|day| !view.on_day(*day).is_empty())
            .collect();
        (0..6)
            .map(|row| {
                rect()
                    .tw(&tokens, &[flex_row(), w_full(), grow_children()])
                    .children((0..7).map(|column| {
                        let date = start.add_days(row * 7 + column);
                        let on_press = Rc::clone(self.ctx.actions());
                        DayCell {
                            date,
                            in_month: date.month == month.month && date.year == month.year,
                            today: date == view.today,
                            selected: view.highlighted == Some(date),
                            focused: keyboard && date == view.selected,
                            dot: marked.contains(&date),
                            on_press: EventHandler::new(move |date: Date| {
                                on_press.calendar(CalendarCommand::Choose(date));
                            }),
                        }
                        .into_element()
                    }))
                    .into_element()
            })
            .collect()
    }
}

/// A day of the grid: a 40 px cell holding a 36 px face.
#[derive(Clone)]
struct DayCell {
    date: Date,
    in_month: bool,
    today: bool,
    selected: bool,
    focused: bool,
    dot: bool,
    on_press: EventHandler<Date>,
}

/// What a cell shows. The handler is left out: the grid makes a new one for each cell each time it renders, and it always does the same
/// (choose `date`), so comparing it made every cell render again whenever the grid did, three times when the popup opened.
impl PartialEq for DayCell {
    fn eq(&self, other: &Self) -> bool {
        self.date == other.date
            && self.in_month == other.in_month
            && self.today == other.today
            && self.selected == other.selected
            && self.focused == other.focused
            && self.dot == other.dot
    }
}

impl Component for DayCell {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let mut hovering = use_state(|| false);
        let date = self.date;
        let on_press = self.on_press.clone();
        let accent = Paint::Accent.color(&tokens);
        let hover = DeskPaint::Hover.color(&tokens);
        let overlay = if !hovering() {
            None
        } else if self.today {
            Some(Color::from_argb(0x29, 255, 255, 255))
        } else if self.selected {
            Some(DeskPaint::Pressed.color(&tokens))
        } else {
            Some(hover)
        };
        let ink = if self.today {
            DeskPaint::Background.color(&tokens)
        } else if self.in_month {
            DeskPaint::Text.color(&tokens)
        } else {
            DeskPaint::Muted.color(&tokens)
        };
        let base = if self.today {
            accent
        } else if self.selected {
            hover
        } else {
            Color::TRANSPARENT
        };
        let style = if self.selected || self.today {
            DESK_TEXT_STRONG
        } else {
            DESK_TEXT
        };
        let face = rect()
            .width(Size::px(36.0))
            .height(Size::px(36.0))
            .tw(
                &tokens,
                &[bingux_ui::style::center(), rounded(Radius::Control), clip()],
            )
            .background(base)
            .maybe(self.selected || self.focused, |face| {
                face.border(
                    Border::new()
                        .width(BorderWidth {
                            top: 1.0,
                            right: 1.0,
                            bottom: 1.0,
                            left: 1.0,
                        })
                        .alignment(BorderAlignment::Inner)
                        .fill(if self.focused {
                            DeskPaint::Text.color(&tokens)
                        } else {
                            DeskPaint::Outline.color(&tokens)
                        }),
                )
            })
            .maybe_child(overlay.map(|colour| {
                rect()
                    .position(Position::new_absolute().top(0.0).left(0.0))
                    .width(Size::fill())
                    .height(Size::fill())
                    .background(colour)
                    .into_element()
            }))
            .child(
                rect()
                    .opacity(if self.in_month { 1.0 } else { 0.4 })
                    .child(style.label_filled(&tokens, self.date.day.to_string(), ink)),
            )
            .maybe_child(self.dot.then(|| {
                rect()
                    .position(Position::new_absolute().bottom(3.0).left(16.0))
                    .width(Size::px(4.0))
                    .height(Size::px(4.0))
                    .tw(&tokens, &[rounded(Radius::Mark)])
                    .background(if self.today {
                        DeskPaint::Background.color(&tokens)
                    } else {
                        DeskPaint::Muted.color(&tokens)
                    })
                    .into_element()
            }));
        rect()
            .component("CalendarDay")
            .a11y_role(AccessibilityRole::Button)
            .a11y_alt(date.long())
            .width(Size::flex(1.0))
            .height(Size::px(40.0))
            .tw(&tokens, &[bingux_ui::style::center()])
            .on_pointer_enter(move |_| hovering.set(true))
            .on_pointer_leave(move |_| hovering.set(false))
            .on_press(move |event: Event<PressEventData>| {
                event.stop_propagation();
                on_press.call(date);
            })
            .child(face)
    }
}

/// The months of a year, the years of a decade or the decades of a century in a 3 by 4 grid, 6 px apart.
fn period_grid(view: &View, actions: &Rc<dyn Actions>) -> Element {
    let tokens = tokens_now();
    let range_start = if view.level == 2 {
        view.browse_year.div_euclid(10) * 10
    } else {
        view.browse_year.div_euclid(100) * 100
    };
    let cells = (0..12i32).map(|index| {
        let cell_year = if view.level == 1 {
            view.browse_year
        } else {
            range_start + (index - 1) * if view.level == 2 { 1 } else { 10 }
        };
        let text = match view.level {
            1 => bingux_ui::calendar::date::month_short(u8::try_from(index + 1).unwrap_or(1)),
            2 => cell_year.to_string(),
            _ => format!("{cell_year}\u{2013}{}", cell_year + 9),
        };
        let outside = view.level > 1 && (index == 0 || index == 11);
        let usable = (1..=9999).contains(&cell_year) && (view.level < 3 || cell_year + 9 <= 9999);
        let choose = Rc::clone(actions);
        let month = u8::try_from(if view.level == 1 { index } else { 0 }).unwrap_or(0);
        rect()
            .width(Size::flex(1.0))
            .height(Size::px(54.0))
            .opacity(if outside { 0.5 } else { 1.0 })
            .child(
                desk_button(text, move |()| {
                    choose.calendar(CalendarCommand::Period(cell_year, month));
                })
                .flat()
                .enabled(usable),
            )
            .into_element()
    });
    let rows: Vec<Element> = cells
        .collect::<Vec<_>>()
        .chunks(3)
        .map(|row| {
            rect()
                .tw(&tokens, &[flex_row(), w_full(), grow_children()])
                .spacing(6.0)
                .children(row.to_vec())
                .into_element()
        })
        .collect();
    rect()
        .tw(&tokens, &[flex_col(), w_full()])
        .spacing(6.0)
        .height(Size::px(240.0 + WEEKDAYS + 8.0))
        .children(rows)
        .into_element()
}

fn agenda_heading(view: &View) -> Element {
    let tokens = tokens_now();
    let text = if view.selected == view.today {
        "Today".to_owned()
    } else {
        view.selected.short()
    };
    rect()
        .height(Size::px(36.0))
        .tw(&tokens, &[flex_row(), items(Align::Center), w_full()])
        .child(DESK_TEXT_STRONG.label(&tokens, text))
        .into_element()
}

fn agenda_card(view: &View, actions: &Rc<dyn Actions>) -> Element {
    let tokens = tokens_now();
    let events = view.on_day(view.selected);
    let empty = events.is_empty();
    // The events keep `Theme.gap` from the card's edge; the message of an empty agenda fills the card and keeps its own room.
    let mut classes = vec![
        w_full(),
        clip(),
        rounded(Radius::Card),
        bg(Paint::Desk(DeskPaint::Elevated)),
    ];
    if !empty {
        classes.push(p(S2));
    }
    let body: Element = if empty {
        state_message(view)
    } else {
        rect()
            .tw(
                &tokens,
                &[flex_col(), gap(bingux_ui::style::S0_5), w_full()],
            )
            .children(
                events
                    .into_iter()
                    .map(|event| event_row(event, view.selected, actions)),
            )
            .into_element()
    };
    rect()
        .height(Size::px(AGENDA))
        .tw(&tokens, &classes)
        .child(body)
        .into_element()
}

/// The agenda's empty states (`emptyAgenda`): loading, error, no calendar and no events, as the popup draws them: compact, with the
/// glyph left of the text, centred in the card.
fn state_message(view: &View) -> Element {
    let message = if view.source.loading {
        StateMessage::new(Tone::Neutral, "Loading events\u{2026}").loading()
    } else if view.source.error {
        StateMessage::new(Tone::Danger, "Could not load events")
            .detail("Open Calendar to check your accounts.")
    } else if view.source.available {
        StateMessage::new(Tone::Neutral, "No events")
            .icon("x-office-calendar-symbolic")
            .detail("Nothing is scheduled for this day.")
    } else {
        StateMessage::new(Tone::Neutral, "No calendar connected")
            .icon("x-office-calendar-symbolic")
            .detail("Add an account or a calendar in your calendar app.")
    };
    message.compact().fill().into_element()
}

/// An event of the agenda: its title, up to two lines, and when (`eventButton`).
fn event_row(event: Appointment, day: Date, actions: &Rc<dyn Actions>) -> Element {
    let open = Rc::clone(actions);
    let when = event_time(&event, day);
    let title = event.title.clone();
    EventRow {
        title,
        when,
        on_press: EventHandler::new(move |()| {
            open.calendar(CalendarCommand::OpenEvent(event.clone()));
        }),
    }
    .into_element()
}

#[derive(Clone, PartialEq)]
struct EventRow {
    title: String,
    when: String,
    on_press: EventHandler<()>,
}

impl Component for EventRow {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let mut hovering = use_state(|| false);
        let mut pressing = use_state(|| false);
        let on_press = self.on_press.clone();
        let fill = if pressing() {
            DeskPaint::Pressed.color(&tokens)
        } else if hovering() {
            DeskPaint::Hover.color(&tokens)
        } else {
            Color::TRANSPARENT
        };
        rect()
            .component("CalendarEvent")
            .a11y_role(AccessibilityRole::Button)
            .a11y_alt(format!("{}, {}", self.title, self.when))
            .tw(
                &tokens,
                &[
                    w_full(),
                    p(S2),
                    flex_col(),
                    gap(bingux_ui::style::S0_5),
                    rounded(Radius::Inner),
                ],
            )
            .background(fill)
            .on_pointer_enter(move |_| hovering.set(true))
            .on_pointer_leave(move |_| {
                hovering.set(false);
                pressing.set_if_modified(false);
            })
            .on_pointer_down(move |_| pressing.set(true))
            .on_global_pointer_up(move |_| pressing.set_if_modified(false))
            .on_press(move |event: Event<PressEventData>| {
                event.stop_propagation();
                on_press.call(());
            })
            .child(
                DESK_TEXT_STRONG
                    .label(&tokens, self.title.clone())
                    .max_lines(2)
                    .text_overflow(TextOverflow::Ellipsis),
            )
            .child(DESK_CAPTION.label(&tokens, self.when.clone()))
    }
}

/// The calendar card's size: the popup's width, and the height its parts add up to.
pub fn size(view: &View) -> (f64, f64) {
    let _ = (space::POPUP_PAD, DESK_HEADING);
    let _ = view;
    // padding 16; date heading 49; month card 12 + 32 + 8 + 27 + 8 + 240 + 12; agenda heading 36 (`controlHeight` and `spaceSmall`);
    // agenda card 144; a gap of 12 (`Theme.padding`) between the four parts.
    let height = 16.0
        + HEADING
        + 12.0
        + (12.0 + 32.0 + 8.0 + WEEKDAYS + 8.0 + 240.0 + 12.0)
        + 12.0
        + 36.0
        + 12.0
        + AGENDA
        + 16.0;
    (WIDTH, f64::from(height))
}

/// The popup's inset: 16 px from the popup's outer edge to the content, of which the card's own 1 px edge is the first (`contentPadding`
/// is measured from the outline in `ShellPopup.qml`).
pub fn padded(content: impl IntoElement) -> Element {
    let tokens = tokens_now();
    rect()
        .tw(&tokens, &[w_full()])
        .padding(space::POPUP_PAD.fixed_px() - space::EDGE.fixed_px())
        .child(content)
        .into_element()
}
