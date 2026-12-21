//! The readiness report against a socket that plays the bridge: what it is told, in what order, and after a connection is lost.

use std::io::{BufRead, BufReader};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::time::Duration;

use bingux_shell_host::ready::Ready;

fn socket(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("bingux-ready-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("ready.sock")
}

fn accept(listener: &UnixListener) -> BufReader<UnixStream> {
    let (stream, _) = listener.accept().unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    BufReader::new(stream)
}

/// The next `count` lines.
fn lines(reader: &mut BufReader<UnixStream>, count: usize) -> Vec<String> {
    (0..count)
        .map(|_| {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            line.trim_end().to_owned()
        })
        .collect()
}

#[test]
fn a_plugin_launches_declares_its_surface_and_is_ready_once_the_surface_is_mapped() {
    let path = socket("order");
    let listener = UnixListener::bind(&path).unwrap();
    let ready = Ready::connect(&path, "41", "wallpaper").unwrap();
    let mut bridge = accept(&listener);

    ready.launched(&["wallpaper"]);
    ready.surface("Meta-0", "wallpaper", false);
    assert_eq!(
        lines(&mut bridge, 2),
        [
            r#"{"generation":"41","component":"wallpaper","event":"launched","required":["wallpaper"]}"#,
            r#"{"generation":"41","component":"wallpaper","event":"surface","output":"Meta-0","role":"wallpaper","mapped":false}"#,
        ]
    );
    ready.surface("Meta-0", "wallpaper", true);
    let told = lines(&mut bridge, 2);
    assert!(told[0].ends_with(r#""mapped":true}"#), "{told:?}");
    assert_eq!(
        told[1],
        r#"{"generation":"41","component":"wallpaper","event":"ready"}"#
    );

    // A second output makes it not ready until it is mapped; the first stays as it was.
    ready.surface("Meta-1", "wallpaper", false);
    let told = lines(&mut bridge, 1);
    assert!(told[0].contains(r#""output":"Meta-1""#) && told[0].ends_with(r#""mapped":false}"#));
    ready.surface("Meta-1", "wallpaper", true);
    let told = lines(&mut bridge, 2);
    assert!(told[0].contains(r#""output":"Meta-1""#) && told[0].ends_with(r#""mapped":true}"#));
    assert!(told[1].contains(r#""event":"ready""#));

    // An output that goes is withdrawn.
    ready.withdraw("Meta-1", "wallpaper");
    let told = lines(&mut bridge, 1);
    assert!(told[0].contains(r#""output":"Meta-1""#) && told[0].ends_with(r#""mapped":false}"#));
}

#[test]
fn a_new_connection_is_told_the_whole_state_again() {
    let path = socket("again");
    let listener = UnixListener::bind(&path).unwrap();
    let ready = Ready::connect(&path, "9", "wallpaper").unwrap();
    let mut bridge = accept(&listener);
    ready.launched(&["wallpaper"]);
    ready.surface("Meta-0", "wallpaper", true);
    assert_eq!(
        lines(&mut bridge, 3).len(),
        3,
        "launched, the surface, ready"
    );

    // The bridge restarts: the old connection ends, and the next one hears everything.
    drop(bridge);
    let mut bridge = accept(&listener);
    let told = lines(&mut bridge, 3);
    assert!(told[0].contains(r#""event":"launched""#), "{told:?}");
    assert!(told[1].contains(r#""event":"surface""#) && told[1].ends_with(r#""mapped":true}"#));
    assert!(told[2].contains(r#""event":"ready""#));
}

#[test]
fn a_bridge_that_is_not_there_yet_is_found_later() {
    let path = socket("late");
    let ready = Ready::connect(&path, "5", "wallpaper").unwrap();
    ready.launched(&["wallpaper"]);
    ready.surface("Meta-0", "wallpaper", true);
    std::thread::sleep(Duration::from_millis(300));
    let listener = UnixListener::bind(&path).unwrap();
    let mut bridge = accept(&listener);
    let told = lines(&mut bridge, 3);
    assert!(told[0].contains(r#""event":"launched""#), "{told:?}");
    assert!(told[2].contains(r#""event":"ready""#));
}

#[test]
fn only_a_hosted_session_with_a_decimal_generation_reports() {
    let runtime = socket("env");
    let runtime = runtime.parent().unwrap();
    std::fs::create_dir_all(runtime.join("bsm")).unwrap();
    let listener = UnixListener::bind(runtime.join("bsm/ready.sock")).unwrap();
    // Standalone, or with a generation the bridge would ignore: nothing is reported.
    assert!(Ready::hosted(None, Some("4"), Some(runtime), "wallpaper").is_none());
    assert!(Ready::hosted(Some(""), Some("4"), Some(runtime), "wallpaper").is_none());
    assert!(Ready::hosted(Some("s1"), None, Some(runtime), "wallpaper").is_none());
    assert!(Ready::hosted(Some("s1"), Some("4x"), Some(runtime), "wallpaper").is_none());
    assert!(
        Ready::hosted(
            Some("s1"),
            Some("123456789012345678901"),
            Some(runtime),
            "wallpaper"
        )
        .is_none()
    );
    // Hosted: it reaches `bsm/ready.sock` under the runtime directory.
    let ready = Ready::hosted(Some("s1"), Some("4"), Some(runtime), "wallpaper").unwrap();
    let mut bridge = accept(&listener);
    ready.launched(&["wallpaper"]);
    assert!(lines(&mut bridge, 1)[0].contains(r#""generation":"4""#));
}
