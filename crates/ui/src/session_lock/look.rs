//! The lock screen follows the desktop's colour scheme and accent while it is up.
//!
//! The QML lock read both keys of `org.gnome.desktop.interface` (`Theme.qml`'s `accentReader` and `appearanceMonitor`) and kept
//! reading them: an accent chosen in Settings while the screen was locked tinted it at once, and the colour scheme chose how soft
//! the accent is. [`Appearance::default`] reads nothing from the system, so a lock made with it alone would stay blue and dark.
//!
//! [`start`] reads the desktop's appearance on a thread of its own ([`Appearance::session`] blocks) when it starts and again
//! whenever [`LookSource`] says something may have changed, and hands each new one to the loop of the lock. Only the scheme and
//! the accent are taken ([`take_followed`]): reduced motion and the corner radius stay as the program made the roots with them,
//! since the flat renderer's reduced motion is not the person's setting. A `BINGUX_COLOR_SCHEME` or `BINGUX_ACCENT` pin in the
//! environment wins over every source, as it does for every window.

use std::sync::mpsc::{Sender, channel};

use crate::embed::{Appearance, AppearanceWatch, watch_session_appearance};

/// What a source calls when something may have changed, on any thread.
type Notify = Box<dyn Fn() + Send + Sync>;

/// Where the lock reads the desktop's scheme and accent, and how it hears that they may have changed.
pub struct LookSource {
    read: Box<dyn Fn() -> Appearance + Send>,
    listen: Box<dyn FnOnce(Notify) -> Option<AppearanceWatch>>,
}

impl LookSource {
    /// A source of your own: `read` gives the appearance now (it runs on the reader thread and may block) and `listen` starts
    /// what calls the function it is given when something may have changed, returning what keeps the listeners alive.
    pub fn new(
        read: impl Fn() -> Appearance + Send + 'static,
        listen: impl FnOnce(Notify) -> Option<AppearanceWatch> + 'static,
    ) -> Self {
        Self {
            read: Box::new(read),
            listen: Box::new(listen),
        }
    }

    /// The desktop's: every source bingux-ui reads for a window, and the changes `gsettings monitor`, the portal and
    /// `bingux.toml` report.
    pub fn session() -> Self {
        Self::new(Appearance::session, |changed| {
            Some(watch_session_appearance(changed))
        })
    }
}

/// The running reader. Dropping it stops the listeners and, once its channel closes, the thread.
pub(super) struct Follower {
    asks: Sender<()>,
    _watch: Option<AppearanceWatch>,
}

impl Follower {
    /// Says that the appearance may have changed, so it is read again. Bursts are read once.
    #[cfg(test)]
    pub(super) fn changed(&self) {
        let _ = self.asks.send(());
    }
}

/// Starts the listeners and the reader. `deliver` receives the first appearance read and every later one that differs from the
/// one before it, on the reader's thread.
pub(super) fn start(source: LookSource, deliver: impl Fn(Appearance) + Send + 'static) -> Follower {
    let (asks, heard) = channel::<()>();
    let LookSource { read, listen } = source;
    let spawned = std::thread::Builder::new()
        .name("bingux-lock-look".into())
        .spawn(move || {
            let mut last: Option<Appearance> = None;
            while heard.recv().is_ok() {
                while heard.try_recv().is_ok() {}
                let next = read();
                if last.as_ref() != Some(&next) {
                    last = Some(next.clone());
                    deliver(next);
                }
            }
        });
    let notify = asks.clone();
    let watch = spawned.is_ok().then(|| {
        listen(Box::new(move || {
            let _ = notify.send(());
        }))
    });
    let follower = Follower {
        asks,
        _watch: watch.flatten(),
    };
    let _ = follower.asks.send(());
    follower
}

/// The scheme and the accent of `live` in `current`; everything else of `current` stays.
pub(super) fn take_followed(current: &mut Appearance, live: &Appearance) -> bool {
    if current.scheme == live.scheme && current.accent == live.accent {
        return false;
    }
    current.scheme = live.scheme;
    current.accent.clone_from(&live.accent);
    true
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::RecvTimeoutError;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use freya::prelude::*;

    use super::*;
    use crate::desktop::{CardView, ClockFace, FieldText, FieldView, ScreenView, session_screen};
    use crate::embed::{EmbedRoot, Scheme};
    use crate::style::desktop::SessionPalette;
    use crate::theme::Tokens;

    /// The longest a test waits for the reader thread, which answers in microseconds when it answers at all.
    const PATIENCE: Duration = Duration::from_secs(10);

    fn appearance(accent: &str, scheme: Scheme) -> Appearance {
        Appearance {
            accent: accent.to_owned(),
            scheme,
            reduced_motion: true,
            corner_radius: 12.0,
        }
    }

    /// What a test hands the follower: the appearance it will read, and the function the follower gave its listener.
    struct Rig {
        live: Arc<Mutex<Appearance>>,
        notify: Arc<Mutex<Option<Notify>>>,
    }

    fn source(rig: &Rig) -> LookSource {
        let live = Arc::clone(&rig.live);
        let slot = Arc::clone(&rig.notify);
        LookSource::new(
            move || live.lock().unwrap().clone(),
            move |notify| {
                *slot.lock().unwrap() = Some(notify);
                None
            },
        )
    }

    fn rig(first: Appearance) -> Rig {
        Rig {
            live: Arc::new(Mutex::new(first)),
            notify: Arc::default(),
        }
    }

    fn next(received: &std::sync::mpsc::Receiver<Appearance>) -> Appearance {
        match received.recv_timeout(PATIENCE) {
            Ok(appearance) => appearance,
            Err(RecvTimeoutError::Timeout) => panic!(
                "the follower read nothing in {PATIENCE:?}: the reader thread is stuck or never started"
            ),
            Err(RecvTimeoutError::Disconnected) => {
                panic!("the reader thread ended before it read")
            }
        }
    }

    #[test]
    fn a_followed_look_takes_the_scheme_and_the_accent_and_keeps_the_rest() {
        let mut current = Appearance {
            reduced_motion: true,
            corner_radius: 7.0,
            ..appearance("blue", Scheme::PreferDark)
        };
        let live = Appearance {
            reduced_motion: false,
            corner_radius: 12.0,
            ..appearance("red", Scheme::PreferLight)
        };
        assert!(take_followed(&mut current, &live));
        assert_eq!(current.accent, "red");
        assert_eq!(current.scheme, Scheme::PreferLight);
        assert!(current.reduced_motion, "the flat renderer's stays");
        assert_eq!(current.corner_radius, 7.0);
        assert!(!take_followed(&mut current, &live), "nothing changed");
    }

    #[test]
    fn the_reader_sends_the_first_reading_and_each_change_but_not_a_repeat() {
        let rig = rig(appearance("blue", Scheme::PreferDark));
        let (send, received) = channel();
        let follower = start(source(&rig), move |next| {
            let _ = send.send(next);
        });
        assert_eq!(next(&received).accent, "blue", "read at start");

        *rig.live.lock().unwrap() = appearance("red", Scheme::PreferDark);
        follower.changed();
        assert_eq!(next(&received).accent, "red", "read when asked");

        // The listener's function asks too, and an equal reading is not sent again.
        let notify = rig.notify.lock().unwrap();
        (notify.as_ref().expect("the listener was started"))();
        follower.changed();
        assert!(
            matches!(
                received.recv_timeout(Duration::from_millis(300)),
                Err(RecvTimeoutError::Timeout)
            ),
            "the same reading twice is one delivery"
        );
        drop(notify);

        *rig.live.lock().unwrap() = appearance("red", Scheme::PreferLight);
        follower.changed();
        assert_eq!(next(&received).scheme, Scheme::PreferLight);
    }

    fn lock_screen() -> Element {
        lock_screen_over(None)
    }

    fn lock_screen_over(wallpaper: Option<std::path::PathBuf>) -> Element {
        session_screen(
            ScreenView {
                card: CardView {
                    name: "Ada Lovelace".to_owned(),
                    picture: None,
                    status: "Password:".to_owned(),
                    error: false,
                    field: FieldView {
                        prompt: "Password".to_owned(),
                        text: FieldText::Masked(0),
                        enabled: true,
                        focused: false,
                        submit_label: "Unlock".to_owned(),
                        backdrop: None,
                    },
                    retry: false,
                    shakes: 0,
                },
                clock: ClockFace {
                    date: "Sun 20 Dec".to_owned(),
                    time: "17:44".to_owned(),
                    period: None,
                },
                wallpaper,
                leaving: false,
            },
            |()| {},
            |()| {},
        )
        .into_element()
    }

    /// A 16 by 9 picture of one colour, as a 24-bit BMP in the temporary directory.
    fn solid_picture(name: &str, [red, green, blue]: [u8; 3]) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(name);
        let (width, height) = (16_u32, 9_u32);
        let row = width * 3;
        let size = 54 + row * height;
        let mut bytes = Vec::with_capacity(size as usize);
        bytes.extend_from_slice(b"BM");
        bytes.extend_from_slice(&size.to_le_bytes());
        bytes.extend_from_slice(&[0; 4]);
        bytes.extend_from_slice(&54_u32.to_le_bytes());
        bytes.extend_from_slice(&40_u32.to_le_bytes());
        bytes.extend_from_slice(&width.to_le_bytes());
        bytes.extend_from_slice(&height.to_le_bytes());
        bytes.extend_from_slice(&1_u16.to_le_bytes());
        bytes.extend_from_slice(&24_u16.to_le_bytes());
        bytes.extend_from_slice(&[0; 24]);
        for _ in 0..width * height {
            bytes.extend_from_slice(&[blue, green, red]);
        }
        std::fs::write(&path, bytes).expect("the picture is written");
        path
    }

    /// The pixel at `(x, y)` of a frame of `width` pixels, as `[r, g, b]`.
    fn pixel(pixels: &[u8], width: u32, x: u32, y: u32) -> [u8; 3] {
        let at = ((y * width + x) * 4) as usize;
        [pixels[at], pixels[at + 1], pixels[at + 2]]
    }

    fn close(found: [u8; 3], wanted: [u8; 3]) -> bool {
        wanted
            .iter()
            .zip(found)
            .all(|(wanted, found)| wanted.abs_diff(found) <= 4)
    }

    /// Draws 30 frames, about half a second: with reduced motion the screen is at rest after the first.
    fn settle(root: &mut EmbedRoot, pixels: &mut Vec<u8>) {
        pixels.resize(root.pixel_buffer_len(), 0);
        for _ in 0..30 {
            root.tick(Instant::now());
            root.render(pixels);
            std::thread::sleep(Duration::from_millis(16));
        }
    }

    /// The gradient behind the screen is the accent darkened (`AuthTheme.qml:40-41`): a lock that was given another accent and
    /// scheme draws the other tint, with no new root. The flat renderer's reduced motion survives the change.
    #[test]
    fn the_lock_screen_takes_a_new_accent_and_scheme_in_the_root_it_has() {
        let size = (320.0_f32, 200.0_f32);
        let start = appearance("blue", Scheme::PreferDark);
        let mut root = EmbedRoot::new(lock_screen, size, 1.0, start.clone());
        let mut pixels = Vec::new();
        let width = root.pixel_size().0;

        let tint_at = |appearance: &Appearance, y: u32| {
            let accent = crate::theme::accent_named(&appearance.accent).expect("a named accent");
            let tokens = Tokens::new(accent, appearance.scheme, true);
            let (top, bottom) = SessionPalette::tint(&tokens);
            let t = y as f32 / size.1;
            let mix =
                |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * t).round() as u8;
            [
                mix(top.r(), bottom.r()),
                mix(top.g(), bottom.g()),
                mix(top.b(), bottom.b()),
            ]
        };

        settle(&mut root, &mut pixels);
        assert!(
            close(pixel(&pixels, width, 4, 4), tint_at(&start, 4)),
            "the blue tint to start with: {:?}",
            pixel(&pixels, width, 4, 4)
        );

        let mut live = appearance("red", Scheme::PreferLight);
        live.reduced_motion = false;
        let mut followed = start.clone();
        assert!(take_followed(&mut followed, &live));
        root.set_appearance(followed.clone());
        settle(&mut root, &mut pixels);
        assert!(
            close(pixel(&pixels, width, 4, 4), tint_at(&followed, 4)),
            "the red tint after the change: {:?}",
            pixel(&pixels, width, 4, 4)
        );
        assert!(
            !close(pixel(&pixels, width, 4, 4), tint_at(&start, 4)),
            "and no longer the blue one"
        );
    }

    /// The lock draws inside the host's window, whose own box is filled black and painted by its layer: a part of the screen
    /// on a negative layer is painted before that fill, which covers it. The wallpaper, the scrim over it and the glass of the
    /// field over its blurred copy must be seen in a root a host makes, not only in a bare one.
    #[test]
    fn the_lock_screen_shows_its_wallpaper_scrim_and_field_glass_in_a_host_root() {
        let size = (640.0_f32, 480.0_f32);
        let picture = solid_picture("bingux-ui-lock-host-root.bmp", [220, 0, 0]);
        let mut root = EmbedRoot::new(
            move || lock_screen_over(Some(picture.clone())),
            size,
            1.0,
            appearance("blue", Scheme::PreferDark),
        );
        let mut pixels = Vec::new();
        let width = root.pixel_size().0;
        pixels.resize(root.pixel_buffer_len(), 0);
        // The picture decodes on a worker: draw frames until it is there, and fail with what was drawn when it is not.
        let end = Instant::now() + PATIENCE;
        loop {
            root.tick(Instant::now());
            root.render(&mut pixels);
            if pixel(&pixels, width, 40, 240)[0] > 100 || Instant::now() > end {
                break;
            }
            std::thread::sleep(Duration::from_millis(16));
        }
        settle(&mut root, &mut pixels);

        let middle = pixel(&pixels, width, 40, 240);
        assert!(
            middle[0] > 180 && middle[1] < 12 && middle[2] < 12,
            "the wallpaper is drawn, hardly darkened by the scrim in the middle: {middle:?}"
        );
        // The field is 200 by 32 above 10 % of the height: x 220 to 420, y 400 to 432; its prompt is at the left, so x 400 is bare.
        let bottom = pixel(&pixels, width, 100, 416);
        assert!(
            bottom[0] < 170 && bottom[1] < 12,
            "the scrim darkens the bottom of the picture: {bottom:?}"
        );
        let glass = pixel(&pixels, width, 400, 416);
        assert!(
            glass[1] > bottom[1] + 20,
            "the field's glass lightens the picture it blurs: {glass:?} against {bottom:?}"
        );
    }
}
