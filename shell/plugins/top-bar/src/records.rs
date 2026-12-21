//! What the process table shows and how it orders it (`ProcessTable.qml`): the rows of the Processes and Services pages, the
//! search, the sort, the groups of the State column, and the colour of a state.

use std::cmp::Ordering;

/// What the table is a table of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Processes,
    Services,
}

/// One row: a process or a unit.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Record {
    /// What identifies the row through a reload: the unit, or `pid:start time`.
    pub key: String,
    pub pid: u32,
    pub name: String,
    pub executable: String,
    pub description: String,
    /// `None` when the reading has no processor figure.
    pub cpu: Option<f64>,
    pub memory: f64,
    /// A process state letter, or a unit's sub-state.
    pub state: String,
    pub start_time: u64,
    /// The command line as it reads in a shell; empty when the process's could not be read.
    pub command_line: String,
    /// The application the process belongs to: its icon name and its name. Empty when it belongs to none.
    pub icon: String,
    pub app_name: String,
}

/// The heading keys of each mode, in order.
pub fn columns(mode: Mode) -> &'static [&'static str] {
    match mode {
        Mode::Processes => &["Name", "CPU", "Memory", "PID", "State"],
        Mode::Services => &["Name", "State"],
    }
}

/// The row's height (`ProcessTable.qml`: `rowHeight`).
pub fn row_height(mode: Mode) -> f32 {
    match mode {
        Mode::Processes => 34.0,
        Mode::Services => 50.0,
    }
}

/// How a state reads (`stateName`).
pub fn state_name(state: &str) -> String {
    match state {
        "R" => "Running".to_owned(),
        "S" => "Sleeping".to_owned(),
        "D" => "Waiting".to_owned(),
        "T" | "t" => "Stopped".to_owned(),
        "Z" => "Zombie".to_owned(),
        "I" => "Idle".to_owned(),
        "" => "Unknown".to_owned(),
        other => other.to_owned(),
    }
}

/// How a state is coloured (`stateColor`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Success,
    Danger,
    Warning,
    Muted,
}

pub fn tone_of(state: &str) -> Tone {
    match state {
        "R" | "running" | "active" | "listening" => Tone::Success,
        "Z" | "failed" => Tone::Danger,
        "D" | "T" | "t" | "activating" | "deactivating" | "start" | "start-pre" | "start-post"
        | "stop" | "stop-sigterm" | "stop-sigkill" | "auto-restart" | "reload" => Tone::Warning,
        _ => Tone::Muted,
    }
}

/// The table's sort.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sort {
    pub key: String,
    pub descending: bool,
    /// The state group the State sort lists first.
    pub first_state: String,
}

impl Sort {
    pub fn new(key: &str, descending: bool) -> Self {
        Self {
            key: key.to_owned(),
            descending,
            first_state: String::new(),
        }
    }

    /// A heading was pressed (`selectSort`).
    pub fn pressed(&self, key: &str, groups: &[String]) -> Self {
        if key == "State" {
            let current = if self.key == "State" {
                groups.iter().position(|group| *group == self.first_state)
            } else {
                None
            };
            let next = match current {
                Some(at) => (at + 1) % groups.len().max(1),
                None => 0,
            };
            Self {
                key: key.to_owned(),
                descending: false,
                first_state: groups.get(next).cloned().unwrap_or_default(),
            }
        } else {
            Self {
                key: key.to_owned(),
                descending: if self.key == key {
                    !self.descending
                } else {
                    matches!(key, "CPU" | "Memory")
                },
                first_state: self.first_state.clone(),
            }
        }
    }

    /// What a heading says (`headerLabel`).
    pub fn label(&self, key: &str, groups: &[String]) -> String {
        if self.key != key {
            return key.to_owned();
        }
        if key == "State" {
            let first = if groups.contains(&self.first_state) {
                self.first_state.as_str()
            } else {
                groups.first().map_or("", String::as_str)
            };
            format!("{key} \u{b7} {first}")
        } else if self.descending {
            format!("{key} \u{2193}")
        } else {
            format!("{key} \u{2191}")
        }
    }
}

/// Whether a row matches what was typed (`filteredRecords`).
pub fn matches(record: &Record, search: &str, mode: Mode) -> bool {
    let needle = search.to_lowercase();
    needle.is_empty()
        || [
            record.name.as_str(),
            record.executable.as_str(),
            record.description.as_str(),
            &if mode == Mode::Processes {
                record.pid.to_string()
            } else {
                String::new()
            },
        ]
        .iter()
        .any(|value| value.to_lowercase().contains(&needle))
}

/// The distinct state names of `records`, in order (`stateGroups`).
pub fn state_groups(records: &[&Record]) -> Vec<String> {
    let mut groups: Vec<String> = records
        .iter()
        .map(|record| state_name(&record.state))
        .collect();
    groups.sort_by(|a, b| text_order(a, b));
    groups.dedup();
    groups
}

/// How a person orders words: case ignored, then case.
fn text_order(a: &str, b: &str) -> Ordering {
    a.to_lowercase()
        .cmp(&b.to_lowercase())
        .then_with(|| a.cmp(b))
}

/// The rows that match, in the order `sort` asks for (`sortedRecords`).
pub fn arrange<'a>(
    records: &'a [Record],
    search: &str,
    sort: &Sort,
    mode: Mode,
) -> Vec<&'a Record> {
    let mut rows: Vec<&Record> = records
        .iter()
        .filter(|record| matches(record, search, mode))
        .collect();
    let groups = state_groups(&rows);
    rows.sort_by(|a, b| {
        if sort.key == "State" {
            let start = groups
                .iter()
                .position(|g| *g == sort.first_state)
                .unwrap_or(0);
            let rank = |record: &Record| {
                let at = groups
                    .iter()
                    .position(|group| *group == state_name(&record.state))
                    .unwrap_or(0);
                (at + groups.len() - start) % groups.len().max(1)
            };
            return rank(a)
                .cmp(&rank(b))
                .then_with(|| text_order(&a.name, &b.name))
                .then_with(|| a.key.cmp(&b.key));
        }
        let delta = match sort.key.as_str() {
            "CPU" => a.cpu.unwrap_or(-1.0).total_cmp(&b.cpu.unwrap_or(-1.0)),
            "Memory" => a.memory.total_cmp(&b.memory),
            "PID" => a.pid.cmp(&b.pid),
            _ => text_order(&a.name, &b.name),
        };
        (if sort.descending {
            delta.reverse()
        } else {
            delta
        })
        .then(a.pid.cmp(&b.pid))
    });
    rows
}

/// While the pointer is over the table or rows are selected, rows keep their places: `held` lists the keys in the order shown,
/// rows that are gone drop out and new rows go last (`refresh` with `holdOrder`).
pub fn hold<'a>(sorted: Vec<&'a Record>, held: &[String]) -> Vec<&'a Record> {
    let mut left: Vec<Option<&Record>> = sorted.into_iter().map(Some).collect();
    let mut out = Vec::with_capacity(left.len());
    for key in held {
        if let Some(slot) = left
            .iter_mut()
            .find(|slot| slot.is_some_and(|record| record.key == *key))
        {
            out.extend(slot.take());
        }
    }
    out.extend(left.into_iter().flatten());
    out
}

/// An argument as a shell would be given it: bare when it is made of safe characters, else in single quotes.
fn shell_word(argument: &str) -> String {
    let safe = !argument.is_empty()
        && argument
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_@%+=:,./-".contains(c));
    if safe {
        argument.to_owned()
    } else {
        format!("'{}'", argument.replace('\'', "'\"'\"'"))
    }
}

/// A command line for reading, one word per argument (`ProcessTable.qml`: `commandLine`).
pub fn command_line(argv: &[String]) -> String {
    argv.iter()
        .map(|argument| shell_word(argument))
        .collect::<Vec<_>>()
        .join(" ")
}

/// What a row's tooltip says: a process is its name, its application, its command line and its pid; a unit is its name and
/// what it describes (`ProcessTable.qml`: `ShellTooltip.text`).
pub fn tooltip_text(record: &Record, mode: Mode) -> String {
    match mode {
        Mode::Services => format!("{}\n{}", record.name, record.description),
        Mode::Processes => {
            let application = if record.app_name.is_empty() {
                String::new()
            } else {
                format!(" \u{b7} {}", record.app_name)
            };
            let command = if record.command_line.is_empty() {
                "Command line unavailable"
            } else {
                record.command_line.as_str()
            };
            format!(
                "{}{application}\n{command}\nPID {}",
                record.name, record.pid
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn process(pid: u32, name: &str, cpu: Option<f64>, memory: f64, state: &str) -> Record {
        Record {
            key: format!("{pid}:0"),
            pid,
            name: name.into(),
            cpu,
            memory,
            state: state.into(),
            ..Record::default()
        }
    }

    fn names<'a>(rows: &[&'a Record]) -> Vec<&'a str> {
        rows.iter().map(|record| record.name.as_str()).collect()
    }

    #[test]
    fn processes_sort_by_processor_with_the_busiest_first_and_unknown_figures_last() {
        let records = [
            process(1, "a", Some(1.0), 1.0, "S"),
            process(2, "b", None, 1.0, "S"),
            process(3, "c", Some(9.0), 1.0, "S"),
        ];
        let rows = arrange(&records, "", &Sort::new("CPU", true), Mode::Processes);
        assert_eq!(names(&rows), ["c", "a", "b"]);
    }

    #[test]
    fn a_heading_pressed_twice_turns_the_order_and_memory_and_cpu_start_descending() {
        let sort = Sort::new("CPU", true);
        assert!(!sort.pressed("CPU", &[]).descending);
        assert!(sort.pressed("Memory", &[]).descending);
        assert!(!sort.pressed("Name", &[]).descending);
        assert_eq!(sort.label("CPU", &[]), "CPU \u{2193}");
        assert_eq!(Sort::new("Name", false).label("Name", &[]), "Name \u{2191}");
        assert_eq!(sort.label("PID", &[]), "PID");
    }

    #[test]
    fn the_state_heading_cycles_the_group_that_comes_first() {
        let records = [
            process(1, "a", None, 0.0, "S"),
            process(2, "b", None, 0.0, "R"),
            process(3, "c", None, 0.0, "S"),
        ];
        let rows: Vec<&Record> = records.iter().collect();
        let groups = state_groups(&rows);
        assert_eq!(groups, ["Running", "Sleeping"]);
        let first = Sort::new("CPU", true).pressed("State", &groups);
        assert_eq!(first.first_state, "Running");
        assert_eq!(
            names(&arrange(&records, "", &first, Mode::Processes)),
            ["b", "a", "c"]
        );
        let second = first.pressed("State", &groups);
        assert_eq!(second.first_state, "Sleeping");
        assert_eq!(
            names(&arrange(&records, "", &second, Mode::Processes)),
            ["a", "c", "b"]
        );
        assert_eq!(second.label("State", &groups), "State \u{b7} Sleeping");
    }

    #[test]
    fn search_reads_the_name_the_executable_the_description_and_the_pid_of_a_process() {
        let mut one = process(4242, "firefox", None, 0.0, "S");
        one.executable = "/usr/lib/firefox/firefox".into();
        one.description = "Web browser".into();
        for found in ["FIRE", "usr/lib", "browser", "424"] {
            assert!(matches(&one, found, Mode::Processes), "{found}");
        }
        assert!(
            !matches(&one, "424", Mode::Services),
            "a unit has no pid to search"
        );
        assert!(!matches(&one, "chrome", Mode::Processes));
    }

    #[test]
    fn rows_keep_their_places_while_held_and_new_rows_go_last() {
        let records = [
            process(1, "a", None, 0.0, "S"),
            process(2, "b", None, 0.0, "S"),
            process(3, "c", None, 0.0, "S"),
        ];
        let sorted: Vec<&Record> = vec![&records[2], &records[0], &records[1]];
        let held = vec!["2:0".to_owned(), "9:0".to_owned(), "1:0".to_owned()];
        assert_eq!(names(&hold(sorted, &held)), ["b", "a", "c"]);
    }

    #[test]
    fn states_have_the_colours_of_the_qml() {
        assert_eq!(tone_of("R"), Tone::Success);
        assert_eq!(tone_of("failed"), Tone::Danger);
        assert_eq!(tone_of("auto-restart"), Tone::Warning);
        assert_eq!(tone_of("dead"), Tone::Muted);
        assert_eq!(state_name(""), "Unknown");
        assert_eq!(state_name("dead"), "dead");
    }

    #[test]
    fn a_command_line_quotes_only_the_arguments_that_need_it() {
        let argv: Vec<String> = ["/bin/tool", "--flag=a,b", "two words", "it's", ""]
            .iter()
            .map(|word| (*word).to_owned())
            .collect();
        assert_eq!(
            command_line(&argv),
            "/bin/tool --flag=a,b 'two words' 'it'\"'\"'s' ''"
        );
    }

    #[test]
    fn a_row_tooltip_names_the_application_the_command_and_the_pid() {
        let mut one = process(7, "viewer", None, 0.0, "S");
        assert_eq!(
            tooltip_text(&one, Mode::Processes),
            "viewer\nCommand line unavailable\nPID 7"
        );
        one.app_name = "Image Viewer".into();
        one.command_line = "viewer a.png".into();
        assert_eq!(
            tooltip_text(&one, Mode::Processes),
            "viewer \u{b7} Image Viewer\nviewer a.png\nPID 7"
        );
        one.description = "Shows images".into();
        assert_eq!(tooltip_text(&one, Mode::Services), "viewer\nShows images");
    }
}
