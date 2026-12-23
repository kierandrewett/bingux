//! The Tasks panel (`SidebarTasks.qml`): a list of tasks with a field to add one, kept in `sidebar-tasks.ini`.
//!
//! The list is plain data ([`Tasks`]) that the controller owns and writes to disk; the tree ([`TasksPane`]) reads it through a
//! [`Shared`] and asks for a change through [`Actions`]. The file is the QML's: one key, `items`, a JSON array of
//! `{ "text": string, "done": boolean }`; an entry that is not one is dropped when the file is read.

use std::path::PathBuf;
use std::rc::Rc;

use bingux_ui::desktop::{desk_icon_button, symbolic_icon};
use bingux_ui::embed::Shared;
use bingux_ui::embed::view::*;
use bingux_ui::prelude::use_tokens;
use bingux_ui::style::desktop::{DESK_CAPTION, DESK_TEXT, DESK_TEXT_STRONG};
use bingux_ui::style::{DeskPaint, IconSize, Paint};

use crate::face::SharedActions;
use crate::ini::{self, Ini};

/// The file.
pub fn file() -> PathBuf {
    ini::config_dir().join("sidebar-tasks.ini")
}

/// One task.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Task {
    pub text: String,
    pub done: bool,
}

/// The list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tasks(pub Vec<Task>);

impl Tasks {
    /// The list a file holds: its `items`, less the entries that are not `{text: string, done: boolean}`.
    pub fn from_ini(ini: &Ini) -> Self {
        let Some(items) = ini.get("items") else {
            return Self::default();
        };
        let Ok(serde_json::Value::Array(items)) = serde_json::from_str::<serde_json::Value>(items)
        else {
            return Self::default();
        };
        Self(
            items
                .iter()
                .filter_map(|item| {
                    Some(Task {
                        text: item.get("text")?.as_str()?.to_owned(),
                        done: item.get("done")?.as_bool()?,
                    })
                })
                .collect(),
        )
    }

    /// The file for the list, over `ini` (a key it does not know stays).
    pub fn to_ini(&self, mut ini: Ini) -> Ini {
        let items: Vec<serde_json::Value> = self
            .0
            .iter()
            .map(|task| serde_json::json!({ "text": task.text, "done": task.done }))
            .collect();
        ini.set("items", serde_json::Value::Array(items).to_string());
        ini
    }

    /// Adds `text`, trimmed, at the end; blank text adds nothing. Returns whether it added.
    pub fn add(&mut self, text: &str) -> bool {
        let text = text.trim();
        if text.is_empty() {
            return false;
        }
        self.0.push(Task {
            text: text.to_owned(),
            done: false,
        });
        true
    }

    /// Flips the task at `index`.
    pub fn toggle(&mut self, index: usize) {
        if let Some(task) = self.0.get_mut(index) {
            task.done = !task.done;
        }
    }

    /// Removes the task at `index`.
    pub fn remove(&mut self, index: usize) {
        if index < self.0.len() {
            self.0.remove(index);
        }
    }

    /// The line under the list: "All done" or "N remaining".
    pub fn footer(&self) -> String {
        match self.0.iter().filter(|task| !task.done).count() {
            0 => "All done".to_owned(),
            left => format!("{left} remaining"),
        }
    }
}

/// What the Tasks panel is made from.
#[derive(Clone)]
pub struct TasksPane {
    pub tasks: Shared<Tasks>,
    pub actions: SharedActions,
}

impl PartialEq for TasksPane {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.actions, &other.actions)
    }
}

impl Component for TasksPane {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let tasks = self.tasks.use_value();
        let draft = use_state(String::new);
        let add = Rc::clone(&self.actions);
        let submit = {
            let add = Rc::clone(&add);
            let mut draft = draft;
            move |text: String| {
                add.add_task(text);
                draft.set(String::new());
            }
        };
        let blank = draft.read().trim().is_empty();
        let press = {
            let add = Rc::clone(&add);
            let mut draft = draft;
            move |()| {
                add.add_task(draft.peek().clone());
                draft.set(String::new());
            }
        };
        let input =
            rect()
                .width(Size::fill())
                .height(Size::px(44.0))
                .direction(Direction::Horizontal)
                .cross_align(Alignment::Center)
                .padding(Gaps::new(0.0, 4.0, 0.0, 8.0))
                .child(
                    rect().width(Size::px(30.0)).child(
                        symbolic_icon("list-add-symbolic")
                            .size(IconSize::Control)
                            .colour(DeskPaint::Muted.color(&tokens)),
                    ),
                )
                .child(
                    rect().width(Size::flex(1.0)).child(
                        bingux_ui::controls::text_field(draft, submit)
                            .placeholder("Add a task\u{2026}")
                            .flat()
                            .fill_width(),
                    ),
                )
                .child(rect().opacity(if blank { 0.0 } else { 1.0 }).child(
                    desk_icon_button("go-next-symbolic", "Add task", press).enabled(!blank),
                ));
        let divider = rect()
            .width(Size::fill())
            .height(Size::px(1.0))
            .margin(Gaps::new(0.0, 8.0, 0.0, 8.0))
            .background(Paint::Desk(DeskPaint::BarDivider).color(&tokens));
        let body = if tasks.0.is_empty() {
            empty().into_element()
        } else {
            list(&tasks, &self.actions)
        };
        rect()
            .width(Size::fill())
            .height(Size::fill())
            .direction(Direction::Vertical)
            .spacing(8.0)
            .child(input)
            .child(divider)
            .child(body)
    }
}

/// The empty state (`StateMessage.qml`, filling the panel): a 28 px glyph, a title and a detail, centred.
fn empty() -> Rect {
    let tokens = use_tokens();
    let muted = DeskPaint::Muted.color(&tokens);
    rect()
        .width(Size::fill())
        .height(Size::flex(1.0))
        .main_align(Alignment::Center)
        .cross_align(Alignment::Center)
        .direction(Direction::Vertical)
        .spacing(8.0)
        .padding(20.0)
        .child(
            symbolic_icon("checkbox-checked-symbolic")
                .size(IconSize::Row)
                .colour(muted),
        )
        .child(
            rect()
                .direction(Direction::Vertical)
                .cross_align(Alignment::Center)
                .spacing(4.0)
                .child(DESK_TEXT_STRONG.label(&tokens, "No tasks"))
                .child(DESK_CAPTION.label_filled(
                    &tokens,
                    "Add one above to start your list.",
                    muted,
                )),
        )
}

fn list(tasks: &Tasks, actions: &SharedActions) -> Element {
    let tokens = use_tokens();
    let mut column = rect()
        .width(Size::fill())
        .height(Size::flex(1.0))
        .direction(Direction::Vertical);
    for (index, task) in tasks.0.iter().enumerate() {
        column = column.child(Row {
            index,
            task: task.clone(),
            actions: Rc::clone(actions),
        });
    }
    column
        .child(
            rect()
                .padding(Gaps::new(14.0, 0.0, 0.0, 38.0))
                .child(DESK_CAPTION.label_filled(
                    &tokens,
                    tasks.footer(),
                    DeskPaint::Muted.color(&tokens),
                )),
        )
        .into_element()
}

/// One row: the check, the text, and a delete button while the pointer is over it.
#[derive(Clone)]
struct Row {
    index: usize,
    task: Task,
    actions: SharedActions,
}

impl PartialEq for Row {
    fn eq(&self, other: &Self) -> bool {
        self.index == other.index
            && self.task == other.task
            && Rc::ptr_eq(&self.actions, &other.actions)
    }
}

impl Component for Row {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let mut hovered = use_state(|| false);
        let (toggle, remove) = (Rc::clone(&self.actions), Rc::clone(&self.actions));
        let index = self.index;
        let accent = Paint::Accent.color(&tokens);
        let muted = DeskPaint::Muted.color(&tokens);
        let check = rect()
            .width(Size::px(18.0))
            .height(Size::px(18.0))
            .corner_radius(9.0)
            .main_align(Alignment::Center)
            .cross_align(Alignment::Center)
            .border(
                Border::new()
                    .width(1.0)
                    .fill(if self.task.done { accent } else { muted }),
            )
            .background(if self.task.done {
                accent
            } else {
                Paint::Transparent.color(&tokens)
            })
            .maybe_child(self.task.done.then(|| {
                symbolic_icon("object-select-symbolic")
                    .size(IconSize::Mark)
                    .colour(DeskPaint::Background.color(&tokens))
            }));
        let text_colour = if self.task.done {
            muted
        } else {
            DeskPaint::Text.color(&tokens)
        };
        rect()
            .width(Size::fill())
            .min_height(Size::px(48.0))
            .direction(Direction::Horizontal)
            .cross_align(Alignment::Center)
            .padding(Gaps::new(0.0, 8.0, 0.0, 9.0))
            .spacing(11.0)
            .corner_radius(6.0)
            .background(if hovered() {
                DeskPaint::Hover.color(&tokens).with_a(77)
            } else {
                Paint::Transparent.color(&tokens)
            })
            .on_pointer_enter(move |_| hovered.set(true))
            .on_pointer_leave(move |_| hovered.set(false))
            .on_press(move |_| toggle.toggle_task(index))
            .child(check)
            .child(
                rect()
                    .width(Size::flex(1.0))
                    .padding(Gaps::new(12.0, 0.0, 12.0, 0.0))
                    .child(
                        DESK_TEXT
                            .line_spacing(1.2)
                            .paragraph(&tokens, self.task.text.clone())
                            .color(text_colour),
                    ),
            )
            .child(
                rect().opacity(if hovered() { 1.0 } else { 0.0 }).child(
                    desk_icon_button("window-close-symbolic", "Delete task", move |()| {
                        remove.remove_task(index);
                    })
                    .enabled(hovered()),
                ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_read_and_an_entry_that_is_not_a_task_is_dropped() {
        let mut ini = Ini::default();
        ini.set(
            "items",
            r#"[{"text":"milk","done":false},{"text":3,"done":true},{"done":true},{"text":"bread","done":true},7]"#,
        );
        let tasks = Tasks::from_ini(&ini);
        assert_eq!(
            tasks.0,
            [
                Task {
                    text: "milk".into(),
                    done: false
                },
                Task {
                    text: "bread".into(),
                    done: true
                }
            ]
        );
        assert_eq!(Tasks::from_ini(&Ini::default()), Tasks::default());
    }

    #[test]
    fn what_is_written_reads_back_and_keeps_the_keys_it_does_not_know() {
        let mut tasks = Tasks::default();
        assert!(tasks.add("  call back, then \"write\"  "));
        tasks.toggle(0);
        let mut before = Ini::default();
        before.set("other", "kept");
        let written = tasks.to_ini(before);
        let again = Ini::parse(&written.render());
        assert_eq!(Tasks::from_ini(&again), tasks);
        assert_eq!(again.get("other"), Some("kept"));
    }

    #[test]
    fn blank_text_adds_nothing_and_the_footer_counts_what_is_left() {
        let mut tasks = Tasks::default();
        assert!(!tasks.add("   "));
        assert_eq!(tasks.footer(), "All done");
        tasks.add("one");
        tasks.add("two");
        assert_eq!(tasks.footer(), "2 remaining");
        tasks.toggle(0);
        assert_eq!(tasks.footer(), "1 remaining");
        tasks.toggle(1);
        assert_eq!(tasks.footer(), "All done");
        tasks.remove(0);
        tasks.remove(9);
        assert_eq!(tasks.0.len(), 1);
    }
}
