//! The note editor: a note with every kind of block, an empty one that shows the placeholder, and a read-only one. Click in a
//! specimen to type; try `# `, `- `, `**bold**`, or `/` for the command menu; right click for the context menu.

use bingux_ui::prelude::*;
use bingux_ui::rich_editor::{rich_editor, use_rich_editor};
use freya::prelude::*;

use crate::model::Spec;

const NOTE: &str = "# Shopping\n\nThings for **Saturday**, in *no particular order* and ~~no hurry~~.\n\n- [x] bread\n- [ ] oat milk\n   - the green carton\n- [ ] `rsync` (the cable, not the program)\n\n1. wash\n2. dry\n\n> Write it down so you do not have to remember it.\n\n```\nlet total = 3 + 4;\n```\n\n---\n\n| Item | Price |\n| --- | --- |\n| bread | 2 |\n\nSee [the shop](https://example.org).";

fn frame(editor: impl IntoElement) -> Element {
    rect()
        .width(Size::fill())
        .height(Size::fill())
        .background((27, 27, 27))
        .child(editor)
        .into_element()
}

fn full() -> Element {
    let note = use_rich_editor(|| NOTE.to_owned());
    frame(
        rich_editor(note)
            .label("Note")
            .placeholder("Write a note… Type / for commands"),
    )
}

fn empty() -> Element {
    let note = use_rich_editor(String::new);
    frame(
        rich_editor(note)
            .label("Note")
            .placeholder("Write a note… Type / for commands"),
    )
}

fn read_only() -> Element {
    let note = use_rich_editor(|| NOTE.to_owned());
    frame(rich_editor(note).label("Note").read_only(true))
}

pub const RICH_EDITOR: &[Spec] = &[
    Spec::live(
        "A note with every block: headings, tasks, lists, a quote, code, a rule, a table",
        full,
    )
    .page(420.0),
    Spec::live(
        "An empty note: the placeholder, then type / for the commands",
        empty,
    )
    .page(160.0),
    Spec::live("Read only: select and copy, no edits", read_only).page(260.0),
];
