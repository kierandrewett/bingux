//! The editor's state, shared by the views that show it: the engine, what the last layout measured, and the scroll.

use std::cell::{Ref, RefCell, RefMut};
use std::rc::Rc;
use std::time::Instant;

use freya::prelude::*;
use freya_core::elements::paragraph::ParagraphHolderInner;

use super::edit::Editor;
use super::markdown::{from_markdown, to_markdown};

/// Where a block's text was laid out, in the window's logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Placed {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) width: f32,
    pub(crate) height: f32,
}

pub(crate) struct Inner {
    pub(crate) editor: Editor,
    pub(crate) holders: Vec<ParagraphHolder>,
    pub(crate) placed: Vec<Placed>,
    /// The view's own area in the window.
    pub(crate) viewport: Placed,
    /// How far the content is scrolled, in px.
    pub(crate) scroll: f32,
    /// The content's height at the last layout.
    pub(crate) content_height: f32,
    /// The x a run of Up and Down keys keeps, in the window's logical pixels.
    pub(crate) goal_x: Option<f32>,
    /// Scroll so that the caret is in view at the next layout.
    pub(crate) follow: bool,
    pub(crate) moved_at: Instant,
    pub(crate) on_change: Option<EventHandler<String>>,
    pub(crate) notified: u64,
}

/// A note being edited. Clones share it. Make one with [`use_rich_editor`].
#[derive(Clone)]
pub struct RichEditorHandle {
    pub(crate) inner: Rc<RefCell<Inner>>,
    pub(crate) version: State<u64>,
}

impl PartialEq for RichEditorHandle {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.inner, &other.inner)
    }
}

/// An editor holding the note `markdown`, made once for the component that calls it.
pub fn use_rich_editor(markdown: impl FnOnce() -> String) -> RichEditorHandle {
    let version = use_state(|| 0u64);
    let inner = use_hook(move || {
        Rc::new(RefCell::new(Inner {
            editor: Editor::new(from_markdown(&markdown())),
            holders: Vec::new(),
            placed: Vec::new(),
            viewport: Placed::default(),
            scroll: 0.0,
            content_height: 0.0,
            goal_x: None,
            follow: false,
            moved_at: crate::clock::now(),
            on_change: None,
            notified: 0,
        }))
    });
    RichEditorHandle { inner, version }
}

impl RichEditorHandle {
    /// The note as Markdown.
    pub fn markdown(&self) -> String {
        to_markdown(self.inner.borrow().editor.document())
    }

    /// Replaces the note with `markdown`. The history starts again, and the view is told of no change.
    pub fn set_markdown(&self, markdown: &str) {
        {
            let mut inner = self.inner.borrow_mut();
            inner.editor.load(from_markdown(markdown));
            inner.scroll = 0.0;
            inner.notified = inner.editor.revision();
        }
        self.refresh();
    }

    /// The engine, to read.
    pub fn editor(&self) -> Ref<'_, Editor> {
        Ref::map(self.inner.borrow(), |inner| &inner.editor)
    }

    /// Draws every view of the note again.
    pub fn refresh(&self) {
        let mut version = self.version;
        let next = version.peek().wrapping_add(1);
        version.set(next);
    }

    /// Reads the state of the engine now, without subscribing the caller to it.
    pub fn peek(&self) -> Ref<'_, Editor> {
        self.editor()
    }

    pub(crate) fn state(&self) -> RefMut<'_, Inner> {
        self.inner.borrow_mut()
    }

    /// Runs `change` on the engine; when it says it changed something the views are drawn again, the caret is followed and
    /// the owner is told of the new note.
    pub fn update<R>(&self, change: impl FnOnce(&mut Editor) -> R) -> R {
        let (result, notice) = {
            let mut inner = self.inner.borrow_mut();
            let before = inner.editor.revision();
            let result = change(&mut inner.editor);
            inner.moved_at = crate::clock::now();
            inner.follow = true;
            let changed = inner.editor.revision() != before;
            let notice = (changed && inner.editor.revision() != inner.notified)
                .then(|| inner.on_change.clone())
                .flatten();
            if changed {
                inner.notified = inner.editor.revision();
            }
            (result, notice)
        };
        self.refresh();
        if let Some(on_change) = notice {
            on_change.call(self.markdown());
        }
        result
    }

    /// The paragraph that was laid out for `block`, with how it was scaled.
    pub(crate) fn laid_out<R>(
        &self,
        block: usize,
        read: impl FnOnce(&ParagraphHolderInner, Placed) -> R,
    ) -> Option<R> {
        let inner = self.inner.borrow();
        let holder = inner.holders.get(block)?;
        let placed = *inner.placed.get(block)?;
        let layout = holder.0.borrow();
        let layout = layout.as_ref()?;
        Some(read(layout, placed))
    }
}

/// The offset of the UTF-16 unit `unit` of `text`, in characters.
pub(crate) fn chars_at_utf16(text: &str, unit: usize) -> usize {
    let mut seen = 0;
    for (chars, character) in text.chars().enumerate() {
        if seen >= unit {
            return chars;
        }
        seen += character.len_utf16();
    }
    text.chars().count()
}

/// The UTF-16 unit of the character offset `chars` of `text`.
pub(crate) fn utf16_at_chars(text: &str, chars: usize) -> usize {
    text.chars().take(chars).map(char::len_utf16).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_units_and_characters_convert_both_ways() {
        let text = "a😀é";
        assert_eq!(utf16_at_chars(text, 0), 0);
        assert_eq!(utf16_at_chars(text, 2), 3, "the emoji is two units");
        assert_eq!(chars_at_utf16(text, 3), 2);
        assert_eq!(
            chars_at_utf16(text, 2),
            2,
            "inside a pair rounds to the character after"
        );
        assert_eq!(chars_at_utf16(text, 99), 3);
    }
}
