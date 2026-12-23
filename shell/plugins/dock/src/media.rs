//! The media players of the session as the dock's app menu shows them (`MediaMatch.js`, `MediaControls.qml`).
//!
//! A player is read from Gnoblin's media service (MPRIS); it belongs to a tile when its desktop entry is one of the tile's names,
//! or, for a player that names none, when its bus name is (a Chromium-based browser's generic bus is matched by its identity
//! instead). A card's buttons step by track, or by ten seconds for a player that plays long video.

use std::collections::HashSet;

use bingux_ui::desktop::{MediaAction, MediaView};

/// How far a seek button jumps (`MediaMatch.step`).
const SEEK_STEP: f64 = 10.0;
/// A player of something longer than this is seeked, not stepped (`MediaMatch.prefersSeeking`: ten minutes).
const LONG_FORM: f64 = 600.0;
/// Apps that play video: their buttons seek.
const SEEKING_APPS: [&str; 6] = [
    "mpv",
    "celluloid",
    "io.github.celluloid_player.celluloid",
    "totem",
    "org.gnome.totem",
    "org.gnome.showtime",
];
const BUS_PREFIX: &str = "org.mpris.MediaPlayer2.";

/// One player, as far as the menu goes. Seconds are seconds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Player {
    /// The player's bus name: what a command names it by.
    pub id: String,
    pub identity: String,
    pub desktop_entry: String,
    pub title: String,
    pub artist: String,
    /// The art as the player gave it: a `file://` URL or another one.
    pub art_url: String,
    pub playing: bool,
    pub position: f64,
    pub length: f64,
    pub can_play: bool,
    pub can_pause: bool,
    pub can_seek: bool,
    pub can_next: bool,
    pub can_previous: bool,
}

/// What a card's button does to a player.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Command {
    Previous,
    Next,
    Play,
    Pause,
    /// Jump by this many seconds, either way.
    SeekBy(f64),
    /// Go to this many seconds from the start.
    SeekTo(f64),
}

fn normalise(value: &str) -> String {
    value
        .strip_suffix(".desktop")
        .or_else(|| value.strip_suffix(".DESKTOP"))
        .unwrap_or(value)
        .to_lowercase()
}

/// The bus name without its prefix and an instance suffix: `chromium` for `org.mpris.MediaPlayer2.chromium.instance1234`.
fn bus_identity(bus: &str) -> String {
    let name = bus.strip_prefix(BUS_PREFIX).unwrap_or(bus);
    let name = match name.find(".instance") {
        Some(at) => &name[..at],
        None => name,
    };
    normalise(name)
}

impl Player {
    /// Whether the tile with these names is the player's app (`MediaMatch.matches`).
    pub fn is_of(&self, identities: &HashSet<String>, entry_name: Option<&str>) -> bool {
        let desktop = normalise(&self.desktop_entry);
        if !desktop.is_empty() {
            return identities.contains(&desktop);
        }
        let bus = bus_identity(&self.id);
        let identity = normalise(&self.identity);
        if bus == "chromium" && !identity.is_empty() {
            return identities.contains(&identity)
                || entry_name.is_some_and(|name| normalise(name) == identity);
        }
        !bus.is_empty() && identities.contains(&bus)
    }

    /// Long video (or an app made for it): the previous and next buttons seek (`MediaMatch.prefersSeeking`).
    pub fn seeks(&self) -> bool {
        self.length > LONG_FORM || SEEKING_APPS.contains(&normalise(&self.desktop_entry).as_str())
    }

    /// What the card draws.
    pub fn view(&self) -> MediaView {
        let seeks = self.seeks();
        MediaView {
            title: if self.title.is_empty() {
                self.identity.clone()
            } else {
                self.title.clone()
            },
            artist: if self.artist.is_empty() {
                self.identity.clone()
            } else {
                self.artist.clone()
            },
            art: art_path(&self.art_url),
            playing: self.playing,
            position: self.position.clamp(0.0, self.length.max(0.0)),
            length: self.length.max(0.0),
            can_previous: if seeks {
                self.can_seek
            } else {
                self.can_previous
            },
            can_toggle: if self.playing {
                self.can_pause
            } else {
                self.can_play
            },
            can_next: if seeks { self.can_seek } else { self.can_next },
            can_seek: self.can_seek && self.length > 0.0,
            seeks,
        }
    }

    /// The command a button of the card means for this player (`MediaMatch.step`; the play button pauses a player that plays), or
    /// none for what asks nothing of it.
    pub fn command(&self, action: MediaAction) -> Option<Command> {
        let step = |direction: f64| {
            let wanted = direction * SEEK_STEP;
            let wanted = wanted.max(-self.position);
            if self.length > 0.0 {
                wanted.min((self.length - self.position).max(0.0))
            } else {
                wanted
            }
        };
        Some(match action {
            MediaAction::Previous if self.seeks() => Command::SeekBy(step(-1.0)),
            MediaAction::Previous => Command::Previous,
            MediaAction::Next if self.seeks() => Command::SeekBy(step(1.0)),
            MediaAction::Next => Command::Next,
            MediaAction::Toggle if self.playing => Command::Pause,
            MediaAction::Toggle => Command::Play,
            MediaAction::Seek(position) => Command::SeekTo(position),
            // Holding the bar asks nothing of the player.
            MediaAction::Scrub(_) => return None,
        })
    }
}

/// The file of a `file://` art URL, percent-decoded; empty for any other kind of URL, which the card does not fetch.
pub fn art_path(url: &str) -> String {
    let Some(path) = url.strip_prefix("file://") else {
        return String::new();
    };
    let bytes = path.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && let Some(code) = path
                .get(index + 1..index + 3)
                .and_then(|hex| u8::from_str_radix(hex, 16).ok())
        {
            out.push(code);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> HashSet<String> {
        list.iter().map(|name| (*name).to_owned()).collect()
    }

    fn player() -> Player {
        Player {
            id: "org.mpris.MediaPlayer2.mailplayer".into(),
            identity: "Mail player".into(),
            title: "Song".into(),
            position: 30.0,
            length: 200.0,
            can_play: true,
            can_pause: true,
            can_seek: true,
            can_next: true,
            can_previous: true,
            ..Player::default()
        }
    }

    #[test]
    fn a_player_belongs_to_the_tile_its_desktop_entry_names() {
        let mut player = player();
        player.desktop_entry = "org.example.Player.desktop".into();
        assert!(player.is_of(&names(&["org.example.player"]), None));
        assert!(
            !player.is_of(&names(&["mailplayer"]), None),
            "the bus name does not override an entry"
        );
    }

    #[test]
    fn a_player_with_no_entry_belongs_to_the_tile_its_bus_name_names() {
        let mut player = player();
        assert!(player.is_of(&names(&["mailplayer"]), None));
        player.id = "org.mpris.MediaPlayer2.mailplayer.instance4021".into();
        assert!(player.is_of(&names(&["mailplayer"]), None));
        assert!(!player.is_of(&names(&["other"]), None));
    }

    #[test]
    fn the_generic_chromium_bus_is_matched_by_the_players_identity() {
        let mut player = player();
        player.id = "org.mpris.MediaPlayer2.chromium.instance9".into();
        player.identity = "Fork Browser".into();
        assert!(player.is_of(&names(&["fork browser"]), None));
        assert!(player.is_of(&names(&[]), Some("Fork Browser")));
        assert!(!player.is_of(&names(&["chromium"]), None));
    }

    #[test]
    fn the_buttons_seek_by_ten_seconds_for_long_video_and_step_otherwise() {
        let mut player = player();
        assert_eq!(player.command(MediaAction::Next), Some(Command::Next));
        assert_eq!(
            player.command(MediaAction::Previous),
            Some(Command::Previous)
        );
        player.length = 3000.0;
        assert!(player.seeks());
        assert_eq!(
            player.command(MediaAction::Next),
            Some(Command::SeekBy(10.0))
        );
        assert_eq!(
            player.command(MediaAction::Previous),
            Some(Command::SeekBy(-10.0))
        );
        player.position = 4.0;
        assert_eq!(
            player.command(MediaAction::Previous),
            Some(Command::SeekBy(-4.0))
        );
        player.position = 2995.0;
        assert_eq!(
            player.command(MediaAction::Next),
            Some(Command::SeekBy(5.0))
        );
    }

    #[test]
    fn the_play_button_pauses_a_player_that_plays() {
        let mut player = player();
        assert_eq!(player.command(MediaAction::Toggle), Some(Command::Play));
        player.playing = true;
        assert_eq!(player.command(MediaAction::Toggle), Some(Command::Pause));
        assert_eq!(
            player.command(MediaAction::Seek(12.0)),
            Some(Command::SeekTo(12.0))
        );
        assert_eq!(player.command(MediaAction::Scrub(true)), None);
    }

    #[test]
    fn a_card_enables_the_buttons_the_player_allows() {
        let mut player = player();
        player.can_next = false;
        let view = player.view();
        assert!(view.can_previous && !view.can_next && view.can_toggle && view.can_seek);
        player.can_seek = false;
        player.length = 3000.0;
        let view = player.view();
        assert!(
            !view.can_previous && !view.can_next,
            "a seeking player's buttons need seeking"
        );
    }

    #[test]
    fn art_is_a_file_url_decoded() {
        assert_eq!(
            art_path("file:///tmp/cover%20one.png"),
            "/tmp/cover one.png"
        );
        assert_eq!(art_path("https://example.com/cover.png"), "");
        assert_eq!(art_path(""), "");
    }
}
