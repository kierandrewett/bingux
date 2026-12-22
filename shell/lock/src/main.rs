//! `bingux-lock`: takes the session lock and shows the lock screen until the account's password is accepted.
//!
//! The compositor keeps the session locked and blank if this program ends any other way.

use bingux_lock::app::{Lock, Settings};
use bingux_ui::embed::Appearance;
use bingux_ui::session_lock::{LookSource, run_following};

/// `BINGUX_SOFTWARE_RENDERING=1` draws the flat look with no motion, as the shell does on a renderer without effects.
fn software_rendering() -> bool {
    std::env::var("BINGUX_SOFTWARE_RENDERING").is_ok_and(|value| value == "1")
}

/// The directory of PAM services a test build reads instead of the system's.
#[cfg(feature = "test-pam-dir")]
fn pam_dir() -> Option<std::path::PathBuf> {
    std::env::var_os("BINGUX_LOCK_TEST_PAM_DIR").map(std::path::PathBuf::from)
}

#[cfg(not(feature = "test-pam-dir"))]
fn pam_dir() -> Option<std::path::PathBuf> {
    None
}

/// Where a test build writes the frames it attaches: the compositor refuses every capture while the session is locked, so the
/// program itself is the only place the lock screen's pixels can be read from.
#[cfg(feature = "test-pam-dir")]
fn frame_dir() -> Option<std::path::PathBuf> {
    std::env::var_os("BINGUX_LOCK_TEST_FRAME_DIR").map(std::path::PathBuf::from)
}

#[cfg(not(feature = "test-pam-dir"))]
fn frame_dir() -> Option<std::path::PathBuf> {
    None
}

fn main() {
    let flat = software_rendering();
    let mut appearance = Appearance::default();
    appearance.reduced_motion |= flat;
    let lock = Lock::new(Settings {
        flat,
        pam_dir: pam_dir(),
    });
    // The scheme and the accent are the desktop's, now and while the screen is up (`Theme.qml` kept reading them in the QML
    // lock); the flat renderer's reduced motion stays.
    if let Err(error) = run_following(lock, appearance, LookSource::session(), frame_dir()) {
        eprintln!("bingux-lock: {error}");
        std::process::exit(1);
    }
}
