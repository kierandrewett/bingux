//! Giving the keyboard to the browser a web result opened (`BrowserFocus.qml`, `BrowserWindow.js`).
//!
//! A page opened from a background service has no activation token of the search card, so the shell raises the browser itself: it
//! asks which program handles `https` (on a thread of its own, so the plugin's shared thread never waits for `xdg-mime`), looks for one of that program's windows every 100 ms (30 times at most), and activates the
//! one whose title has the search words in it, or, from the fifth try on, its focused window, or its first.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::process::Command;
use std::rc::Rc;

use bingux_shell_host::Say;
use bingux_shell_host::Worker;
use gnoblin::stdlib::ShowOptions;
use gnoblin::stdlib::prelude::*;
use gnoblin::{Client, Gnoblin, LogLevel};

/// How often a window is looked for, and how many times.
const RETRY_MS: u32 = 100;
const ATTEMPTS: u32 = 30;
/// From this try on, a window of the browser is taken even when no title has the words in it.
const FALLBACK_FROM: u32 = 5;

/// A window as the choice sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub id: String,
    pub app_id: String,
    pub title: String,
    pub focused: bool,
}

fn normalise(value: &str) -> String {
    value
        .strip_suffix(".desktop")
        .unwrap_or(value)
        .to_lowercase()
}

/// The window to raise (`BrowserWindow.choose`): of the windows whose application is the browser's desktop id or its startup
/// class, the one whose title has `title` in it; failing that, when `fallback`, the focused one, or the first.
pub fn choose<'a>(
    windows: &'a [Candidate],
    desktop_id: &str,
    startup_class: &str,
    title: &str,
    fallback: bool,
) -> Option<&'a Candidate> {
    let identities: Vec<String> = [desktop_id, startup_class]
        .iter()
        .map(|value| normalise(value))
        .filter(|value| !value.is_empty())
        .collect();
    let matches: Vec<&Candidate> = windows
        .iter()
        .filter(|window| identities.contains(&normalise(&window.app_id)))
        .collect();
    let query = title.to_lowercase();
    let searched = (!query.is_empty())
        .then(|| {
            matches
                .iter()
                .find(|window| window.title.to_lowercase().contains(&query))
        })
        .flatten();
    searched.copied().or_else(|| {
        fallback
            .then(|| {
                matches
                    .iter()
                    .find(|window| window.focused)
                    .or(matches.first())
            })
            .flatten()
            .copied()
    })
}

/// The desktop id of the program that handles `https` (`xdg-mime query default x-scheme-handler/https`).
fn default_browser() -> Option<String> {
    let output = Command::new("/usr/bin/xdg-mime")
        .args(["query", "default", "x-scheme-handler/https"])
        .output()
        .ok()?;
    let id = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    (!id.is_empty()).then_some(id)
}

/// The `StartupWMClass` of a desktop entry, from the application directories (`DesktopEntries.byId(...).startupClass`).
fn startup_class(desktop_id: &str) -> String {
    let file = if desktop_id.ends_with(".desktop") {
        desktop_id.to_owned()
    } else {
        format!("{desktop_id}.desktop")
    };
    let mut dirs: Vec<PathBuf> = Vec::new();
    match std::env::var_os("XDG_DATA_HOME") {
        Some(home) if !home.is_empty() => dirs.push(PathBuf::from(home)),
        _ => {
            if let Some(home) = std::env::var_os("HOME") {
                dirs.push(PathBuf::from(home).join(".local/share"));
            }
        }
    }
    let system = std::env::var("XDG_DATA_DIRS").unwrap_or_default();
    let system = if system.is_empty() {
        "/usr/local/share:/usr/share".to_owned()
    } else {
        system
    };
    dirs.extend(system.split(':').map(PathBuf::from));
    for dir in dirs {
        if let Ok(text) = std::fs::read_to_string(dir.join("applications").join(&file)) {
            return text
                .lines()
                .find_map(|line| line.strip_prefix("StartupWMClass="))
                .map(|class| class.trim().to_owned())
                .unwrap_or_default();
        }
    }
    String::new()
}

/// The compositor's windows.
fn windows(g: &Gnoblin) -> Vec<Candidate> {
    let Ok(windows) = g.host().windows() else {
        return Vec::new();
    };
    windows
        .iter()
        .map(|window| Candidate {
            id: window.id().0.to_string(),
            app_id: window.get_text("app_id").unwrap_or_default(),
            title: window.get_text("title").unwrap_or_default(),
            focused: window.get_bool("focused").unwrap_or(false),
        })
        .collect()
}

/// Shows the window's workspace, brings the window back, raises it and gives it the keyboard.
fn activate(client: &Client) -> gnoblin::Result<()> {
    if let Some(workspace) = client.workspace()?
        && !workspace.active()?
    {
        workspace.show_with(&ShowOptions {
            duration: 250.0,
            progress: 0.0,
            output: None,
        })?;
    }
    client.raise()?;
    client.focus()?;
    Ok(())
}

fn try_once(g: &Gnoblin, desktop_id: &str, class: &str, title: &str, attempt: u32) -> bool {
    let all = windows(g);
    let Some(window) = choose(&all, desktop_id, class, title, attempt >= FALLBACK_FROM) else {
        return false;
    };
    let found = g.clients().ok().and_then(|clients| {
        clients
            .to_list()
            .ok()?
            .into_iter()
            .find(|client| client.id().is_ok_and(|held| held == window.id))
    });
    if let Some(client) = found
        && let Err(error) = activate(&client)
    {
        g.host().say(
            LogLevel::Warn,
            &format!("search: the browser's window could not be raised: {error}"),
        );
    }
    true
}

/// What the core calls when a web result's card has closed: gives the browser's window the keyboard, once it is there.
pub type Focus = Rc<dyn Fn(&str)>;

/// A focus that does nothing, for a shell without a compositor.
pub fn none() -> Focus {
    Rc::new(|_| {})
}

/// What the answer of the lookup thread needs on the plugin thread, which a posted closure cannot carry (it must be `Send`).
struct Looking {
    g: Gnoblin,
    /// A newer request replaces the one that is still looking.
    serial: Rc<Cell<u64>>,
    /// The thread that asks `xdg-mime`, joined when the plugin's generation retires or the next request replaces it.
    _lookup: Option<Worker>,
}

thread_local! {
    /// The focus of this plugin. Every native plugin shares one thread, but each library has its own thread-locals.
    static LOOKING: RefCell<Option<Looking>> = const { RefCell::new(None) };
}

/// The generation retires: no window is looked for any more, and the lookup thread is joined.
pub fn retire() {
    LOOKING.with(|looking| looking.borrow_mut().take());
}

/// The browser is known: look for its window.
fn found(mine: u64, search: Search) {
    let Some((g, serial)) = LOOKING.with(|looking| {
        looking
            .borrow()
            .as_ref()
            .map(|looking| (looking.g.clone(), Rc::clone(&looking.serial)))
    }) else {
        return;
    };
    if serial.get() == mine {
        look(g, Rc::new(RefCell::new(search)), mine, serial);
    }
}

/// The focus of a Gnoblin session.
pub fn live(g: &Gnoblin) -> Focus {
    let host = g.host();
    LOOKING.with(|looking| {
        *looking.borrow_mut() = Some(Looking {
            g: g.clone(),
            serial: Rc::new(Cell::new(0)),
            _lookup: None,
        });
    });
    let poster = host.poster();
    Rc::new(move |title: &str| {
        let title = title.to_owned();
        LOOKING.with(|looking| {
            let mut looking = looking.borrow_mut();
            let Some(looking) = looking.as_mut() else {
                return;
            };
            let mine = looking.serial.get() + 1;
            looking.serial.set(mine);
            looking._lookup = Worker::spawn(
                "search-browser",
                || {},
                move |_| {
                    let Some(desktop_id) = default_browser() else {
                        return;
                    };
                    let class = startup_class(&desktop_id);
                    let _ = poster.post(move |_| {
                        found(
                            mine,
                            Search {
                                attempt: 0,
                                title,
                                desktop_id,
                                class,
                            },
                        );
                    });
                },
            )
            .ok();
        });
    })
}

struct Search {
    attempt: u32,
    title: String,
    desktop_id: String,
    class: String,
}

fn look(g: Gnoblin, search: Rc<RefCell<Search>>, mine: u64, serial: Rc<Cell<u64>>) {
    let again = g.clone();
    let result = g.host().after(RETRY_MS, move |_| {
        if serial.get() != mine {
            return;
        }
        let done = {
            let mut search = search.borrow_mut();
            search.attempt += 1;
            try_once(
                &again,
                &search.desktop_id,
                &search.class,
                &search.title,
                search.attempt,
            ) || search.attempt >= ATTEMPTS
        };
        if !done {
            look(again.clone(), search, mine, serial);
        }
    });
    if let Err(error) = result {
        g.host().say(
            LogLevel::Warn,
            &format!("search: the browser could not be looked for: {error}"),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(id: &str, app_id: &str, title: &str, focused: bool) -> Candidate {
        Candidate {
            id: id.to_owned(),
            app_id: app_id.to_owned(),
            title: title.to_owned(),
            focused,
        }
    }

    #[test]
    fn a_window_whose_title_has_the_words_is_taken_at_once() {
        let windows = [
            window("1", "firefox", "Home", true),
            window("2", "firefox", "Rust Docs - Mozilla Firefox", false),
        ];
        let chosen = choose(&windows, "firefox.desktop", "", "rust docs", false);
        assert_eq!(chosen.map(|w| w.id.as_str()), Some("2"));
    }

    #[test]
    fn without_the_words_nothing_is_taken_until_the_fallback_then_the_focused_window() {
        let windows = [
            window("1", "firefox", "Home", false),
            window("2", "firefox", "Other", true),
        ];
        assert_eq!(choose(&windows, "firefox.desktop", "", "docs", false), None);
        let chosen = choose(&windows, "firefox.desktop", "", "docs", true);
        assert_eq!(chosen.map(|w| w.id.as_str()), Some("2"));
        let unfocused = [window("1", "firefox", "Home", false)];
        let chosen = choose(&unfocused, "firefox.desktop", "", "docs", true);
        assert_eq!(
            chosen.map(|w| w.id.as_str()),
            Some("1"),
            "the first, when none is focused"
        );
    }

    #[test]
    fn the_startup_class_and_case_name_the_browser_too() {
        let windows = [
            window("1", "Chromium-browser", "x", false),
            window("2", "kitty", "x", true),
        ];
        let chosen = choose(&windows, "chromium.desktop", "chromium-browser", "", true);
        assert_eq!(chosen.map(|w| w.id.as_str()), Some("1"));
        assert_eq!(
            choose(&windows, "", "", "", true),
            None,
            "no identity matches nothing"
        );
    }
}
