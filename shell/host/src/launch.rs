//! Starting an application the way the dock does: through the launch helper.
//!
//! The helper (`launch-application.py`, or the program `BINGUX_APP_LAUNCHER_HELPER` names) starts the application a desktop file
//! describes, hands it an activation token, and prints `BINGUX_LAUNCH_ERROR {json}` when it cannot. A plugin that starts an
//! application (the dock, the desktop's launchers) builds the command with [`launch_command`] and reads what came back with
//! [`failure_of`], so the two never differ in what they run or in what they report.

/// The text a launch helper prints before it exits non-zero.
const ERROR_PREFIX: &str = "BINGUX_LAUNCH_ERROR ";

/// What went wrong in a launch, from what the helper printed: its own message, else the end of its diagnostics.
pub fn failure_of(code: Option<i32>, stdout: &str, stderr: &str) -> Option<String> {
    for line in stdout.lines() {
        if let Some(json) = line.strip_prefix(ERROR_PREFIX)
            && let Ok(value) = serde_json::from_str::<serde_json::Value>(json)
            && let Some(message) = value.get("message").and_then(serde_json::Value::as_str)
        {
            return Some(message.to_owned());
        }
    }
    if code == Some(0) {
        return None;
    }
    let tail: String = {
        let chars: Vec<char> = stderr.trim().chars().collect();
        chars[chars.len().saturating_sub(2000)..].iter().collect()
    };
    Some(if tail.is_empty() {
        "The application launch service failed.".to_owned()
    } else {
        tail
    })
}

/// The command that starts an application: the helper of `BINGUX_APP_LAUNCHER_HELPER`, else `launch-application.py` from
/// `BINGUX_HELPER_DIR` run with `BINGUX_PYTHON`. `target` is a desktop file id (`org.example.App.desktop`), or the absolute path
/// of a desktop file that is not installed (a launcher on the desktop).
pub fn launch_command(
    env: &dyn Fn(&str) -> Option<String>,
    options: &[&str],
    target: &str,
) -> Vec<String> {
    let mut command: Vec<String> =
        match env("BINGUX_APP_LAUNCHER_HELPER").filter(|helper| !helper.is_empty()) {
            Some(helper) => vec![helper],
            None => {
                let python = env("BINGUX_PYTHON")
                    .filter(|python| !python.is_empty())
                    .unwrap_or_else(|| "python3".to_owned());
                let directory = env("BINGUX_HELPER_DIR")
                    .filter(|directory| !directory.is_empty())
                    .or_else(crate::install::helper_dir)
                    .unwrap_or_default();
                vec![python, format!("{directory}/launch-application.py")]
            }
        };
    command.extend(options.iter().map(|option| (*option).to_owned()));
    command.push("--".to_owned());
    command.push(target.to_owned());
    command
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_helper_names_its_own_error_and_a_silent_failure_gets_the_end_of_its_diagnostics() {
        let json =
            r#"BINGUX_LAUNCH_ERROR {"name":"X","message":"Application launch was rejected"}"#;
        assert_eq!(
            failure_of(Some(1), json, "noise").as_deref(),
            Some("Application launch was rejected")
        );
        assert_eq!(
            failure_of(Some(1), "", "  broke  ").as_deref(),
            Some("broke")
        );
        assert_eq!(
            failure_of(Some(1), "", "").as_deref(),
            Some("The application launch service failed.")
        );
        assert_eq!(failure_of(Some(0), "fine", ""), None);
    }

    #[test]
    fn the_command_is_the_helper_or_python_with_the_script() {
        let none = |_: &str| None;
        assert_eq!(
            launch_command(&none, &["--dock-feedback"], "a.desktop"),
            [
                "python3",
                "/launch-application.py",
                "--dock-feedback",
                "--",
                "a.desktop"
            ]
        );
        let env = |name: &str| match name {
            "BINGUX_APP_LAUNCHER_HELPER" => Some("/bin/launch".to_owned()),
            _ => None,
        };
        assert_eq!(
            launch_command(&env, &["--new-window"], "b.desktop"),
            ["/bin/launch", "--new-window", "--", "b.desktop"]
        );
    }
}
