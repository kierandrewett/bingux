//! `bingux-test-output add WIDTH HEIGHT SCALE_PERCENT` and `bingux-test-output remove NUMBER`: the session tests' way to plug a
//! second output into a headless Gnoblin, which `gnoblinctl` has no verb for. The output's number and connector are printed.
//!
//! The socket is `$GNOBLIN_IPC_SOCKET`, else `$XDG_RUNTIME_DIR/gnoblin/ipc.sock`.

use std::path::PathBuf;
use std::process::ExitCode;

use gnoblin_client::Client;
use gnoblin_client::unix::UnixTransport;
use gnoblin_proto::Version;

fn socket() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("GNOBLIN_IPC_SOCKET").filter(|path| !path.is_empty()) {
        return Some(PathBuf::from(path));
    }
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")?;
    Some(PathBuf::from(runtime).join("gnoblin/ipc.sock"))
}

fn number(text: Option<&String>, what: &str) -> Result<u32, String> {
    text.ok_or_else(|| format!("missing {what}"))?
        .parse()
        .map_err(|_| format!("{what} is not a number"))
}

fn run(arguments: &[String]) -> Result<String, String> {
    let socket = socket().ok_or("no GNOBLIN_IPC_SOCKET and no XDG_RUNTIME_DIR")?;
    let transport = UnixTransport::connect(&socket)
        .map_err(|error| format!("{}: {error}", socket.display()))?;
    let mut client =
        Client::connect(transport, Version::new(0, 2, 0)).map_err(|error| error.to_string())?;
    match arguments.first().map(String::as_str) {
        Some("add") => {
            let width = number(arguments.get(1), "WIDTH")?;
            let height = number(arguments.get(2), "HEIGHT")?;
            let percent = number(arguments.get(3), "SCALE_PERCENT")?;
            let row = client
                .output_add(width, height, percent)
                .map_err(|error| error.to_string())?;
            Ok(format!("{} {}", row.number, row.connector))
        }
        Some("remove") => {
            let which = u64::from(number(arguments.get(1), "NUMBER")?);
            client
                .output_remove(which)
                .map_err(|error| error.to_string())?;
            Ok(String::new())
        }
        _ => Err(
            "usage: bingux-test-output add WIDTH HEIGHT SCALE_PERCENT | remove NUMBER".to_owned(),
        ),
    }
}

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    match run(&arguments) {
        Ok(line) => {
            if !line.is_empty() {
                println!("{line}");
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("bingux-test-output: {error}");
            ExitCode::FAILURE
        }
    }
}
