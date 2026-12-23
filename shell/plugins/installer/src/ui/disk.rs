//! The Disk page and the Partitions page (`InstallerDiskPage.qml`, `InstallerPartitionsPage.qml`).

use bingux_ui::desktop::{
    KioskTone, desk_button, kiosk_notice, kiosk_option, kiosk_scroll, kiosk_switch_row, kiosk_text,
    session_slider,
};
use bingux_ui::embed::view::*;
use bingux_ui::style::{DeskPaint, Paint};

use super::{Cx, GAP, column, row, space};
use crate::partitions;
use crate::probe::Disk;
use crate::schema::{self, MIN_DISK_BYTES, format_bytes, role_name};
use crate::state::Storage;
use crate::wizard::{Msg, Wizard};

/// The six colours of a partition bar; free space is the grey end.
const SEGMENTS: [(u8, u8, u8); 6] = [
    (0x4f, 0x8c, 0xff),
    (0x3f, 0xb6, 0x8b),
    (0xe0, 0xa5, 0x26),
    (0xb0, 0x7c, 0xf0),
    (0xe0, 0x56, 0x7a),
    (0x5c, 0xc8, 0xd8),
];

fn segment(index: usize) -> Color {
    let (r, g, b) = SEGMENTS[index % SEGMENTS.len()];
    Color::from_rgb(r, g, b)
}

fn white(alpha: f32) -> Color {
    Color::WHITE.with_af32(alpha)
}

fn short(path: &str) -> &str {
    path.strip_prefix("/dev/").unwrap_or(path)
}

/// A pill chip: height `26 ui`, a label of 14 px.
fn chip(cx: &Cx, text: String, tone: KioskTone, outlined: bool) -> Rect {
    let frame = rect()
        .height(Size::px(cx.sc(26.0)))
        .padding(Gaps::new(0.0, cx.sc(8.0), 0.0, cx.sc(8.0)))
        .corner_radius(cx.sc(26.0) / 2.0)
        .main_align(Alignment::Center)
        .cross_align(Alignment::Center);
    let frame = if outlined {
        frame.border(
            Border::new()
                .width(1.0)
                .alignment(BorderAlignment::Inner)
                .fill(white(0.3)),
        )
    } else {
        frame.background(white(0.1))
    };
    frame.child(
        kiosk_text(text, cx.ui)
            .size(14.0)
            .fit()
            .single_line()
            .tone(tone),
    )
}

/// The bar of a disk: its partitions in proportion, then the free space in grey.
fn disk_bar(cx: &Cx, disk: &Disk, width: f32) -> Rect {
    let total = disk.size_bytes.unwrap_or(0);
    let mut bar = rect()
        .width(Size::px(width))
        .height(Size::px(cx.sc(16.0)))
        .direction(Direction::Horizontal)
        .overflow(Overflow::Clip);
    for (index, part) in disk.partitions.iter().enumerate() {
        bar = bar.child(
            rect()
                .width(Size::px(partitions::segment_width(
                    part.size_bytes.unwrap_or(0),
                    total,
                    width,
                )))
                .height(Size::px(cx.sc(16.0)))
                .background(segment(index)),
        );
    }
    bar.child(
        rect()
            .width(Size::px(partitions::segment_width(
                disk.free_bytes.unwrap_or(0),
                total,
                width,
            )))
            .height(Size::px(cx.sc(16.0)))
            .background(white(0.22)),
    )
}

/// One disk of the list.
fn disk_card(cx: &Cx, disk: &Disk, width: f32) -> Element {
    let problem = Wizard::disk_problem(disk);
    let chosen = cx.w.state.disk_path == disk.path;
    let accent = Paint::Accent.color(&cx.tokens);
    let inner = width - 2.0 * cx.sc(16.0);
    let press = cx.send(Msg::ChooseDisk(disk.path.clone()));
    let enabled = problem.is_empty();
    // A card is as tall as what it holds and 16 px (times the scale) of padding above and below: the content lays itself out in a
    // column, and the frame wraps it.
    let content = column(cx.sc(8.0)).padding(Gaps::new(
        cx.sc(16.0),
        cx.sc(16.0),
        cx.sc(16.0),
        cx.sc(16.0),
    ));
    let mut inner_column = content
        .child(
            row(GAP)
                .cross_align(Alignment::Center)
                .child(
                    rect().width(Size::flex(1.0)).child(
                        column(2.0)
                            .child(
                                kiosk_text(disk.path.clone(), cx.ui)
                                    .size(22.0)
                                    .semibold()
                                    .single_line()
                                    .tone(KioskTone::Text),
                            )
                            .child(
                                kiosk_text(
                                    format!(
                                        "{}   {}   {}",
                                        disk.model
                                            .as_deref()
                                            .filter(|m| !m.is_empty())
                                            .unwrap_or("unknown model"),
                                        format_bytes(disk.size_bytes),
                                        disk.partition_table.as_deref().map_or_else(
                                            || "no table".to_owned(),
                                            str::to_uppercase
                                        )
                                    ),
                                    cx.ui,
                                )
                                .size(15.0)
                                .single_line(),
                            ),
                    ),
                )
                .maybe_child(chosen.then(|| {
                    rect()
                        .height(Size::px(cx.sc(28.0)))
                        .padding(Gaps::new(0.0, cx.sc(10.0), 0.0, cx.sc(10.0)))
                        .corner_radius(cx.sc(28.0) / 2.0)
                        .background(accent)
                        .main_align(Alignment::Center)
                        .cross_align(Alignment::Center)
                        .child(
                            kiosk_text("Selected", cx.ui)
                                .size(14.0)
                                .semibold()
                                .fit()
                                .single_line()
                                .tone(KioskTone::Text),
                        )
                })),
        )
        .child(disk_bar(cx, disk, inner))
        .child(
            rect()
                .width(Size::px(inner))
                .direction(Direction::Horizontal)
                .content(Content::wrap())
                .spacing(cx.sc(6.0))
                .children(chip_row(cx, disk)),
        );
    if !problem.is_empty() {
        inner_column = inner_column.child(
            kiosk_text(problem, cx.ui)
                .size(15.0)
                .tone(KioskTone::Danger),
        );
    }
    if !disk.other_os.is_empty() {
        inner_column = inner_column.child(
            kiosk_text(format!("Holds {}", disk.other_os.join(", ")), cx.ui)
                .size(15.0)
                .tone(KioskTone::Warning),
        );
    }
    let card = rect()
        .width(Size::px(width))
        .corner_radius(12.0)
        .opacity(if enabled { 1.0 } else { 0.7 })
        .background(if chosen {
            accent.with_af32(0.16)
        } else {
            white(0.06)
        })
        .border(
            Border::new()
                .width(if chosen { 3.0 } else { 1.0 })
                .alignment(BorderAlignment::Inner)
                .fill(if chosen { accent } else { white(0.14) }),
        )
        .a11y_role(AccessibilityRole::Button)
        .a11y_alt(disk.path.clone())
        .child(inner_column);
    if enabled {
        card.cursor(CursorIcon::Pointer)
            .on_press(move |event: Event<PressEventData>| {
                event.stop_propagation();
                press.call(());
            })
            .into_element()
    } else {
        card.into_element()
    }
}

/// The chips of a disk: its partitions and its free space.
fn chip_row(cx: &Cx, disk: &Disk) -> Vec<Element> {
    let mut chips: Vec<Element> = Vec::new();
    for part in &disk.partitions {
        let name = format!(
            "{}  {}  {}",
            short(&part.path),
            part.fstype
                .as_deref()
                .filter(|f| !f.is_empty())
                .unwrap_or("no fs"),
            format_bytes(part.size_bytes)
        );
        let text = match part.os.as_deref().filter(|os| !os.is_empty()) {
            Some(os) => format!("{name}  {os}"),
            None => name,
        };
        chips.push(chip(cx, text, KioskTone::Text, false).into_element());
    }
    if let Some(free) = disk.free_bytes.filter(|free| *free > 0) {
        chips.push(
            chip(
                cx,
                format!("free {}", format_bytes(Some(free))),
                KioskTone::Muted,
                true,
            )
            .into_element(),
        );
    }
    if disk.partitions.is_empty() {
        chips.push(
            kiosk_text("No partitions", cx.ui)
                .size(14.0)
                .fit()
                .into_element(),
        );
    }
    chips
}

/// Disk and how Bingux uses it: left, one card per disk; right, how to use the chosen one.
pub fn disk(cx: &Cx) -> Element {
    let w = &cx.w;
    let state = &w.state;
    let chosen = w.disk();
    let width = cx.content_width();
    let left = ((width - GAP) * 0.42).round();
    let right = width - left - GAP;

    let mut disks = column(cx.sc(10.0)).width(Size::px(left));
    match state.probe_state {
        crate::state::ProbeState::Loading => {
            disks = disks.child(kiosk_text("Looking for disks\u{2026}", cx.ui));
        }
        crate::state::ProbeState::Failed => {
            disks = disks
                .child(kiosk_text(state.probe_error.clone(), cx.ui).tone(KioskTone::Danger))
                .child(desk_button("Try again", cx.send(Msg::ProbeAgain)).flat());
        }
        crate::state::ProbeState::Ready if state.probe.disks.is_empty() => {
            disks = disks.child(
                kiosk_text("No disks were found on this computer.", cx.ui).tone(KioskTone::Danger),
            );
        }
        _ => {}
    }
    for disk in &state.probe.disks {
        disks = disks.child(disk_card(cx, disk, left));
    }

    // How to use the disk.
    let mode = state.storage;
    let gpt = w.gpt();
    let alongside_offered = state.offers("storage_modes", "alongside");
    let dim = |on: bool| on;
    let mut how = column(cx.sc(10.0)).width(Size::px(right));
    how = how.child(
        kiosk_text("How to use the disk", cx.ui)
            .size(20.0)
            .semibold()
            .tone(KioskTone::Text),
    );
    how = how.child(
        kiosk_option(
            "Erase the whole disk",
            cx.ui,
            cx.send(Msg::ChooseMode(Storage::Erase)),
        )
        .enabled(dim(chosen.is_some()))
        .detail(if chosen.is_some() {
            "Deletes everything on the disk. Bingux takes all of it."
        } else {
            "Choose a disk first."
        })
        .selected(mode == Storage::Erase)
        .ticked(mode == Storage::Erase && chosen.is_some()),
    );
    let free_reason = w.free_space_reason();
    how = how.child(
        kiosk_option(
            "Use free space",
            cx.ui,
            cx.send(Msg::ChooseMode(Storage::FreeSpace)),
        )
        .enabled(free_reason.is_empty())
        .detail(if free_reason.is_empty() {
            "Installs into unallocated space. Existing partitions stay."
        } else {
            free_reason
        })
        .selected(mode == Storage::FreeSpace)
        .ticked(mode == Storage::FreeSpace),
    );
    let alongside_reason = w.alongside_reason();
    let first_shrinkable = chosen.and_then(|disk| {
        disk.partitions
            .iter()
            .find(|part| Wizard::shrink_problem(part).is_empty())
    });
    let group_press = match first_shrinkable {
        Some(part) => cx.send(Msg::ChoosePartition(part.path.clone())),
        None => EventHandler::new(|()| {}),
    };
    how = how.child(
        kiosk_option("Install alongside another system", cx.ui, group_press)
            .enabled(alongside_reason.is_empty())
            .detail(if alongside_reason.is_empty() {
                "Shrinks a partition to make room. Keeps the other system."
            } else {
                alongside_reason
            }),
    );
    if alongside_offered && let Some(disk) = chosen {
        for part in &disk.partitions {
            let problem = Wizard::shrink_problem(part);
            let detail = if problem.is_empty() {
                format!(
                    "{}, {}",
                    part.fstype
                        .as_deref()
                        .filter(|f| !f.is_empty())
                        .unwrap_or("no filesystem"),
                    format_bytes(part.size_bytes)
                )
            } else {
                problem.clone()
            };
            let selected = mode == Storage::Alongside && state.shrink_partition == part.path;
            how = how.child(
                row(0.0)
                    .child(space(cx.sc(28.0)).height(Size::px(1.0)))
                    .child(
                        rect().width(Size::px(right - cx.sc(28.0))).child(
                            kiosk_option(
                                format!("Shrink {}", part.path),
                                cx.ui,
                                cx.send(Msg::ChoosePartition(part.path.clone())),
                            )
                            .enabled(problem.is_empty() && gpt)
                            .detail(detail)
                            .selected(selected)
                            .ticked(selected),
                        ),
                    ),
            );
        }
    }
    if mode == Storage::Alongside
        && let Some(part) = w.shrink_partition()
    {
        let from = part.min_bytes.unwrap_or(0) as f64;
        let to = part.size_bytes.unwrap_or(0).saturating_sub(MIN_DISK_BYTES) as f64;
        let size = part.size_bytes.unwrap_or(0);
        let value = state.shrink_bytes;
        how = how.child(
            session_slider(value, cx.send_with(Msg::ShrinkBytes))
                .range(from, to.max(from))
                .labels(
                    format!("New size of {}", part.path),
                    format!(
                        "{}   {} free for Bingux",
                        format_bytes(Some(value as u64)),
                        format_bytes(Some(size.saturating_sub(value as u64)))
                    ),
                )
                .fill(Paint::Accent)
                .unit(cx.ui),
        );
    }
    let manual_reason = w.manual_reason();
    how = how.child(
        kiosk_option(
            "Partition by hand",
            cx.ui,
            cx.send(Msg::ChooseMode(Storage::Manual)),
        )
        .enabled(manual_reason.is_empty())
        .detail(if manual_reason.is_empty() {
            "Choose the partitions, sizes and what is formatted."
        } else {
            manual_reason
        })
        .selected(mode == Storage::Manual)
        .ticked(mode == Storage::Manual),
    );
    if let Some(disk) = chosen {
        if mode == Storage::Erase {
            how = how.child(kiosk_notice(
                KioskTone::Danger,
                format!("Erase {} completely", disk.path),
                "Everything on it is deleted when you install. Bingux cannot undo this.",
                cx.ui,
            ));
        }
        if !disk.other_os.is_empty() {
            how = how.child(kiosk_notice(
                KioskTone::Warning,
                format!("This disk holds {}", disk.other_os.join(", ")),
                if mode == Storage::Erase {
                    "Erasing the disk removes it too. Turn on the switch below to allow that."
                } else {
                    "Other systems on this disk are left as they are in this mode."
                },
                cx.ui,
            ));
            if mode == Storage::Erase {
                how = how.child(kiosk_switch_row(
                    "Erase the other system too",
                    state.other_os_allow,
                    cx.ui,
                    cx.send_with(Msg::OtherOs),
                ));
            }
        }
        if mode == Storage::Manual {
            how = how.child(kiosk_notice(
                KioskTone::Warning,
                "Partitions are chosen next",
                "On the next page you choose which partitions are formatted. Only those lose their data.",
                cx.ui,
            ));
        }
        let problem = w.mode_problem();
        if !problem.is_empty() {
            how = how.child(
                kiosk_text(format!("Cannot continue: {problem}."), cx.ui).tone(KioskTone::Danger),
            );
        }
    }
    let body = column(cx.sc(14.0)).child(row(GAP).child(disks).child(how));
    kiosk_scroll(body, cx.ui).into_element()
}

/// Partition by hand: a table of rows that cycle through what each can be.
pub fn partitions(cx: &Cx) -> Element {
    let w = &cx.w;
    let state = &w.state;
    let width = cx.metrics.inner().0 - bingux_ui::desktop::kiosk_gutter(cx.ui);
    let Some(disk) = w.disk() else {
        return kiosk_scroll(column(cx.sc(12.0)), cx.ui).into_element();
    };
    let entries = &state.manual_entries;
    let problems = state.manual_problems();
    let unallocated = disk.free_bytes.unwrap_or(0);
    let new_total = partitions::new_bytes(entries);
    let cell = cx.sc(46.0);
    let (col_role, col_action, col_fs, col_size, col_remove) = (
        cx.sc(200.0),
        cx.sc(170.0),
        cx.sc(150.0),
        cx.sc(130.0),
        cx.sc(104.0),
    );
    let fixed = col_role + col_action + col_fs + col_size + col_remove + GAP * 5.0;
    let inset = 12.0 + cx.sc(14.0);
    let device_min = cx.sc(120.0);
    let bar_width = width;
    let total = disk.size_bytes.unwrap_or(0);

    let mut bar = rect()
        .width(Size::px(bar_width))
        .height(Size::px(cx.sc(22.0)))
        .direction(Direction::Horizontal)
        .overflow(Overflow::Clip);
    for (index, entry) in entries.iter().enumerate() {
        bar = bar.child(
            rect()
                .width(Size::px(partitions::segment_width(
                    partitions::entry_bytes(entry, disk),
                    total,
                    bar_width,
                )))
                .height(Size::px(cx.sc(22.0)))
                .background(segment(index)),
        );
    }
    bar = bar.child(
        rect()
            .width(Size::px(partitions::segment_width(
                unallocated,
                total,
                bar_width,
            )))
            .height(Size::px(cx.sc(22.0)))
            .background(white(0.22)),
    );

    let header_text = |label: &str, w: f32| {
        rect()
            .width(Size::px(w))
            .padding(Gaps::new(0.0, 0.0, 0.0, inset))
            .child(kiosk_text(label, cx.ui).size(15.0).single_line())
    };
    let row_width = width - cx.sc(28.0);
    let device_width = device_min.max(row_width - fixed);
    let header = rect()
        .padding(Gaps::new(0.0, 0.0, 0.0, cx.sc(16.0)))
        .width(Size::px(row_width + cx.sc(16.0)))
        .direction(Direction::Horizontal)
        .spacing(GAP)
        .child(header_text("Role", col_role))
        .child(header_text("Action", col_action))
        .child(header_text("Device", device_width))
        .child(header_text("File system", col_fs))
        .child(header_text("Size (GiB)", col_size))
        .child(space(col_remove).height(Size::px(1.0)));

    let mut body = column(cx.sc(12.0));
    body = body.child(
        kiosk_text(
            format!(
                "Partitions on {}. Unallocated: {}, new partitions: {}.",
                disk.path,
                format_bytes(Some(unallocated)),
                format_bytes(Some(new_total))
            ),
            cx.ui,
        )
        .tone(KioskTone::Text),
    );
    body = body.child(bar);
    body = body.child(
        kiosk_text(
            "Partitions marked format lose their data. Partitions marked keep are left as they are.",
            cx.ui,
        )
        .tone(KioskTone::Warning),
    );
    if !entries.is_empty() {
        body = body.child(header);
    }
    for (index, entry) in entries.iter().enumerate() {
        let name = role_name(&entry.role).to_owned();
        let device_cell: Element = if entry.action == "create" {
            rect()
                .width(Size::px(device_width))
                .height(Size::px(cell))
                .main_align(Alignment::Center)
                .padding(Gaps::new(0.0, 0.0, 0.0, inset))
                .child(
                    kiosk_text(format!("{} (new)", entry.device), 1.0)
                        .size(14.0 * 1.0)
                        .tone(KioskTone::Text)
                        .single_line(),
                )
                .into_element()
        } else {
            rect()
                .width(Size::px(device_width))
                .child(
                    desk_button(
                        partitions::device_label(entry, disk),
                        cx.send(Msg::CycleDevice(index)),
                    )
                    .flat()
                    .align_left()
                    .height_px(cell)
                    .fill_width(),
                )
                .into_element()
        };
        let fs_cell: Element = if partitions::has_fs_choice(entry) {
            rect()
                .width(Size::px(col_fs))
                .child(
                    desk_button(entry.fs.clone(), cx.send(Msg::CycleFs(index)))
                        .flat()
                        .align_left()
                        .height_px(cell)
                        .fill_width(),
                )
                .into_element()
        } else {
            rect()
                .width(Size::px(col_fs))
                .height(Size::px(cell))
                .main_align(Alignment::Center)
                .padding(Gaps::new(0.0, 0.0, 0.0, inset))
                .child(
                    kiosk_text(partitions::fs_caption(entry), 1.0)
                        .size(14.0)
                        .single_line(),
                )
                .into_element()
        };
        let size_cell: Element = if entry.action == "create" {
            rect()
                .width(Size::px(col_size))
                .child(
                    bingux_ui::desktop::kiosk_field(
                        entry.size_text.clone(),
                        cx.ui,
                        cx.send_with(move |text: String| Msg::SetSize(index, text)),
                    )
                    .placeholder("GiB"),
                )
                .into_element()
        } else {
            rect()
                .width(Size::px(col_size))
                .height(Size::px(cell))
                .main_align(Alignment::Center)
                .padding(Gaps::new(0.0, 0.0, 0.0, inset))
                .child(
                    kiosk_text(
                        format_bytes(Some(partitions::entry_bytes(entry, disk))),
                        1.0,
                    )
                    .size(14.0)
                    .tone(KioskTone::Text)
                    .single_line(),
                )
                .into_element()
        };
        let cells = rect()
            .width(Size::px(row_width))
            .direction(Direction::Horizontal)
            .spacing(GAP)
            .child(
                rect().width(Size::px(col_role)).child(
                    desk_button(name, cx.send(Msg::CycleRole(index)))
                        .flat()
                        .align_left()
                        .height_px(cell)
                        .fill_width(),
                ),
            )
            .child(
                rect().width(Size::px(col_action)).child(
                    desk_button(
                        partitions::action_label(&entry.action),
                        cx.send(Msg::CycleAction(index)),
                    )
                    .flat()
                    .align_left()
                    .height_px(cell)
                    .fill_width(),
                ),
            )
            .child(device_cell)
            .child(fs_cell)
            .child(size_cell)
            .child(
                rect().width(Size::px(col_remove)).child(
                    desk_button("Remove", cx.send(Msg::RemoveRow(index)))
                        .flat()
                        .height_px(cell)
                        .fill_width(),
                ),
            );
        let card = rect()
            .width(Size::px(width))
            .corner_radius(12.0)
            .background(white(0.06))
            .border(
                Border::new()
                    .width(1.0)
                    .alignment(BorderAlignment::Inner)
                    .fill(white(0.12)),
            )
            .child(
                rect()
                    .position(Position::new_absolute().top(1.0).left(1.0).bottom(1.0))
                    .width(Size::px(cx.sc(6.0)))
                    .corner_radius(12.0)
                    .background(segment(index)),
            )
            .child(
                rect()
                    .padding(Gaps::new(
                        cx.sc(10.0),
                        cx.sc(12.0),
                        cx.sc(10.0),
                        cx.sc(16.0),
                    ))
                    .direction(Direction::Vertical)
                    .spacing(cx.sc(6.0))
                    .child(cells)
                    .child(kiosk_text(partitions::change_text(entry), cx.ui)),
            );
        body = body.child(card);
    }
    if entries.is_empty() {
        body = body.child(kiosk_text(
            "No partitions yet. Add the partitions Bingux needs below.",
            cx.ui,
        ));
    }
    let addable = partitions::addable(state.uefi(), entries);
    if !addable.is_empty() {
        body = body.child(kiosk_text("Add a partition", cx.ui).tone(KioskTone::Text));
        let mut buttons = rect()
            .width(Size::px(width))
            .direction(Direction::Horizontal)
            .content(Content::wrap())
            .spacing(GAP);
        for role in addable {
            buttons = buttons.child(
                desk_button(role_name(role), cx.send(Msg::AddRow(role)))
                    .flat()
                    .height_px(cell),
            );
        }
        body = body.child(buttons);
    }
    for problem in problems {
        body = body.child(kiosk_text(problem, cx.ui).tone(KioskTone::Danger));
    }
    let _ = (DeskPaint::Text, schema::GIB);
    kiosk_scroll(body, cx.ui).into_element()
}
