//! The Media panel (`SidebarMedia.qml`): one card for each player on the session bus, with its art, title, artist, seek bar and
//! transport, or a message when nothing plays.
//!
//! The players come from Gnoblin's `media` service (MPRIS); the controller reads them every second, which is also what moves
//! the seek bar, and writes what changed to a [`Shared`] the tree reads. A press goes straight back to the player.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use crate::covers::Covers;
use bingux_shell_host::LateWaker;
use bingux_shell_host::Say;
use bingux_shell_panes::ui::state_message::{StateMessage, Tone};
use bingux_ui::embed::Shared;
use bingux_ui::embed::view::*;
use bingux_ui::media::{
    ArtworkKind, Seek, TransportAction, artwork, format_time, timeline, transport,
};
use bingux_ui::motion::use_tween_in_out_cubic;
use bingux_ui::prelude::use_tokens;
use bingux_ui::style::desktop::{DESK_CAPTION, DESK_TEXT_STRONG};
use bingux_ui::style::{DeskMotion, DeskPaint, Paint};
use gnoblin::services::ObjectsServicesExt;
use gnoblin::services::media::{Media as MediaService, MediaPlayer, PlaybackState};
use gnoblin::{Gnoblin, LogLevel};

/// The card's padding, and the art's size when it is not expanded (`MediaControls.qml`, `smallArtSize` of the compact card).
const PAD: f32 = 12.0;
const SMALL_ART: f32 = 48.0;

/// How often the players are read again (and the seek bar moves).
pub const POLL_MS: u32 = 1000;

/// A track longer than this is one a person seeks in, so the skip buttons seek ten seconds (`MediaMatch.js:131-170`).
const SEEKING_LENGTH: f64 = 600.0;

/// What a card shows of a player.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlayerView {
    pub identity: String,
    pub title: String,
    pub artist: String,
    /// The cover, when the player names a file for it, or an address that has been fetched ([`crate::covers`]).
    pub art: Option<PathBuf>,
    /// The player names a cover at all, fetched yet or not (`trackArtUrl.length > 0`): the card opens with the art expanded.
    pub has_art: bool,
    pub playing: bool,
    pub position: f64,
    pub length: Option<f64>,
    pub can_seek: bool,
    pub can_previous: bool,
    pub can_next: bool,
    /// The skip buttons seek ten seconds instead of changing the track.
    pub prefers_seeking: bool,
}

impl PlayerView {
    /// What the title says (`trackTitle || identity`, else "Not Playing").
    pub fn heading(&self) -> String {
        if !self.title.is_empty() {
            self.title.clone()
        } else if !self.identity.is_empty() {
            self.identity.clone()
        } else {
            "Not Playing".to_owned()
        }
    }

    /// What the artist line says (`trackArtist || identity`).
    pub fn subheading(&self) -> String {
        if self.artist.is_empty() {
            self.identity.clone()
        } else {
            self.artist.clone()
        }
    }
}

/// The path a `file://` cover names; any other address has no file of its own and is [fetched](crate::covers::Covers).
fn art_path(url: &str) -> Option<PathBuf> {
    let path = url.strip_prefix("file://")?;
    let mut decoded = Vec::with_capacity(path.len());
    let bytes = path.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%'
            && at + 2 < bytes.len()
            && let Ok(pair) = std::str::from_utf8(&bytes[at + 1..at + 3])
            && let Ok(byte) = u8::from_str_radix(pair, 16)
        {
            decoded.push(byte);
            at += 3;
        } else {
            decoded.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8(decoded).ok().map(PathBuf::from)
}

/// What a player is read as.
fn view_of(player: &MediaPlayer, covers: &Covers) -> PlayerView {
    let length = player
        .length()
        .ok()
        .flatten()
        .filter(|length| *length > 0.0);
    let art = Some(player.art_url().unwrap_or_default()).filter(|url| !url.is_empty());
    PlayerView {
        identity: player.identity().unwrap_or_default(),
        title: player.title().unwrap_or_default(),
        artist: player.artist().unwrap_or_default().join(", "),
        art: art
            .clone()
            .and_then(|url| art_path(&url).or_else(|| covers.file(&url))),
        has_art: art.is_some(),
        playing: player.playback().ok() == Some(PlaybackState::Playing),
        position: player.position().unwrap_or(0.0).max(0.0),
        length,
        can_seek: player.can_seek().unwrap_or(false) && length.is_some(),
        can_previous: player.can_go_previous().unwrap_or(false),
        can_next: player.can_go_next().unwrap_or(false),
        prefers_seeking: length.is_some_and(|length| length > SEEKING_LENGTH),
    }
}

/// The `media` service of the session.
fn bind(g: &Gnoblin) -> gnoblin::Result<MediaService> {
    let services = g.objects()?.services()?;
    MediaService::get(&services)
}

/// The players, and what a press does to one.
pub struct Media {
    state: Shared<Vec<PlayerView>>,
    service: Option<MediaService>,
    players: RefCell<Vec<MediaPlayer>>,
    covers: Covers,
    wake: LateWaker,
}

impl Media {
    /// Binds the service. A desktop without it shows the empty message.
    pub fn start(g: &Gnoblin, wake: LateWaker) -> Rc<Self> {
        let service = bind(g)
            .map_err(|error| {
                g.host().say(
                    LogLevel::Warn,
                    &format!("sidebar: the media players could not be read: {error}"),
                );
            })
            .ok();
        let media = Rc::new(Self {
            state: Shared::new(Vec::new()),
            service,
            players: RefCell::default(),
            covers: Covers::new(),
            wake,
        });
        media.refresh();
        media
    }

    pub fn state(&self) -> &Shared<Vec<PlayerView>> {
        &self.state
    }

    /// Reads every player again and writes what differs.
    pub fn refresh(&self) {
        let Some(service) = &self.service else {
            return;
        };
        let players = service.players().unwrap_or_default();
        let views: Vec<PlayerView> = players
            .iter()
            .map(|player| view_of(player, &self.covers))
            .collect();
        *self.players.borrow_mut() = players;
        if self.state.set(views) {
            self.wake.wake();
        }
    }

    /// A button of the transport row of player `index`.
    pub fn act(&self, index: usize, action: TransportAction) {
        let players = self.players.borrow();
        let Some(player) = players.get(index) else {
            return;
        };
        let _ = match action {
            TransportAction::PlayPause => player.toggle().map(drop),
            TransportAction::Previous => player.previous().map(drop),
            TransportAction::Next => player.next().map(drop),
            TransportAction::SkipBack => player.seek(-10.0).map(drop),
            TransportAction::SkipForward => player.seek(10.0).map(drop),
            TransportAction::Shuffle | TransportAction::Repeat => Ok(()),
        };
        drop(players);
        self.refresh();
    }

    /// The seek bar of player `index` was moved to `seconds`.
    pub fn seek(&self, index: usize, seconds: f64) {
        if let Some(player) = self.players.borrow().get(index) {
            let _ = player.set_position(seconds);
        }
        self.refresh();
    }
}

/// The panel.
#[derive(Clone)]
pub struct MediaPane {
    pub media: Rc<Media>,
}

impl PartialEq for MediaPane {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.media, &other.media)
    }
}

impl Component for MediaPane {
    fn render(&self) -> impl IntoElement {
        // Every hook is called on every render, with a player or without: a hook that only some renders call panics the
        // component when the first player appears.
        let tokens = use_tokens();
        let players = self.media.state().use_value();
        if players.is_empty() {
            return StateMessage::new(Tone::Neutral, "Nothing is playing")
                .icon("applications-multimedia-symbolic")
                .detail("Play music or a video in an app to control it here.")
                .fill()
                .into_element();
        }
        let several = players.len() > 1;
        let mut column = rect()
            .width(Size::fill())
            .direction(Direction::Vertical)
            .spacing(8.0);
        for (index, player) in players.iter().enumerate() {
            let mut block = rect()
                .width(Size::fill())
                .direction(Direction::Vertical)
                .spacing(8.0);
            if several {
                block = block.child(rect().padding(Gaps::new(0.0, 0.0, 0.0, 4.0)).child(
                    DESK_CAPTION.label_filled(
                        &tokens,
                        player.identity.clone(),
                        DeskPaint::Muted.color(&tokens),
                    ),
                ));
            }
            block = block.child(Card {
                index,
                player: player.clone(),
                media: Rc::clone(&self.media),
            });
            column = column.child(block.key(index));
        }
        ScrollView::new()
            .width(Size::fill())
            .height(Size::fill())
            .child(column)
            .into_element()
    }
}

/// One player's card (`MediaControls.qml`, compact): a rounded elevated box with the art and the text over the seek bar and the
/// transport row.
#[derive(Clone)]
struct Card {
    index: usize,
    player: PlayerView,
    media: Rc<Media>,
}

impl PartialEq for Card {
    fn eq(&self, other: &Self) -> bool {
        self.index == other.index
            && self.player == other.player
            && Rc::ptr_eq(&self.media, &other.media)
    }
}

impl Component for Card {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let player = &self.player;
        let index = self.index;
        let muted = DeskPaint::Muted.color(&tokens);
        // The art opens expanded to the card's width while the player names a cover, until the tile is pressed
        // (`SidebarMedia.qml:46` binds `artworkExpanded`; `toggleArtwork` assigns it and ends the binding), and the card follows the
        // tile over 280 ms along in-out cubic (`MediaControls.qml:109-114`).
        let mut toggled = use_state(|| None::<bool>);
        let mut width = use_state(|| 0.0_f32);
        let expanded = toggled().unwrap_or(player.has_art);
        let open = use_tween_in_out_cubic(
            f32::from(u8::from(expanded)),
            DeskMotion::MediaExpand.duration(&tokens),
        );
        let full = (width() - 2.0 * PAD).max(SMALL_ART);
        let art_side = SMALL_ART + (full - SMALL_ART) * open;
        let art = rect()
            // An absolute child is placed from the card's padded content box, so the art goes back up by the padding the open art adds.
            .position(Position::new_absolute().left(0.0).top(-(full + 8.0) * open))
            .width(Size::px(art_side))
            .height(Size::px(art_side))
            .layer(Layer::Relative(2))
            .on_press(move |_| toggled.set(Some(!expanded)))
            .child(
                artwork(player.art.clone(), player.heading())
                    .kind(ArtworkKind::Song)
                    .cross_fade(true)
                    .side(art_side)
                    .label(if expanded {
                        "Collapse album artwork".to_owned()
                    } else {
                        "Expand album artwork".to_owned()
                    }),
            );
        let head = rect()
            .width(Size::fill())
            .direction(Direction::Horizontal)
            .cross_align(Alignment::Center)
            .child(
                rect()
                    .width(Size::px((SMALL_ART + 12.0) * (1.0 - open)))
                    .height(Size::px(SMALL_ART * (1.0 - open))),
            )
            .child(
                rect()
                    .width(Size::flex(1.0))
                    .direction(Direction::Vertical)
                    .spacing(2.0)
                    .child(
                        DESK_TEXT_STRONG
                            .label(&tokens, player.heading())
                            .max_lines(1)
                            .text_overflow(TextOverflow::Ellipsis),
                    )
                    .child(
                        DESK_CAPTION
                            .label_filled(&tokens, player.subheading(), muted)
                            .max_lines(1)
                            .text_overflow(TextOverflow::Ellipsis),
                    ),
            );
        let seek_media = Rc::clone(&self.media);
        let bar = timeline(player.position, player.length, move |seek: Seek| {
            if seek.done {
                seek_media.seek(index, seek.to);
            }
        });
        let act_media = Rc::clone(&self.media);
        let mut row = transport(player.playing, move |action: TransportAction| {
            act_media.act(index, action);
        })
        .compact()
        .can_previous(player.can_previous || player.prefers_seeking)
        .can_next(player.can_next || player.prefers_seeking)
        .enabled(true);
        if player.prefers_seeking {
            row = row.skips();
        }
        let times = rect()
            .width(Size::fill())
            .direction(Direction::Horizontal)
            .cross_align(Alignment::Center)
            .child(
                rect()
                    .width(Size::px(48.0))
                    .child(DESK_CAPTION.label_filled(&tokens, format_time(player.position), muted)),
            )
            .child(
                rect()
                    .width(Size::flex(1.0))
                    .main_align(Alignment::Center)
                    .direction(Direction::Horizontal)
                    .child(row),
            )
            .child(
                rect()
                    .width(Size::px(48.0))
                    .main_align(Alignment::End)
                    .direction(Direction::Horizontal)
                    .child(DESK_CAPTION.label_filled(
                        &tokens,
                        player.length.map_or_else(String::new, format_time),
                        muted,
                    )),
            );
        rect()
            .width(Size::fill())
            .direction(Direction::Vertical)
            .spacing(8.0)
            .padding(Gaps::new(PAD + (full + 8.0) * open, PAD, PAD, PAD))
            .corner_radius(12.0)
            .background(Paint::Desk(DeskPaint::Elevated).color(&tokens))
            .on_sized(move |event: Event<SizedEventData>| width.set_if_modified(event.area.width()))
            .child(head)
            .maybe_child(player.can_seek.then_some(bar))
            .child(times)
            .child(art)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_cover_is_a_path_and_anything_else_has_none() {
        assert_eq!(
            art_path("file:///srv/music/My%20Album/cover.jpg"),
            Some(PathBuf::from("/srv/music/My Album/cover.jpg"))
        );
        assert_eq!(art_path("https://example.com/cover.jpg"), None);
        assert_eq!(art_path(""), None);
    }

    #[test]
    fn the_heading_falls_back_to_the_player_and_then_to_not_playing() {
        let mut player = PlayerView::default();
        assert_eq!(player.heading(), "Not Playing");
        player.identity = "Player".into();
        assert_eq!(player.heading(), "Player");
        assert_eq!(player.subheading(), "Player");
        player.title = "Song".into();
        player.artist = "Band".into();
        assert_eq!(player.heading(), "Song");
        assert_eq!(player.subheading(), "Band");
    }
}
