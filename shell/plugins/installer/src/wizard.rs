//! The wizard: which page is on show, the pages' own state, what each message does and what the card says for each page
//! (`InstallerWizard.qml`, `InstallerPage.qml` and every page's logic). It is a plain value: a message goes in and the effects it
//! asks of the world (a request to the daemon, a program to start) come out, so the whole flow is tested without a compositor.

use std::rc::Rc;

use bingux_ui::desktop::KioskChrome;
use serde_json::Value;

use crate::client::Event;
use crate::network::{Network, Scanned};
use crate::partitions;
use crate::probe::{Disk, Partition};
use crate::schema::{self, GIB, MIN_DISK_BYTES, PHASES, format_bytes};
use crate::state::{AVATARS, InstallerState, KEYMAPS, LOCALES, ProbeState, Storage};

/// The pages, in the order the code goes through them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Page {
    Welcome,
    Keyboard,
    Network,
    Timezone,
    Hostname,
    Disk,
    Partitions,
    Storage,
    Account,
    Summary,
    Progress,
    Finished,
    Error,
}

impl Page {
    /// The page's name: the key the page stack moves on.
    pub fn id(self) -> &'static str {
        match self {
            Page::Welcome => "welcome",
            Page::Keyboard => "keyboard",
            Page::Network => "network",
            Page::Timezone => "timezone",
            Page::Hostname => "hostname",
            Page::Disk => "disk",
            Page::Partitions => "partitions",
            Page::Storage => "storage",
            Page::Account => "account",
            Page::Summary => "summary",
            Page::Progress => "progress",
            Page::Finished => "finished",
            Page::Error => "error",
        }
    }
}

/// Where an install is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallState {
    Idle,
    Running,
    Done,
    Failed,
}

/// What the daemon has said of the install (`InstallerState`'s install fields).
#[derive(Clone, Debug, PartialEq)]
pub struct Install {
    pub state: InstallState,
    pub phase: String,
    /// The last phase of [`PHASES`] the daemon named: a phase the list does not know leaves it where it was, so the steps before it
    /// stay done.
    pub step: Option<usize>,
    /// The percent, none while it is not known.
    pub percent: Option<f64>,
    pub message: String,
    /// The log, at most [`LOG_LIMIT`] lines.
    pub log: Rc<Vec<String>>,
    pub result: Option<Value>,
    pub error_code: String,
    pub error_message: String,
}

/// The log keeps this many lines; past it the oldest go in one batch down to [`LOG_KEEP`].
pub const LOG_LIMIT: usize = 2000;
pub const LOG_KEEP: usize = 1500;

impl Install {
    fn new() -> Self {
        Self {
            state: InstallState::Idle,
            phase: String::new(),
            step: None,
            percent: None,
            message: String::new(),
            log: Rc::new(Vec::new()),
            result: None,
            error_code: String::new(),
            error_message: String::new(),
        }
    }

    fn reset(&mut self) {
        *self = Self::new();
    }

    fn append(&mut self, line: impl Into<String>) {
        let log = Rc::make_mut(&mut self.log);
        log.push(line.into());
        if log.len() > LOG_LIMIT {
            let drop = log.len() - LOG_KEEP;
            log.drain(..drop);
        }
    }

    /// The whole log as one text, for saving it.
    pub fn text(&self) -> String {
        self.log.join("\n")
    }
}

/// What the Error page's primary button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorAction {
    /// Back to the disk choice.
    Disk,
    /// Back to the summary.
    Settings,
    /// Back to the summary, where the person says yes again: nothing runs a plan twice on one answer.
    Retry,
    /// Nothing can change the result.
    None,
}

/// What a person said yes to: the plan, and the disk it is for as the probe found it.
#[derive(Clone, Debug, PartialEq)]
pub struct Consent {
    plan: Value,
    disk: Option<DiskFingerprint>,
}

/// What the install depends on in a disk: its identity and what is on it. Usage figures of the file systems are left out, they
/// move while the live system runs.
#[derive(Clone, Debug, PartialEq)]
struct DiskFingerprint {
    path: String,
    size_bytes: Option<u64>,
    table: Option<String>,
    free_bytes: Option<u64>,
    other_os: Vec<String>,
    partitions: Vec<PartitionFingerprint>,
}

/// What the install depends on in one partition of a disk.
#[derive(Clone, Debug, PartialEq)]
struct PartitionFingerprint {
    path: String,
    fstype: Option<String>,
    size_bytes: Option<u64>,
    os: Option<String>,
    mountpoint: Option<String>,
}

impl DiskFingerprint {
    fn of(disk: &Disk) -> Self {
        Self {
            path: disk.path.clone(),
            size_bytes: disk.size_bytes,
            table: disk.partition_table.clone(),
            free_bytes: disk.free_bytes,
            other_os: disk.other_os.clone(),
            partitions: disk
                .partitions
                .iter()
                .map(|part| PartitionFingerprint {
                    path: part.path.clone(),
                    fstype: part.fstype.clone(),
                    size_bytes: part.size_bytes,
                    os: part.os.clone(),
                    mountpoint: part.mountpoint.clone(),
                })
                .collect(),
        }
    }
}

/// The phases a failure may arrive in with nothing written yet: the daemon plans the layout in `preflight`, and its first write
/// follows the `begin_commit` that comes after it (`install.py`).
const UNTOUCHED_PHASES: [&str; 3] = ["", "validate", "preflight"];

/// A program the wizard starts and does not wait for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Program {
    /// `bingux-live-switch live`: the live desktop in place of the installer.
    LiveSwitch,
    /// `systemctl reboot`.
    Reboot,
}

/// What a message asks of the world.
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    Probe,
    Install(Value),
    Cancel,
    Start(Program),
    Scan,
    Join {
        ssid: String,
        password: Option<String>,
    },
    /// Write the log to a file named for the time (the worker names it).
    SaveLog {
        text: String,
    },
}

/// What the card's buttons and the pages' controls tell the wizard.
#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    Back,
    Primary,
    Secondary,
    // Welcome and Keyboard.
    Locale(usize),
    Keymap(&'static str),
    // Network.
    Refresh,
    SelectNetwork(String),
    NetworkPassword(String),
    Join,
    // Time zone and name.
    Zone(String),
    ZoneQuery(String),
    Ntp(bool),
    Hostname(String),
    // Disk.
    ChooseDisk(String),
    ChooseMode(Storage),
    ChoosePartition(String),
    ShrinkBytes(f64),
    OtherOs(bool),
    ProbeAgain,
    // Partitions.
    CycleRole(usize),
    CycleAction(usize),
    CycleDevice(usize),
    CycleFs(usize),
    SetSize(usize, String),
    RemoveRow(usize),
    AddRow(&'static str),
    // Storage.
    Filesystem(&'static str),
    Swap(&'static str),
    SwapGib(u64),
    Encryption(bool),
    Passphrase(String),
    PassphraseConfirm(String),
    // Account.
    FullName(String),
    Username(String),
    Password(String),
    PasswordConfirm(String),
    Avatar(usize),
    AutoLogin(bool),
    RootSet(bool),
    RootPassword(String),
    RootConfirm(String),
    // Summary, progress and error.
    Consent(bool),
    ToggleLog,
    SaveLog,
}

/// The wizard.
#[derive(Clone, Debug, PartialEq)]
pub struct Wizard {
    pub state: InstallerState,
    pub page: Page,
    pub history: Vec<Page>,
    /// The direction of the last change of page.
    pub forward: bool,
    pub install: Install,
    pub network: Network,
    pub zone_query: String,
    pub password_confirm: String,
    pub root_confirm: String,
    pub passphrase_confirm: String,
    /// The plan the person agreed to erase for; consent holds only for the plan it was given to.
    pub confirmed: Option<Consent>,
    pub show_log: bool,
    pub saved_path: String,
    /// Why the log could not be saved; empty when it could, or was not tried.
    pub save_error: String,
    /// Why `bingux-live-switch` or `systemctl reboot` did not run; empty when they did.
    pub start_error: String,
    /// What the daemon said to a Cancel it refused.
    pub cancel_note: String,
}

impl Default for Wizard {
    fn default() -> Self {
        Self::new()
    }
}

impl Wizard {
    pub fn new() -> Self {
        Self {
            state: InstallerState::default(),
            page: Page::Welcome,
            history: Vec::new(),
            forward: true,
            install: Install::new(),
            network: Network::default(),
            zone_query: String::new(),
            password_confirm: String::new(),
            root_confirm: String::new(),
            passphrase_confirm: String::new(),
            confirmed: None,
            show_log: false,
            saved_path: String::new(),
            save_error: String::new(),
            start_error: String::new(),
            cancel_note: String::new(),
        }
    }

    /// The probe at the start (`InstallerShell.qml:15`).
    pub fn start(&mut self) -> Vec<Effect> {
        self.begin_probe();
        vec![Effect::Probe]
    }

    fn begin_probe(&mut self) {
        self.state.probe_state = ProbeState::Loading;
        self.state.probe_error.clear();
    }

    // ---- Pages -------------------------------------------------------------------------------------------------------------

    fn activate(&mut self) -> Vec<Effect> {
        // What a program that did not start said belongs to the page it was started from.
        self.start_error.clear();
        match self.page {
            Page::Network => {
                vec![Effect::Scan]
            }
            Page::Disk => {
                self.begin_probe();
                vec![Effect::Probe]
            }
            Page::Partitions => {
                if self.state.storage == Storage::Manual
                    && self.state.manual_entries.is_empty()
                    && let Some(disk) = self.state.selected_disk().cloned()
                {
                    self.state.manual_entries =
                        partitions::default_entries(self.state.uefi(), &disk);
                }
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    fn go(&mut self, page: Page) -> Vec<Effect> {
        if page == self.page {
            return Vec::new();
        }
        self.forward = true;
        self.history.push(self.page);
        self.page = page;
        self.activate()
    }

    fn replace(&mut self, page: Page) -> Vec<Effect> {
        if page != self.page {
            self.page = page;
            return self.activate();
        }
        Vec::new()
    }

    fn back(&mut self) -> Vec<Effect> {
        if !self.chrome_allows_back() {
            return Vec::new();
        }
        let Some(previous) = self.history.pop() else {
            return Vec::new();
        };
        self.forward = false;
        self.page = previous;
        self.activate()
    }

    fn chrome_allows_back(&self) -> bool {
        !matches!(self.page, Page::Welcome | Page::Progress | Page::Finished)
    }

    // ---- Derived values the pages share -----------------------------------------------------------------------------------

    pub fn disk(&self) -> Option<&Disk> {
        self.state.selected_disk()
    }

    pub fn gpt(&self) -> bool {
        self.disk()
            .is_some_and(|disk| disk.partition_table.as_deref() == Some("gpt"))
    }

    pub fn hostname_error(&self) -> &'static str {
        schema::valid_hostname(&self.state.hostname)
    }

    pub fn name_error(&self) -> &'static str {
        schema::valid_full_name(&self.state.full_name)
    }

    pub fn username_error(&self) -> &'static str {
        if self.state.username.is_empty() {
            ""
        } else {
            schema::valid_username(&self.state.username)
        }
    }

    pub fn password_error(&self) -> String {
        schema::valid_password(&self.state.password)
    }

    pub fn confirm_error(&self) -> &'static str {
        if self.password_confirm != self.state.password {
            "The passwords do not match."
        } else {
            ""
        }
    }

    pub fn root_error(&self) -> String {
        if self.state.root_password_set {
            schema::valid_password(&self.state.root_password)
        } else {
            String::new()
        }
    }

    pub fn root_confirm_error(&self) -> &'static str {
        if self.state.root_password_set && self.root_confirm != self.state.root_password {
            "The passwords do not match."
        } else {
            ""
        }
    }

    pub fn passphrase_error(&self) -> String {
        if self.state.encryption {
            schema::valid_passphrase(&self.state.passphrase)
        } else {
            String::new()
        }
    }

    pub fn passphrase_confirm_error(&self) -> &'static str {
        if self.state.encryption && self.passphrase_confirm != self.state.passphrase {
            "The passphrases do not match."
        } else {
            ""
        }
    }

    /// Why a disk cannot be chosen; none when it can.
    pub fn disk_problem(disk: &Disk) -> &'static str {
        if disk.is_live_medium {
            return "Holds the installer; it cannot be used.";
        }
        if disk.size_bytes.unwrap_or(0) < MIN_DISK_BYTES {
            return "Too small; Bingux needs at least 8 GiB.";
        }
        ""
    }

    /// Why a partition cannot be shrunk to leave 8 GiB free; none when it can.
    pub fn shrink_problem(part: &Partition) -> String {
        if part.shrinkable != Some(true) {
            return "Cannot be shrunk.".to_owned();
        }
        let (Some(size), Some(min)) = (part.size_bytes, part.min_bytes) else {
            return "Size unknown.".to_owned();
        };
        if size < min + MIN_DISK_BYTES {
            return format!(
                "Not enough room to free {}.",
                format_bytes(Some(MIN_DISK_BYTES))
            );
        }
        String::new()
    }

    pub fn free_space_usable(&self) -> bool {
        self.disk()
            .and_then(|disk| disk.free_bytes)
            .is_some_and(|free| free >= MIN_DISK_BYTES)
    }

    /// Why a mode that needs unallocated space cannot be installed yet; none when it can.
    pub fn mode_problem(&self) -> &'static str {
        match self.state.storage {
            Storage::FreeSpace if !self.free_space_usable() => "no unallocated space",
            Storage::Alongside if self.shrink_partition().is_none() => "no partition chosen",
            _ => "",
        }
    }

    pub fn shrink_partition(&self) -> Option<&Partition> {
        let disk = self.disk()?;
        disk.partitions
            .iter()
            .find(|part| part.path == self.state.shrink_partition)
    }

    pub fn free_space_reason(&self) -> &'static str {
        if self.disk().is_none() {
            "Choose a disk first."
        } else if !self.state.offers("storage_modes", "free_space") {
            "Not available on this computer."
        } else if !self.gpt() {
            "Needs a GPT partition table."
        } else if !self.free_space_usable() {
            "Needs 8 GiB or more of unallocated space."
        } else {
            ""
        }
    }

    pub fn alongside_reason(&self) -> &'static str {
        let shrinkable = self.disk().is_some_and(|disk| {
            disk.partitions
                .iter()
                .any(|part| Self::shrink_problem(part).is_empty())
        });
        if self.disk().is_none() {
            "Choose a disk first."
        } else if !self.state.offers("storage_modes", "alongside") {
            "Not available on this computer."
        } else if !self.gpt() {
            "Needs a GPT partition table."
        } else if !shrinkable {
            "No partition can shrink to leave 8 GiB free."
        } else {
            ""
        }
    }

    pub fn manual_reason(&self) -> &'static str {
        if self.disk().is_none() {
            "Choose a disk first."
        } else if !self.state.offers("storage_modes", "manual") {
            "Not available on this computer."
        } else if !self.gpt() {
            "Needs a GPT partition table."
        } else {
            ""
        }
    }

    /// The progress page: the install is running and Cancel still works (before the partition phase).
    pub fn cancellable(&self) -> bool {
        self.install.state == InstallState::Running
            && matches!(self.install.phase.as_str(), "" | "validate" | "preflight")
    }

    pub fn error_action(&self) -> ErrorAction {
        match self.install.error_code.as_str() {
            // Planned before the first write these point at the disk choice. One that arrives later (the shrink itself failed) has
            // left the disk partly written, and the disk page would show a disk that no longer matches the plan: run it again.
            "cannot_shrink" if self.disk_untouched() != Some(true) => ErrorAction::Retry,
            "disk_too_small"
            | "disk_not_found"
            | "disk_is_live_medium"
            | "other_os_present"
            | "no_free_space"
            | "not_gpt"
            | "cannot_shrink" => ErrorAction::Disk,
            "invalid_plan" | "unsupported" => ErrorAction::Settings,
            "missing_tool" => ErrorAction::None,
            _ => ErrorAction::Retry,
        }
    }

    /// Whether the failure arrived before the daemon wrote anything: `Some(true)` for one in the planning phases, `Some(false)` for
    /// one after them, none when the connection was lost or the daemon failed inside itself, where the phase says nothing. A
    /// cancel is only ever accepted before the first write, wherever the phase was left.
    pub fn disk_untouched(&self) -> Option<bool> {
        match self.install.error_code.as_str() {
            "unavailable" | "internal" => None,
            "cancelled" => Some(true),
            _ => Some(UNTOUCHED_PHASES.contains(&self.install.phase.as_str())),
        }
    }

    /// What the Error page says about the disk.
    pub fn error_hint(&self) -> &'static str {
        match self.disk_untouched() {
            Some(true) => "Nothing on the disk was changed.",
            Some(false) => "The disk may be partly written. Run the install again to start over.",
            None => {
                "If the install reached the partition step, the disk may be partly written. Check the log before you trust the disk."
            }
        }
    }

    /// The manual rows that format a partition: the data on them is erased.
    pub fn manual_formats(&self) -> Vec<&schema::ManualEntry> {
        if self.state.storage != Storage::Manual {
            return Vec::new();
        }
        self.state
            .manual_entries
            .iter()
            .filter(|entry| entry.action == "format")
            .collect()
    }

    /// Whether the install destroys data: an erase, or a manual layout that formats a partition.
    pub fn destructive(&self) -> bool {
        self.state.storage == Storage::Erase || !self.manual_formats().is_empty()
    }

    /// A manual layout still fits the choices made after it (encryption turned on at Storage, say); any other mode has no rows.
    pub fn layout_ok(&self) -> bool {
        self.state.storage != Storage::Manual || self.state.manual_problems().is_empty()
    }

    /// What a yes is given for: the plan and what the probe found on its disk.
    fn consent(&self) -> Consent {
        Consent {
            plan: self.state.plan(),
            disk: self.disk().map(DiskFingerprint::of),
        }
    }

    /// The person agreed to erase for exactly the plan that would run now, on the disk as the probe found it then: a re-probe that
    /// finds another system or other partitions asks again.
    pub fn consented(&self) -> bool {
        self.confirmed.as_ref() == Some(&self.consent())
    }

    /// Why Continue is off on the Storage and Summary pages although the layout page let the person pass: the first problem of the
    /// manual layout; empty when there is none.
    pub fn layout_problem(&self) -> String {
        if self.layout_ok() {
            String::new()
        } else {
            self.state
                .manual_problems()
                .into_iter()
                .next()
                .unwrap_or_default()
        }
    }

    fn primary_enabled(&self) -> bool {
        match self.page {
            Page::Hostname => self.hostname_error().is_empty(),
            Page::Disk => self.disk().is_some_and(|disk| {
                Self::disk_problem(disk).is_empty()
                    && self.mode_problem().is_empty()
                    && (self.state.storage != Storage::Erase
                        || disk.other_os.is_empty()
                        || self.state.other_os_allow)
            }),
            Page::Partitions => self.disk().is_some() && self.state.manual_problems().is_empty(),
            Page::Storage => {
                self.layout_ok()
                    && (!self.state.encryption
                        || (self.passphrase_error().is_empty()
                            && self.passphrase_confirm_error().is_empty()))
            }
            Page::Account => {
                !self.state.username.is_empty()
                    && self.username_error().is_empty()
                    && self.name_error().is_empty()
                    && self.password_error().is_empty()
                    && self.confirm_error().is_empty()
                    && self.root_error().is_empty()
                    && self.root_confirm_error().is_empty()
            }
            Page::Summary => self.layout_ok() && self.consented(),
            Page::Error => self.install.state != InstallState::Running,
            _ => true,
        }
    }

    fn primary_visible(&self) -> bool {
        match self.page {
            Page::Progress => false,
            Page::Error => self.error_action() != ErrorAction::None,
            _ => true,
        }
    }

    /// What the card says on the page that is on show.
    pub fn chrome(&self) -> KioskChrome {
        let mut chrome = KioskChrome {
            primary: "Continue".to_owned(),
            primary_enabled: self.primary_enabled(),
            primary_visible: self.primary_visible(),
            back: self.chrome_allows_back() && !self.history.is_empty(),
            ..KioskChrome::default()
        };
        let mut set = |title: &str, lead: &str, full: bool| {
            chrome.title = title.to_owned();
            chrome.lead = lead.to_owned();
            chrome.body_full = full;
        };
        match self.page {
            Page::Welcome => {
                set(
                    "Welcome to Bingux",
                    "Choose a language for the installer and the installed system. The keyboard and time zone follow it.",
                    false,
                );
                chrome.secondary = "Try Bingux".to_owned();
                chrome.secondary_visible = true;
            }
            Page::Keyboard => set(
                "Keyboard",
                "Choose the layout for the installed system. Type in the box to check it.",
                false,
            ),
            Page::Network => set(
                "Network",
                "Joining a network is optional. The installer can continue without one.",
                false,
            ),
            Page::Timezone => set(
                "Time zone",
                "Click the map or search for a city to set the time zone.",
                true,
            ),
            Page::Hostname => set(
                "Computer name",
                "The computer name shows on the network and in the terminal.",
                false,
            ),
            Page::Disk => set(
                "Disk",
                "Choose the disk Bingux goes on, then how to use it.",
                true,
            ),
            Page::Partitions => set(
                "Partitions",
                "Choose what each partition does. Format erases it; keep leaves it alone.",
                true,
            ),
            Page::Storage => set("Storage", "", true),
            Page::Account => set("Your account", "", true),
            Page::Summary => {
                set("Ready to install", "", true);
                chrome.primary = if self.state.storage == Storage::Erase {
                    "Erase and install"
                } else if !self.manual_formats().is_empty() {
                    "Format and install"
                } else {
                    "Install"
                }
                .to_owned();
            }
            Page::Progress => {
                set(
                    "Installing Bingux",
                    "This takes a few minutes. You can leave this screen open.",
                    true,
                );
                chrome.secondary = "Cancel".to_owned();
                chrome.secondary_visible = self.cancellable();
            }
            Page::Finished => {
                set(
                    "Bingux is installed",
                    "Your computer is ready. Restart to start Bingux from the disk.",
                    true,
                );
                chrome.primary = "Restart".to_owned();
                chrome.secondary = "Keep trying Bingux".to_owned();
                chrome.secondary_visible = true;
            }
            Page::Error => {
                let lead = if self.disk_untouched() == Some(true) {
                    "The installation did not start. Read the notice, then keep the log if you need it."
                } else {
                    "The installation stopped. Read the notice, then try again or keep the log."
                };
                set(schema::error_title(&self.install.error_code), lead, true);
                chrome.primary = match self.error_action() {
                    ErrorAction::Disk => "Choose another disk",
                    ErrorAction::Settings => "Review settings",
                    _ => "Try again",
                }
                .to_owned();
            }
        }
        chrome
    }

    // ---- Messages ----------------------------------------------------------------------------------------------------------

    /// What the card's primary button does on the page that is on show.
    fn primary(&mut self) -> Vec<Effect> {
        if !(self.primary_visible() && self.primary_enabled()) {
            return Vec::new();
        }
        match self.page {
            Page::Welcome => self.go(Page::Keyboard),
            Page::Keyboard => self.go(Page::Network),
            Page::Network => self.go(Page::Timezone),
            Page::Timezone => self.go(Page::Hostname),
            Page::Hostname => self.go(Page::Disk),
            Page::Disk => self.go(if self.state.storage == Storage::Manual {
                Page::Partitions
            } else {
                Page::Storage
            }),
            Page::Partitions => self.go(Page::Storage),
            Page::Storage => self.go(Page::Account),
            Page::Account => self.go(Page::Summary),
            Page::Summary => {
                let mut effects = self.start_install();
                effects.extend(self.go(Page::Progress));
                effects
            }
            Page::Progress => Vec::new(),
            Page::Finished => vec![Effect::Start(Program::Reboot)],
            Page::Error => match self.error_action() {
                ErrorAction::Disk => self.go(Page::Disk),
                ErrorAction::Settings => self.go(Page::Summary),
                ErrorAction::Retry => self.go(Page::Summary),
                ErrorAction::None => Vec::new(),
            },
        }
    }

    fn secondary(&mut self) -> Vec<Effect> {
        match self.page {
            Page::Welcome | Page::Finished => vec![Effect::Start(Program::LiveSwitch)],
            Page::Progress if self.cancellable() => vec![Effect::Cancel],
            _ => Vec::new(),
        }
    }

    fn start_install(&mut self) -> Vec<Effect> {
        let plan = self.state.plan();
        self.install.reset();
        self.cancel_note.clear();
        self.install.state = InstallState::Running;
        self.install.append(format!(
            "Installing to {} with {}.",
            self.state.disk_path, self.state.filesystem
        ));
        vec![Effect::Install(plan)]
    }

    /// An event of the daemon.
    pub fn on_event(&mut self, event: Event) -> Vec<Effect> {
        match event {
            Event::Probed(probe) => {
                self.state.take_probe(probe);
                Vec::new()
            }
            Event::ProbeFailed(why) => {
                self.state.probe_error = why;
                self.state.probe_state = ProbeState::Failed;
                Vec::new()
            }
            Event::Progress {
                phase,
                percent,
                message,
            } => {
                if let Some(at) = PHASES.iter().position(|name| *name == phase) {
                    self.install.step = Some(self.install.step.map_or(at, |step| step.max(at)));
                }
                self.install.phase = phase;
                self.install.percent = percent;
                self.install.message = message;
                Vec::new()
            }
            Event::Log(line) => {
                self.install.append(line);
                Vec::new()
            }
            Event::CancelNote(line) => {
                self.cancel_note.clone_from(&line);
                self.install.append(line);
                Vec::new()
            }
            Event::Finished(data) => {
                if self.install.state != InstallState::Running {
                    return Vec::new();
                }
                self.install.result = Some(data);
                self.install.percent = Some(100.0);
                self.install.state = InstallState::Done;
                self.install.append("Installation finished.");
                self.replace(Page::Finished)
            }
            Event::Failed { code, message } => {
                if self.install.state != InstallState::Running {
                    return Vec::new();
                }
                self.install.state = InstallState::Failed;
                self.install.append(format!("Failed ({code}): {message}"));
                self.install.error_code = code;
                self.install.error_message = message;
                self.confirmed = None;
                self.replace(Page::Error)
            }
        }
    }

    /// What `nmcli` printed for the Network page.
    pub fn on_scanned(&mut self, scanned: Scanned) {
        self.network.scanned(scanned);
    }

    /// The log was written to `path`, or `error` says why not.
    pub fn on_saved(&mut self, path: String, error: Option<String>) {
        match error {
            None => {
                self.saved_path = path;
                self.save_error.clear();
            }
            Some(error) => {
                self.saved_path.clear();
                self.save_error = format!("The log could not be saved to {path}: {error}");
            }
        }
    }

    /// `bingux-live-switch` or `systemctl reboot` ended: `error` says why it did not work.
    pub fn on_started(&mut self, program: Program, error: Option<String>) {
        self.start_error = error.map_or_else(String::new, |error| {
            let what = match program {
                Program::LiveSwitch => "The live desktop could not be started",
                Program::Reboot => "The computer could not be restarted",
            };
            format!("{what}: {error}")
        });
    }

    pub fn on_joined(&mut self, ok: bool, error: Option<String>) -> Vec<Effect> {
        self.network.joined(ok, error);
        vec![Effect::Scan]
    }

    /// A message of the tree.
    pub fn update(&mut self, msg: Msg) -> Vec<Effect> {
        match msg {
            Msg::Back => return self.back(),
            Msg::Primary => return self.primary(),
            Msg::Secondary => return self.secondary(),
            Msg::Locale(index) => {
                if let Some(choice) = LOCALES.get(index) {
                    self.state.choose_locale(choice);
                }
            }
            Msg::Keymap(keymap) => {
                if KEYMAPS.iter().any(|(key, _)| *key == keymap) {
                    self.state.keymap = keymap.to_owned();
                }
            }
            Msg::Refresh => {
                return vec![Effect::Scan];
            }
            Msg::SelectNetwork(ssid) => self.network.select(ssid),
            Msg::NetworkPassword(text) => self.network.password = text,
            Msg::Join => {
                if let Some((ssid, password)) = self.network.begin_join() {
                    return vec![Effect::Join { ssid, password }];
                }
            }
            Msg::Zone(zone) => self.state.timezone = zone,
            Msg::ZoneQuery(text) => self.zone_query = text,
            Msg::Ntp(on) => self.state.ntp = on,
            Msg::Hostname(text) => self.state.hostname = text,
            Msg::ChooseDisk(path) => {
                self.state.other_os_allow = false;
                self.state.disk_path = path;
                self.state.storage = Storage::Erase;
                self.state.shrink_partition.clear();
                self.state.manual_entries.clear();
            }
            Msg::ChooseMode(mode) => {
                self.state.storage = mode;
                if mode != Storage::Alongside {
                    self.state.shrink_partition.clear();
                }
            }
            Msg::ChoosePartition(path) => {
                let chosen = self.disk().and_then(|disk| {
                    disk.partitions
                        .iter()
                        .find(|part| part.path == path)
                        .cloned()
                });
                if let Some(part) = chosen {
                    let size = part.size_bytes.unwrap_or(0);
                    let min = part.min_bytes.unwrap_or(0);
                    let top = size.saturating_sub(MIN_DISK_BYTES);
                    let keep = size.saturating_sub(20 * GIB);
                    self.state.storage = Storage::Alongside;
                    self.state.shrink_partition = part.path;
                    self.state.shrink_bytes = min.max(top.min(keep)) as f64;
                }
            }
            Msg::ShrinkBytes(bytes) => self.state.shrink_bytes = bytes.round(),
            Msg::OtherOs(allow) => self.state.other_os_allow = allow,
            Msg::ProbeAgain => {
                self.begin_probe();
                return vec![Effect::Probe];
            }
            Msg::CycleRole(index) => {
                self.edit_rows(|list, uefi, disk| partitions::cycle_role(list, index, uefi, disk))
            }
            Msg::CycleAction(index) => {
                self.edit_rows(|list, _, disk| partitions::cycle_action(list, index, disk))
            }
            Msg::CycleDevice(index) => {
                self.edit_rows(|list, _, disk| partitions::cycle_device(list, index, disk))
            }
            Msg::CycleFs(index) => {
                self.edit_rows(|list, _, disk| partitions::cycle_filesystem(list, index, disk))
            }
            Msg::SetSize(index, text) => {
                self.edit_rows(|list, _, disk| partitions::set_size(list, index, &text, disk))
            }
            Msg::RemoveRow(index) => {
                self.edit_rows(|list, _, disk| partitions::remove_entry(list, index, disk))
            }
            Msg::AddRow(role) => {
                self.edit_rows(|list, _, disk| partitions::add_role(list, role, disk))
            }
            Msg::Filesystem(name) => self.state.filesystem = name.to_owned(),
            Msg::Swap(name) => self.state.set_swap(name),
            Msg::SwapGib(size) => self.state.swap_gib = size,
            Msg::Encryption(on) => self.state.encryption = on,
            Msg::Passphrase(text) => self.state.passphrase = text,
            Msg::PassphraseConfirm(text) => self.passphrase_confirm = text,
            Msg::FullName(text) => {
                if !self.state.username_edited {
                    self.state.username = schema::derive_username(&text);
                }
                self.state.full_name = text;
            }
            Msg::Username(text) => {
                self.state.username = text;
                self.state.username_edited = true;
            }
            Msg::Password(text) => self.state.password = text,
            Msg::PasswordConfirm(text) => self.password_confirm = text,
            Msg::Avatar(index) => {
                if let Some(name) = AVATARS.get(index) {
                    self.state.avatar = (*name).to_owned();
                }
            }
            Msg::AutoLogin(on) => self.state.auto_login = on,
            Msg::RootSet(on) => self.state.root_password_set = on,
            Msg::RootPassword(text) => self.state.root_password = text,
            Msg::RootConfirm(text) => self.root_confirm = text,
            Msg::Consent(on) => {
                self.confirmed = on.then(|| self.consent());
            }
            Msg::ToggleLog => self.show_log = !self.show_log,
            Msg::SaveLog => {
                self.saved_path.clear();
                self.save_error.clear();
                return vec![Effect::SaveLog {
                    text: format!("{}\n", self.install.text()),
                }];
            }
        }
        Vec::new()
    }

    fn edit_rows(
        &mut self,
        change: impl FnOnce(&[schema::ManualEntry], bool, &Disk) -> Vec<schema::ManualEntry>,
    ) {
        let uefi = self.state.uefi();
        if let Some(disk) = self.state.selected_disk().cloned() {
            self.state.manual_entries = change(&self.state.manual_entries, uefi, &disk);
        }
    }

    // ---- The summary -------------------------------------------------------------------------------------------------------

    /// The sentence that says what the storage choice does.
    pub fn storage_text(&self) -> String {
        let Some(disk) = self.disk() else {
            return String::new();
        };
        match self.state.storage {
            Storage::FreeSpace => format!(
                "Install into the unallocated space on {}; existing partitions are kept",
                disk.path
            ),
            Storage::Alongside => {
                let from = self
                    .shrink_partition()
                    .and_then(|part| part.size_bytes)
                    .map_or_else(
                        || "its current size".to_owned(),
                        |size| format_bytes(Some(size)),
                    );
                format!(
                    "Resize {} from {from} to {} and install alongside it; its data is kept",
                    self.state.shrink_partition,
                    format_bytes(Some(self.state.shrink_bytes as u64))
                )
            }
            Storage::Manual => format!("Change the partitions on {} as listed below", disk.path),
            Storage::Erase => {
                let other = if disk.other_os.is_empty() {
                    String::new()
                } else {
                    format!(" (including {})", disk.other_os.join(", "))
                };
                format!("Erase everything on {}{other}", disk.path)
            }
        }
    }

    /// The sentence of the danger notice.
    pub fn destructive_text(&self) -> String {
        if self.state.storage == Storage::Erase {
            return format!(
                "Installing erases {} completely.",
                self.disk().map_or("", |disk| disk.path.as_str())
            );
        }
        let devices: Vec<&str> = self
            .manual_formats()
            .iter()
            .map(|entry| entry.device.as_str())
            .collect();
        format!("Formatting erases the data on {}.", devices.join(", "))
    }

    pub fn swap_text(&self) -> String {
        match self.state.effective_swap() {
            "zram" => "zram (compressed in RAM)".to_owned(),
            "file" => format!(
                "Swap file of {} GiB on the root file system",
                self.state.swap_gib
            ),
            "partition" if self.state.storage == Storage::Manual => {
                "Swap partition (listed below)".to_owned()
            }
            "partition" => format!("Swap partition of {} GiB", self.state.swap_gib),
            _ => "None".to_owned(),
        }
    }

    /// The three cards of the summary: a title and its `(label, value)` rows.
    pub fn summary_groups(&self) -> Vec<(&'static str, Vec<(String, String)>)> {
        let state = &self.state;
        let row = |label: &str, value: String| (label.to_owned(), value);
        let mut storage = Vec::new();
        if let Some(disk) = self.disk() {
            storage.push(row(
                "Disk",
                format!(
                    "{} ({}, {})",
                    disk.path,
                    format_bytes(disk.size_bytes),
                    disk.model
                        .as_deref()
                        .filter(|m| !m.is_empty())
                        .unwrap_or("unknown model")
                ),
            ));
            storage.push(row("Storage", self.storage_text()));
            if state.storage == Storage::Manual {
                for entry in &state.manual_entries {
                    let fs = if partitions::has_fs_choice(entry) {
                        format!(" ({})", entry.fs)
                    } else {
                        String::new()
                    };
                    let name = format!("{}{fs}", schema::role_name(&entry.role));
                    let size = format_bytes(Some(entry.size_bytes()));
                    let text = match entry.action.as_str() {
                        "create" => format!(
                            "Create {name} on {}, {size} from the unallocated space",
                            entry.device
                        ),
                        "format" => {
                            format!("Format {} as {name}; its data is erased", entry.device)
                        }
                        _ => format!("Use {} as {name} without formatting", entry.device),
                    };
                    storage.push(row("Partition", text));
                }
            }
        }
        storage.push(row("File system", state.filesystem.clone()));
        storage.push(row(
            "Encryption",
            if state.encryption { "LUKS2" } else { "Off" }.to_owned(),
        ));
        storage.push(row("Swap", self.swap_text()));
        let system = vec![
            row("Computer name", state.hostname.clone()),
            row("Time zone", state.timezone.replace('_', " ")),
            row(
                "Clock",
                if state.ntp {
                    "Set automatically"
                } else {
                    "Not set automatically"
                }
                .to_owned(),
            ),
            row("Language", state.locale.clone()),
            row("Keyboard", state.keymap.clone()),
        ];
        let who = if state.full_name.is_empty() {
            state.username.clone()
        } else {
            format!("{} ({})", state.full_name, state.username)
        };
        let account = vec![
            row(
                "User",
                format!(
                    "{who}, administrator{}",
                    if state.auto_login {
                        ", logs in automatically"
                    } else {
                        ""
                    }
                ),
            ),
            row(
                "Root account",
                if state.root_password_set {
                    "Password set"
                } else {
                    "Locked"
                }
                .to_owned(),
            ),
        ];
        vec![
            ("Disk and plan", storage),
            ("System", system),
            ("Account", account),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::probe::Probe;
    use serde_json::json;

    fn probed() -> Wizard {
        let mut wizard = Wizard::new();
        wizard.on_event(Event::Probed(Probe::parsed(&json!({
            "firmware": "uefi",
            "disks": [
                {"path": "/dev/vda", "size_bytes": 40 * GIB, "model": "QEMU", "partition_table": "gpt",
                 "free_bytes": 10 * GIB, "partitions": []},
                {"path": "/dev/sda", "size_bytes": 4 * GIB, "partitions": []},
            ],
            "capabilities": {"storage_modes": ["erase", "free_space", "alongside", "manual"]},
        }))));
        wizard
    }

    fn walk_to_summary(wizard: &mut Wizard) {
        wizard.update(Msg::Primary); // keyboard
        wizard.update(Msg::Primary); // network
        wizard.update(Msg::Primary); // timezone
        wizard.update(Msg::Primary); // hostname
        wizard.update(Msg::Primary); // disk
        wizard.update(Msg::ChooseDisk("/dev/vda".to_owned()));
        wizard.update(Msg::Primary); // storage
        wizard.update(Msg::Primary); // account: refused, nothing is entered
        wizard.update(Msg::FullName("Ada Lovelace".to_owned()));
        wizard.update(Msg::Password("correct horse".to_owned()));
        wizard.update(Msg::PasswordConfirm("correct horse".to_owned()));
        wizard.update(Msg::Primary); // summary
    }

    #[test]
    fn the_pages_go_in_the_order_the_code_does() {
        let mut wizard = probed();
        let mut seen = vec![wizard.page];
        for _ in 0..4 {
            wizard.update(Msg::Primary);
            seen.push(wizard.page);
        }
        assert_eq!(
            seen,
            [
                Page::Welcome,
                Page::Keyboard,
                Page::Network,
                Page::Timezone,
                Page::Hostname
            ]
        );
        wizard.update(Msg::Primary);
        assert_eq!(wizard.page, Page::Disk);
    }

    #[test]
    fn back_returns_to_the_page_that_opened_this_one_and_welcome_has_no_back() {
        let mut wizard = probed();
        assert!(!wizard.chrome().back);
        wizard.update(Msg::Primary);
        assert!(wizard.chrome().back);
        wizard.update(Msg::Back);
        assert_eq!(wizard.page, Page::Welcome);
        assert!(!wizard.forward);
        wizard.update(Msg::Back);
        assert_eq!(wizard.page, Page::Welcome);
    }

    #[test]
    fn a_language_moves_the_keyboard_and_the_zone_and_is_kept_when_going_back() {
        let mut wizard = probed();
        wizard.update(Msg::Locale(1));
        wizard.update(Msg::Primary);
        assert_eq!(wizard.state.keymap, "us");
        wizard.update(Msg::Back);
        assert_eq!(wizard.state.locale, "en_US.UTF-8");
    }

    #[test]
    fn the_hostname_page_blocks_continue_on_a_bad_name() {
        let mut wizard = probed();
        for _ in 0..4 {
            wizard.update(Msg::Primary);
        }
        assert_eq!(wizard.page, Page::Hostname);
        wizard.update(Msg::Hostname("-bad_name".to_owned()));
        assert!(!wizard.chrome().primary_enabled);
        assert!(wizard.update(Msg::Primary).is_empty());
        assert_eq!(wizard.page, Page::Hostname);
        wizard.update(Msg::Hostname("ok-name".to_owned()));
        assert!(wizard.chrome().primary_enabled);
    }

    #[test]
    fn the_disk_page_probes_again_and_needs_a_usable_disk() {
        let mut wizard = probed();
        for _ in 0..4 {
            wizard.update(Msg::Primary);
        }
        let effects = wizard.update(Msg::Primary);
        assert_eq!(effects, [Effect::Probe]);
        assert_eq!(wizard.state.probe_state, ProbeState::Loading);
        wizard.update(Msg::ChooseDisk("/dev/sda".to_owned()));
        assert!(
            !wizard.chrome().primary_enabled,
            "a 4 GiB disk is too small"
        );
        wizard.update(Msg::ChooseDisk("/dev/vda".to_owned()));
        assert!(wizard.chrome().primary_enabled);
        wizard.update(Msg::ChooseMode(Storage::FreeSpace));
        assert!(
            wizard.chrome().primary_enabled,
            "10 GiB of free space is enough"
        );
        wizard.update(Msg::ChooseMode(Storage::Alongside));
        assert!(
            !wizard.chrome().primary_enabled,
            "no partition is chosen to shrink"
        );
    }

    #[test]
    fn the_summary_needs_consent_for_this_disk_and_starts_the_install() {
        let mut wizard = probed();
        walk_to_summary(&mut wizard);
        assert_eq!(wizard.page, Page::Summary);
        assert_eq!(wizard.chrome().primary, "Erase and install");
        assert!(!wizard.chrome().primary_enabled);
        assert!(wizard.update(Msg::Primary).is_empty());
        wizard.update(Msg::Consent(true));
        assert!(wizard.chrome().primary_enabled);
        let effects = wizard.update(Msg::Primary);
        assert!(matches!(&effects[0], Effect::Install(plan) if plan["disk"] == "/dev/vda"));
        assert_eq!(wizard.page, Page::Progress);
        assert_eq!(wizard.install.state, InstallState::Running);
        assert_eq!(wizard.install.log[0], "Installing to /dev/vda with ext4.");
        assert!(wizard.cancellable());
        assert_eq!(wizard.update(Msg::Secondary), [Effect::Cancel]);
        wizard.on_event(Event::Progress {
            phase: "partition".to_owned(),
            percent: None,
            message: "erasing".to_owned(),
        });
        assert!(
            !wizard.cancellable(),
            "cancel is refused after the commit point"
        );
        assert!(!wizard.chrome().secondary_visible);
    }

    #[test]
    fn a_result_goes_to_finished_and_an_error_to_the_error_page_with_back_to_the_summary() {
        let mut wizard = probed();
        walk_to_summary(&mut wizard);
        wizard.update(Msg::Consent(true));
        wizard.update(Msg::Primary);
        wizard.on_event(Event::Progress {
            phase: "partition".to_owned(),
            percent: None,
            message: "erasing".to_owned(),
        });
        wizard.on_event(Event::Failed {
            code: "storage_failed".to_owned(),
            message: "nope".to_owned(),
        });
        assert_eq!(wizard.page, Page::Error);
        assert_eq!(wizard.chrome().title, "Preparing the disk failed");
        assert_eq!(
            wizard.error_hint(),
            "The disk may be partly written. Run the install again to start over."
        );
        assert!(wizard.chrome().back);
        assert_eq!(wizard.chrome().primary, "Try again");
        // Try again goes back to the summary and asks again: the answer to the first run is spent.
        let effects = wizard.update(Msg::Primary);
        assert!(effects.is_empty(), "nothing runs without a new yes");
        assert_eq!(wizard.page, Page::Summary);
        assert!(!wizard.chrome().primary_enabled);
        assert!(wizard.update(Msg::Primary).is_empty());
        wizard.update(Msg::Consent(true));
        let effects = wizard.update(Msg::Primary);
        assert!(matches!(effects.last(), Some(Effect::Install(_))));
        assert_eq!(wizard.page, Page::Progress);
        assert_eq!(wizard.install.log.len(), 1, "the log starts over");
        wizard.on_event(Event::Finished(
            json!({"disk": "/dev/vda", "filesystem": "ext4", "firmware": "uefi"}),
        ));
        assert_eq!(wizard.page, Page::Finished);
        assert_eq!(wizard.install.percent, Some(100.0));
        assert!(!wizard.chrome().back);
        assert_eq!(
            wizard.update(Msg::Primary),
            [Effect::Start(Program::Reboot)]
        );
        assert_eq!(
            wizard.update(Msg::Secondary),
            [Effect::Start(Program::LiveSwitch)]
        );
    }

    #[test]
    fn an_error_that_the_plan_caused_leads_back_to_the_choice() {
        let mut wizard = probed();
        wizard.install.state = InstallState::Running;
        wizard.on_event(Event::Failed {
            code: "disk_too_small".to_owned(),
            message: String::new(),
        });
        assert_eq!(wizard.chrome().primary, "Choose another disk");
        assert_eq!(wizard.error_hint(), "Nothing on the disk was changed.");
        wizard.install.state = InstallState::Running;
        wizard.on_event(Event::Failed {
            code: "missing_tool".to_owned(),
            message: String::new(),
        });
        assert!(!wizard.chrome().primary_visible);
        assert_eq!(wizard.error_action(), ErrorAction::None);
        wizard.install.state = InstallState::Running;
        wizard.on_event(Event::Failed {
            code: "no_free_space".to_owned(),
            message: String::new(),
        });
        assert_eq!(wizard.chrome().title, "Installation failed");
        assert_eq!(wizard.chrome().primary, "Choose another disk");
        assert_eq!(wizard.error_hint(), "Nothing on the disk was changed.");
    }

    fn fail(wizard: &mut Wizard, phase: &str, code: &str) {
        wizard.install.state = InstallState::Running;
        wizard.install.phase = phase.to_owned();
        wizard.on_event(Event::Failed {
            code: code.to_owned(),
            message: String::new(),
        });
    }

    #[test]
    fn the_disk_state_comes_from_the_phase_the_failure_arrived_in() {
        let mut wizard = probed();
        for code in [
            "no_free_space",
            "not_gpt",
            "cannot_shrink",
            "payload_failed",
            "storage_failed",
        ] {
            fail(&mut wizard, "preflight", code);
            assert_eq!(
                wizard.error_hint(),
                "Nothing on the disk was changed.",
                "{code} in preflight"
            );
            assert!(
                wizard
                    .chrome()
                    .lead
                    .starts_with("The installation did not start"),
                "{code}"
            );
        }
        for phase in ["partition", "copy", "bootloader", "shrink"] {
            fail(&mut wizard, phase, "payload_failed");
            assert!(wizard.error_hint().contains("partly written"), "{phase}");
            assert!(
                wizard.chrome().lead.starts_with("The installation stopped"),
                "{phase}"
            );
        }
        // A lost connection says nothing of the disk: the daemon goes on without the plugin.
        fail(&mut wizard, "preflight", "unavailable");
        assert!(
            wizard
                .error_hint()
                .starts_with("If the install reached the partition step")
        );
        for (code, action) in [
            ("no_free_space", ErrorAction::Disk),
            ("cannot_shrink", ErrorAction::Disk),
            ("not_gpt", ErrorAction::Disk),
        ] {
            fail(&mut wizard, "preflight", code);
            assert_eq!(wizard.error_action(), action, "{code}");
        }
    }

    #[test]
    fn a_shrink_that_fails_after_the_first_write_is_run_again_and_not_a_disk_choice() {
        let mut wizard = probed();
        fail(&mut wizard, "shrink", "cannot_shrink");
        assert_eq!(wizard.error_action(), ErrorAction::Retry);
        assert!(wizard.error_hint().contains("partly written"));
        assert_eq!(wizard.chrome().primary, "Try again");
    }

    #[test]
    fn a_cancel_that_lands_at_the_commit_point_left_the_disk_alone() {
        let mut wizard = probed();
        fail(&mut wizard, "commit", "cancelled");
        assert_eq!(wizard.error_hint(), "Nothing on the disk was changed.");
    }

    #[test]
    fn a_probe_that_finds_other_partitions_asks_for_consent_again() {
        let mut wizard = probed();
        walk_to_summary(&mut wizard);
        wizard.update(Msg::Consent(true));
        assert!(wizard.consented());
        // The same disk found again: the yes stands.
        wizard.on_event(Event::Probed(Probe::parsed(&json!({
            "firmware": "uefi",
            "disks": [
                {"path": "/dev/vda", "size_bytes": 40 * GIB, "model": "QEMU", "partition_table": "gpt",
                 "free_bytes": 10 * GIB, "partitions": []},
                {"path": "/dev/sda", "size_bytes": 4 * GIB, "partitions": []},
            ],
            "capabilities": {"storage_modes": ["erase", "free_space", "alongside", "manual"]},
        }))));
        assert!(wizard.consented(), "nothing changed on the disk");
        // A system appears on it: the plan is the same and the yes is not.
        wizard.on_event(Event::Probed(Probe::parsed(&json!({
            "firmware": "uefi",
            "disks": [
                {"path": "/dev/vda", "size_bytes": 40 * GIB, "model": "QEMU", "partition_table": "gpt",
                 "free_bytes": 10 * GIB, "other_os": ["Windows 11"],
                 "partitions": [{"path": "/dev/vda1", "fstype": "ntfs", "size_bytes": 30 * GIB, "os": "Windows 11"}]},
                {"path": "/dev/sda", "size_bytes": 4 * GIB, "partitions": []},
            ],
            "capabilities": {"storage_modes": ["erase", "free_space", "alongside", "manual"]},
        }))));
        assert!(!wizard.consented(), "the disk holds something it did not");
        assert!(!wizard.chrome().primary_enabled);
    }

    #[test]
    fn consent_belongs_to_the_plan_it_was_given_for() {
        let mut wizard = probed();
        walk_to_summary(&mut wizard);
        wizard.update(Msg::Consent(true));
        assert!(wizard.chrome().primary_enabled);
        // Back to the disk page, another mode, and forward again: the yes was for the erase.
        wizard.update(Msg::Back);
        wizard.update(Msg::Back);
        wizard.update(Msg::Back);
        assert_eq!(wizard.page, Page::Disk);
        wizard.update(Msg::ChooseMode(Storage::FreeSpace));
        wizard.update(Msg::Primary);
        wizard.update(Msg::Primary);
        wizard.update(Msg::Primary);
        assert_eq!(wizard.page, Page::Summary);
        assert!(
            !wizard.consented(),
            "another storage choice is another plan"
        );
        assert!(!wizard.chrome().primary_enabled);
    }

    #[test]
    fn the_other_system_may_be_erased_only_on_the_disk_it_was_allowed_for() {
        let mut wizard = probed();
        wizard.update(Msg::ChooseDisk("/dev/vda".to_owned()));
        wizard.update(Msg::OtherOs(true));
        wizard.update(Msg::ChooseDisk("/dev/sda".to_owned()));
        assert!(!wizard.state.other_os_allow);
    }

    #[test]
    fn turning_encryption_on_after_a_bios_layout_without_boot_blocks_storage_and_summary() {
        let mut wizard = Wizard::new();
        wizard.on_event(Event::Probed(Probe::parsed(&json!({
            "firmware": "bios",
            "disks": [{"path": "/dev/vda", "size_bytes": 40 * GIB, "partition_table": "gpt", "free_bytes": 40 * GIB, "partitions": []}],
            "capabilities": {"storage_modes": ["erase", "manual"]},
        }))));
        wizard.update(Msg::ChooseDisk("/dev/vda".to_owned()));
        wizard.update(Msg::ChooseMode(Storage::Manual));
        wizard.page = Page::Disk;
        wizard.update(Msg::Primary);
        assert_eq!(wizard.page, Page::Partitions);
        assert!(
            wizard.chrome().primary_enabled,
            "the default BIOS layout is fine unencrypted"
        );
        wizard.update(Msg::Primary);
        assert_eq!(wizard.page, Page::Storage);
        wizard.update(Msg::Encryption(true));
        wizard.update(Msg::Passphrase("long passphrase".to_owned()));
        wizard.update(Msg::PassphraseConfirm("long passphrase".to_owned()));
        assert!(!wizard.layout_ok());
        assert!(!wizard.chrome().primary_enabled);
        assert_eq!(
            wizard.layout_problem(),
            "BIOS with encryption needs a /boot partition."
        );
        wizard.page = Page::Summary;
        wizard.update(Msg::Consent(true));
        assert!(!wizard.chrome().primary_enabled);
    }

    #[test]
    fn the_step_list_keeps_earlier_steps_done_when_a_phase_is_unknown() {
        let mut wizard = probed();
        let progress = |phase: &str| Event::Progress {
            phase: phase.to_owned(),
            percent: None,
            message: String::new(),
        };
        wizard.on_event(progress("shrink"));
        assert_eq!(wizard.install.step, Some(2));
        wizard.on_event(progress("something-new"));
        assert_eq!(
            wizard.install.step,
            Some(2),
            "an unknown phase leaves the step where it was"
        );
        wizard.on_event(progress("preflight"));
        assert_eq!(wizard.install.step, Some(2), "a step never goes back");
        wizard.on_event(progress("copy"));
        assert_eq!(wizard.install.step, Some(5));
    }

    #[test]
    fn a_refused_cancel_is_kept_for_the_progress_page() {
        let mut wizard = probed();
        wizard.start_install();
        wizard.on_event(Event::CancelNote("Cancel: too late".to_owned()));
        assert_eq!(wizard.cancel_note, "Cancel: too late");
        wizard.start_install();
        assert!(wizard.cancel_note.is_empty());
    }

    #[test]
    fn the_results_of_the_programs_are_said() {
        let mut wizard = probed();
        wizard.on_saved("/tmp/a.log".to_owned(), None);
        assert_eq!(wizard.saved_path, "/tmp/a.log");
        wizard.on_saved(
            "/tmp/b.log".to_owned(),
            Some("Permission denied".to_owned()),
        );
        assert!(wizard.saved_path.is_empty());
        assert_eq!(
            wizard.save_error,
            "The log could not be saved to /tmp/b.log: Permission denied"
        );
        wizard.on_started(Program::Reboot, Some("systemctl exit status: 1".to_owned()));
        assert_eq!(
            wizard.start_error,
            "The computer could not be restarted: systemctl exit status: 1"
        );
        wizard.on_started(Program::Reboot, None);
        assert!(wizard.start_error.is_empty());
    }

    #[test]
    fn a_program_that_did_not_start_is_not_remembered_on_the_next_page() {
        let mut wizard = probed();
        wizard.on_started(
            Program::LiveSwitch,
            Some("bingux-live-switch exit status: 1".to_owned()),
        );
        assert!(!wizard.start_error.is_empty());
        wizard.update(Msg::Primary);
        assert_ne!(wizard.page, Page::Welcome);
        assert!(wizard.start_error.is_empty());
    }

    #[test]
    fn the_log_keeps_the_newest_1500_lines_once_it_passes_2000() {
        let mut install = Install::new();
        for n in 0..2001 {
            install.append(format!("line {n}"));
        }
        assert_eq!(install.log.len(), LOG_KEEP);
        assert_eq!(install.log.last().map(String::as_str), Some("line 2000"));
    }

    #[test]
    fn a_username_follows_the_name_until_it_is_typed() {
        let mut wizard = probed();
        wizard.update(Msg::FullName("Ada Lovelace".to_owned()));
        assert_eq!(wizard.state.username, "ada");
        wizard.update(Msg::Username("countess".to_owned()));
        wizard.update(Msg::FullName("Augusta Ada".to_owned()));
        assert_eq!(wizard.state.username, "countess");
    }

    #[test]
    fn choosing_a_partition_to_shrink_starts_at_20_gib_left_or_the_most_it_can_give() {
        let mut wizard = Wizard::new();
        wizard.on_event(Event::Probed(Probe::parsed(&json!({
            "firmware": "uefi",
            "disks": [{"path": "/dev/vda", "size_bytes": 200 * GIB, "partition_table": "gpt", "partitions": [
                {"path": "/dev/vda1", "fstype": "ntfs", "size_bytes": 100 * GIB, "shrinkable": true, "min_bytes": 30 * GIB}
            ]}],
            "capabilities": {"storage_modes": ["erase", "alongside"]},
        }))));
        wizard.update(Msg::ChooseDisk("/dev/vda".to_owned()));
        wizard.update(Msg::ChoosePartition("/dev/vda1".to_owned()));
        assert_eq!(wizard.state.storage, Storage::Alongside);
        // max(min 30, min(top 92, 100 - 20 = 80)) = 80
        assert_eq!(wizard.state.shrink_bytes, (80 * GIB) as f64);
        assert_eq!(
            Wizard::shrink_problem(&wizard.disk().unwrap().partitions[0]),
            ""
        );
    }

    #[test]
    fn the_disk_page_says_why_a_mode_is_off() {
        let mut wizard = probed();
        assert_eq!(wizard.free_space_reason(), "Choose a disk first.");
        wizard.update(Msg::ChooseDisk("/dev/vda".to_owned()));
        assert_eq!(wizard.free_space_reason(), "");
        assert_eq!(
            wizard.alongside_reason(),
            "No partition can shrink to leave 8 GiB free."
        );
        assert_eq!(wizard.manual_reason(), "");
    }

    #[test]
    fn the_manual_page_starts_its_list_when_it_opens() {
        let mut wizard = probed();
        for _ in 0..4 {
            wizard.update(Msg::Primary);
        }
        wizard.update(Msg::Primary);
        wizard.update(Msg::ChooseDisk("/dev/vda".to_owned()));
        wizard.update(Msg::ChooseMode(Storage::Manual));
        wizard.update(Msg::Primary);
        assert_eq!(wizard.page, Page::Partitions);
        assert_eq!(wizard.state.manual_entries.len(), 2);
        assert!(wizard.chrome().primary_enabled);
        wizard.update(Msg::RemoveRow(1));
        assert!(!wizard.chrome().primary_enabled);
        assert_eq!(
            wizard.state.manual_problems(),
            ["Exactly one root partition is required."]
        );
    }

    #[test]
    fn saving_the_log_asks_for_a_write_and_claims_nothing_until_it_is_done() {
        let mut wizard = probed();
        wizard.install.append("one");
        let effects = wizard.update(Msg::SaveLog);
        assert_eq!(
            effects,
            [Effect::SaveLog {
                text: "one\n".to_owned()
            }]
        );
        assert!(wizard.saved_path.is_empty());
    }
}
