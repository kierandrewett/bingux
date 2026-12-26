//! The Summary, Progress, Finished and Error pages (`InstallerSummaryPage.qml`, `InstallerProgressPage.qml`,
//! `InstallerFinishedPage.qml`, `InstallerErrorPage.qml`).

use bingux_ui::component::ComponentName;
use bingux_ui::desktop::{
    KioskTone, desk_button, kiosk_log, kiosk_notice, kiosk_scroll, kiosk_sweep, kiosk_switch_row,
    kiosk_text,
};
use bingux_ui::embed::view::*;
use bingux_ui::motion::use_cycle_while;
use bingux_ui::style::{DeskPaint, Paint};
use bingux_ui::surface::use_tokens;

use super::{Cx, GAP, column, row};
use crate::schema::{self, PHASES};
use crate::state::Storage;
use crate::wizard::{InstallState, Msg, Wizard};

fn white(alpha: f32) -> Color {
    Color::WHITE.with_af32(alpha)
}

/// Exactly what the install will do, in three cards, with the consent pinned under the scrolling part.
pub fn summary(cx: &Cx) -> Element {
    let w = &cx.w;
    let width = cx.content_width();
    let card_width = (width - GAP * 2.0) / 3.0;
    let disk = w.disk();
    let consent = kiosk_switch_row(
        if w.state.storage == crate::state::Storage::Erase {
            format!(
                "I understand that everything on {} will be erased.",
                disk.map_or("the disk", |d| d.path.as_str())
            )
        } else {
            format!(
                "I understand the changes above will be made to {}.",
                disk.map_or("the disk", |d| d.path.as_str())
            )
        },
        w.consented(),
        cx.ui,
        cx.send_with(Msg::Consent),
    )
    .note(if !w.layout_ok() {
        // Rebuilt every render from the same state; the sentence is the layout's first problem.
        "Go back and fix the partitions."
    } else if w.consented() {
        ""
    } else {
        "Turn this on to continue."
    });

    let mut cards = rect()
        .width(Size::px(width))
        .direction(Direction::Horizontal)
        .content(Content::wrap())
        .spacing(GAP);
    for (title, rows) in w.summary_groups() {
        let mut card = column(cx.sc(10.0))
            .padding(Gaps::new(
                cx.sc(16.0),
                cx.sc(16.0),
                cx.sc(16.0),
                cx.sc(16.0),
            ))
            .child(
                kiosk_text(title, cx.ui)
                    .size(17.0)
                    .semibold()
                    .tone(KioskTone::Info),
            );
        let inner = card_width - 2.0 * cx.sc(16.0);
        for (label, value) in rows {
            card = card.child(
                row(GAP)
                    .width(Size::px(inner))
                    .child(
                        rect()
                            .width(Size::px(inner * 0.36))
                            .child(kiosk_text(label, cx.ui).size(15.0)),
                    )
                    .child(
                        rect()
                            .width(Size::px(inner * 0.64 - GAP))
                            .child(kiosk_text(value, cx.ui).size(15.0).tone(KioskTone::Text)),
                    ),
            );
        }
        cards = cards.child(
            rect()
                .width(Size::px(card_width))
                .corner_radius(12.0)
                .background(DeskPaint::Elevated.color(&cx.tokens))
                .border(
                    Border::new()
                        .width(1.0)
                        .alignment(BorderAlignment::Inner)
                        .fill(white(0.10)),
                )
                .child(card),
        );
    }
    let destructive = w.destructive();
    let mut scrolling = column(cx.sc(16.0));
    if disk.is_some() {
        scrolling = scrolling.child(if destructive {
            kiosk_notice(
                KioskTone::Danger,
                "This erases data",
                w.destructive_text(),
                cx.ui,
            )
        } else {
            kiosk_notice(
                KioskTone::Info,
                "Existing data is kept",
                w.storage_text(),
                cx.ui,
            )
        });
    }
    if !w.layout_ok() {
        scrolling = scrolling.child(kiosk_notice(
            KioskTone::Danger,
            "The partitions do not fit the other choices",
            w.layout_problem(),
            cx.ui,
        ));
    }
    scrolling = scrolling.child(cards);
    rect()
        .width(Size::fill())
        .height(Size::fill())
        .direction(Direction::Vertical)
        // The scrolling part takes what the consent row and its gap leave: a flex size takes a share only in a flex parent, in
        // any other it takes all that is left and pushes the rows after it out of the body.
        .content(Content::flex())
        .child(
            rect()
                .width(Size::fill())
                .height(Size::flex(1.0))
                .child(kiosk_scroll(scrolling, cx.ui)),
        )
        .child(rect().height(Size::px(cx.sc(14.0))))
        .child(consent)
        .into_element()
}

/// The progress track: a filled bar, or one that sweeps while the percent is not known.
#[derive(PartialEq)]
struct Track {
    fraction: Option<f32>,
    running: bool,
    height: f32,
    width: f32,
}

impl Component for Track {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let motion = !tokens.reduced_motion;
        let sweeping = self.fraction.is_none() && motion && self.running;
        let phase = use_cycle_while(1400, sweeping);
        let (fill_width, x) = match self.fraction {
            Some(fraction) => (self.width * fraction, 0.0),
            None => {
                let bar = self.width * 0.3;
                (bar, (self.width - bar) * kiosk_sweep(phase))
            }
        };
        rect()
            .component("ProgressTrack")
            .width(Size::px(self.width))
            .height(Size::px(self.height))
            .corner_radius(self.height / 2.0)
            .background(white(0.12))
            .overflow(Overflow::Clip)
            .child(
                rect()
                    .position(Position::new_absolute().top(0.0).left(x))
                    .width(Size::px(fill_width))
                    .height(Size::px(self.height))
                    .corner_radius(self.height / 2.0)
                    .background(Paint::Accent.color(&tokens)),
            )
    }
}

/// What the list says for `phase`; none for the shrink step of an install that does not shrink, which the list leaves out.
fn step_words(w: &Wizard, phase: &str) -> Option<String> {
    match phase {
        "shrink" if w.state.storage != Storage::Alongside => None,
        "shrink" => Some(format!("Shrinking {}", w.state.shrink_partition)),
        _ => Some(schema::phase_label(phase).unwrap_or(phase).to_owned()),
    }
}

/// One step of the list: done, active or pending.
fn step(cx: &Cx, index: usize, phase: &str) -> Element {
    let w = &cx.w;
    let mode = if w.install.state == InstallState::Done {
        0
    } else {
        // `step` is the last phase of the list the daemon named: an unknown phase leaves it, and the steps before it, as they were.
        match w.install.step {
            None => 2,
            Some(at) if index < at => 0,
            Some(at) if index == at => 1,
            Some(_) => 2,
        }
    };
    let accent = Paint::Accent.color(&cx.tokens);
    let success = DeskPaint::Success.color(&cx.tokens);
    let mark = cx.sc(26.0);
    let circle = rect()
        .width(Size::px(mark))
        .height(Size::px(mark))
        .corner_radius(mark / 2.0)
        .main_align(Alignment::Center)
        .cross_align(Alignment::Center)
        .background(if mode == 0 {
            success
        } else {
            Color::TRANSPARENT
        })
        .border(
            Border::new()
                .width(2.0)
                .alignment(BorderAlignment::Inner)
                .fill(match mode {
                    0 => success,
                    1 => accent,
                    _ => white(0.3),
                }),
        )
        .maybe_child((mode == 1).then(|| {
            rect()
                .width(Size::px(mark / 2.0))
                .height(Size::px(mark / 2.0))
                .corner_radius(mark / 4.0)
                .background(accent)
        }));
    let words = step_words(w, phase).unwrap_or_else(|| phase.to_owned());
    let mut label = kiosk_text(words, cx.ui).size(19.0).tone(if mode == 2 {
        KioskTone::Muted
    } else {
        KioskTone::Text
    });
    if mode == 1 {
        label = label.semibold();
    }
    row(GAP)
        .height(Size::px(cx.sc(34.0)))
        .cross_align(Alignment::Center)
        .child(circle)
        .child(rect().width(Size::flex(1.0)).child(label))
        .into_element()
}

/// The install while the daemon runs it. Cancel shows until the partition phase starts.
pub fn progress(cx: &Cx) -> Element {
    let w = &cx.w;
    let install = &w.install;
    let width = cx.content_width();
    let left = (width * 0.56).round();
    let right = width - left - GAP * 2.0;
    let fraction = install
        .percent
        .map(|percent| (percent / 100.0).clamp(0.0, 1.0) as f32);
    let phase_text = if install.phase.is_empty() {
        "Starting\u{2026}".to_owned()
    } else {
        // A phase the list does not know shows the daemon's own words: `shrink` of an install alongside, say.
        match schema::phase_label(&install.phase) {
            Some(label) => label.to_owned(),
            None if !install.message.is_empty() => {
                let mut chars = install.message.chars();
                chars
                    .next()
                    .map(|first| first.to_uppercase().chain(chars).collect())
                    .unwrap_or_default()
            }
            None => install.phase.clone(),
        }
    };
    let percent_text = match fraction {
        Some(fraction) => format!("{}%", (fraction * 100.0).round()),
        None => "Working\u{2026}".to_owned(),
    };
    let mut status = column(cx.sc(14.0))
        .width(Size::px(left))
        .child(
            kiosk_text(phase_text, cx.ui)
                .size(30.0)
                .semibold()
                .tone(KioskTone::Text),
        )
        .child(
            kiosk_text(percent_text, cx.ui)
                .size(56.0)
                .semibold()
                .fit()
                .tone(KioskTone::Info),
        )
        .child(Track {
            fraction,
            running: install.state == InstallState::Running,
            height: cx.sc(22.0),
            width: left,
        });
    if !install.message.is_empty() {
        status = status.child(kiosk_text(install.message.clone(), cx.ui));
    }
    if !w.cancel_note.is_empty() {
        status = status.child(kiosk_notice(
            KioskTone::Warning,
            "Cancel was not accepted",
            w.cancel_note.clone(),
            cx.ui,
        ));
    }
    if install.state == InstallState::Running && !w.cancellable() {
        status = status.child(kiosk_notice(
            KioskTone::Warning,
            "The disk is being changed",
            "The installation cannot be cancelled now.",
            cx.ui,
        ));
    }
    let mut steps = column(cx.sc(2.0)).width(Size::px(right));
    for (index, phase) in PHASES.iter().enumerate() {
        if step_words(w, phase).is_some() {
            steps = steps.child(step(cx, index, phase));
        }
    }
    let mut body = column(cx.sc(18.0))
        .child(row(GAP * 2.0).child(status).child(steps))
        .child(
            desk_button(
                if w.show_log {
                    "Hide details"
                } else {
                    "Show details"
                },
                cx.send(Msg::ToggleLog),
            )
            .flat(),
        );
    if w.show_log {
        body = body.child(kiosk_log(install.log.clone(), cx.ui, cx.sc(260.0)));
    }
    kiosk_scroll(body, cx.ui).into_element()
}

/// A drawn check on a green disc, 140 px at scale 1 (`InstallerFinishedPage.qml:35-57`).
fn badge(cx: &Cx) -> Element {
    let success = DeskPaint::Success.color(&cx.tokens);
    let svg = format!(
        "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 140 140'><circle cx='70' cy='70' r='70' fill='#{:02x}{:02x}{:02x}'/>\
         <g stroke='#0d121a' stroke-width='12.6' stroke-linecap='round'>\
         <line x1='46.8' y1='78.3' x2='59.6' y2='91.1'/><line x1='69.5' y1='102' x2='104.1' y2='67.4'/></g></svg>",
        success.r(),
        success.g(),
        success.b()
    );
    let size = cx.sc(140.0);
    rect()
        .width(Size::fill())
        .main_align(Alignment::Center)
        .cross_align(Alignment::Center)
        .child(
            SvgViewer::new((
                format!(
                    "installer-badge-{:02x}{:02x}{:02x}",
                    success.r(),
                    success.g(),
                    success.b()
                ),
                Bytes::from(svg.into_bytes()),
            ))
            .width(Size::px(size))
            .height(Size::px(size)),
        )
        .into_element()
}

/// The install succeeded. The daemon never reboots; the person restarts here.
pub fn finished(cx: &Cx) -> Element {
    let result = cx.w.install.result.clone().unwrap_or_default();
    let disk = result.get("disk").and_then(|value| value.as_str());
    let filesystem = result
        .get("filesystem")
        .and_then(|value| value.as_str())
        .map_or_else(|| cx.w.state.filesystem.clone(), str::to_owned);
    let firmware = result
        .get("firmware")
        .and_then(|value| value.as_str())
        .filter(|f| !f.is_empty());
    let mut body = column(cx.sc(22.0)).child(badge(cx)).child(kiosk_notice(
        KioskTone::Info,
        "Before you restart",
        "Remove the installation medium, so the computer boots from the disk.",
        cx.ui,
    ));
    if let Some(disk) = disk {
        let firmware = firmware.map_or_else(String::new, |f| {
            format!(
                " for {} firmware",
                if f == "uefi" { "UEFI" } else { "BIOS" }
            )
        });
        body = body.child(
            kiosk_text(
                format!("Installed on {disk} with {filesystem}{firmware}."),
                cx.ui,
            )
            .tone(KioskTone::Text),
        );
    }
    if !cx.w.start_error.is_empty() {
        body = body.child(kiosk_notice(
            KioskTone::Danger,
            "That did not work",
            cx.w.start_error.clone(),
            cx.ui,
        ));
    }
    kiosk_scroll(body, cx.ui).into_element()
}

/// The install failed: what the daemon said, whether the disk was touched, and the log.
pub fn error(cx: &Cx) -> Element {
    let w = &cx.w;
    let install = &w.install;
    let width = cx.sc(220.0);
    let height = cx.sc(60.0);
    let before = w.disk_untouched() == Some(true);
    let message = if install.error_message.is_empty() {
        "The installation did not finish.".to_owned()
    } else {
        install.error_message.clone()
    };
    let mut body = column(cx.sc(18.0))
        .child(kiosk_text(message, cx.ui).tone(KioskTone::Danger))
        .child(kiosk_notice(
            if before {
                KioskTone::Info
            } else {
                KioskTone::Danger
            },
            "Disk state",
            w.error_hint(),
            cx.ui,
        ))
        .child(
            row(GAP * 2.0)
                .child(
                    desk_button(
                        if w.show_log { "Hide log" } else { "View log" },
                        cx.send(Msg::ToggleLog),
                    )
                    .height_px(height)
                    .width_px(width),
                )
                .child(
                    desk_button("Save log", cx.send(Msg::SaveLog))
                        .height_px(height)
                        .width_px(width),
                ),
        );
    if !w.saved_path.is_empty() {
        body = body.child(
            kiosk_text(format!("Log saved to {}", w.saved_path), cx.ui).tone(KioskTone::Success),
        );
    }
    if !w.save_error.is_empty() {
        body = body.child(kiosk_text(w.save_error.clone(), cx.ui).tone(KioskTone::Danger));
    }
    if w.show_log {
        body = body.child(kiosk_log(install.log.clone(), cx.ui, cx.sc(260.0)));
    }
    kiosk_scroll(body, cx.ui).into_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed(w: &Wizard) -> Vec<String> {
        PHASES
            .iter()
            .filter_map(|phase| step_words(w, phase))
            .collect()
    }

    #[test]
    fn the_shrink_step_is_listed_for_an_install_alongside_only_and_names_the_partition() {
        let mut wizard = Wizard::new();
        wizard.state.shrink_partition = "/dev/sda2".to_owned();
        for storage in [Storage::Erase, Storage::FreeSpace, Storage::Manual] {
            wizard.state.storage = storage;
            let steps = listed(&wizard);
            assert_eq!(steps.len(), PHASES.len() - 1, "{storage:?}: {steps:?}");
            assert!(steps.iter().all(|words| !words.starts_with("Shrinking")));
        }
        wizard.state.storage = Storage::Alongside;
        let steps = listed(&wizard);
        assert_eq!(steps.len(), PHASES.len());
        assert_eq!(steps[2], "Shrinking /dev/sda2", "after the system check");
    }

    #[test]
    fn every_other_step_reads_its_label_and_an_unknown_phase_reads_as_itself() {
        let wizard = Wizard::new();
        assert_eq!(
            step_words(&wizard, "copy").as_deref(),
            schema::phase_label("copy")
        );
        assert_eq!(step_words(&wizard, "later").as_deref(), Some("later"));
    }
}
