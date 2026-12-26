//! The keyboard layouts of the bar's selector (`InputSourceSelector.qml`).
//!
//! The compositor's input sources reach the bar through `bingux-statusd`'s metrics feed, which [`crate::statusd`] reads once for
//! the whole bar; `bingux_statusd_client::input` reads the layouts out of a record. This module makes the selector's view of
//! them and changes the layout: through `gnoblinctl input select TYPE ID`, which the compositor honours while the session is
//! locked.

use std::process::{Command, Stdio};

use bingux_statusd_client::input::{Layouts, Source};
use bingux_ui::desktop::{LayoutChoice, LayoutView};
use bingux_ui::session_lock::Poster;

use crate::app::Msg;

/// The selector's label is cut to this many characters (`InputSourceSelector.qml:26-31`).
const LABEL_CHARS: usize = 12;

/// What the bar shows of `layouts` while no change is under way and none has failed, or the layout Super+Space has reached.
/// A layout with no short name is labelled with its id.
pub fn view(
    layouts: &Layouts,
    busy: bool,
    error: Option<String>,
    cycling: Option<usize>,
) -> LayoutView {
    LayoutView {
        choices: layouts
            .sources
            .iter()
            .map(|source| {
                let short = if source.short_name.is_empty() {
                    &source.id
                } else {
                    &source.short_name
                };
                LayoutChoice {
                    short: short.chars().take(LABEL_CHARS).collect(),
                    name: source.display_name.clone(),
                }
            })
            .collect(),
        current: layouts.current,
        busy,
        error,
        cycling,
    }
}

/// Changes the layout to `source` with `gnoblinctl input select` on a thread of its own, and posts whether it worked. Nothing
/// is logged: the call carries no secret, and its failure is shown in the menu.
pub fn select(source: &Source, poster: Poster<Msg>) {
    let (kind, id) = (source.kind.clone(), source.id.clone());
    std::thread::spawn(move || {
        let worked = Command::new("gnoblinctl")
            .args(["input", "select", &kind, &id])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success());
        poster.post(Msg::LayoutChanged(worked));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(id: &str, short: &str, name: &str) -> Source {
        Source {
            kind: "xkb".to_owned(),
            id: id.to_owned(),
            short_name: short.to_owned(),
            display_name: name.to_owned(),
        }
    }

    fn layouts(short: &str) -> Layouts {
        Layouts {
            sources: vec![
                source("gb", short, "English (UK)"),
                source("de", "", "German"),
            ],
            current: Some(1),
        }
    }

    #[test]
    fn the_view_lists_the_layouts_and_the_one_in_use() {
        let view = view(&layouts("en"), false, None, None);
        assert_eq!(view.choices.len(), 2);
        assert_eq!(view.current, Some(1));
        assert_eq!(view.choices[0].name, "English (UK)");
        assert_eq!(view.choices[0].short, "en");
    }

    #[test]
    fn a_layout_with_no_short_name_is_labelled_with_its_id() {
        assert_eq!(
            view(&layouts("en"), false, None, None).choices[1].short,
            "de"
        );
    }

    #[test]
    fn the_label_is_cut_to_twelve_characters() {
        let view = view(&layouts("abcdefghijklmnop"), false, None, None);
        assert_eq!(view.choices[0].short, "abcdefghijkl");
    }

    #[test]
    fn what_is_going_on_is_passed_through() {
        let view = view(&layouts("en"), true, Some("no".to_owned()), Some(0));
        assert!(view.busy);
        assert_eq!(view.error.as_deref(), Some("no"));
        assert_eq!(view.cycling, Some(0));
    }
}
