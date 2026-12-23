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
use crate::schema::{self, GIB, MIN_DISK_BYTES, format_bytes};
use crate::state::{AVATARS, InstallerState, KEYMAPS, LOCALES, ProbeState, Storage};
use crate::timezones;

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
    /// Run the same plan again.
    Retry,
    /// Nothing can change the result.
    None,
}

/// The codes the daemon sends before its first destructive write.
pub const BEFORE_COMMIT: [&str; 13] = [
    "bad_request",
    "not_permitted",
    "busy",
    "invalid_plan",
    "unsupported",
    "disk_not_found",
    "disk_is_live_medium",
    "disk_too_small",
    "other_os_present",
    "missing_tool",
    "cancelled",
    "no_install",
    "cancel_refused_after_commit",
];
/// The codes that happen after the commit point, or can happen after it.
pub const AFTER_COMMIT: [&str; 4] = [
    "storage_failed",
    "config_failed",
    "bootloader_failed",
    "payload_failed",
];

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
    SaveLog {
        path: String,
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
    pub confirmed_disk: String,
    pub show_log: bool,
    pub saved_path: String,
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
            confirmed_disk: String::new(),
            show_log: false,
            saved_path: String::new(),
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
        match self.page {
            Page::Network => {
                self.network.begin_scan();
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
            "disk_too_small" | "disk_not_found" | "disk_is_live_medium" | "other_os_present" => {
                ErrorAction::Disk
            }
            "invalid_plan" | "unsupported" => ErrorAction::Settings,
            "missing_tool" => ErrorAction::None,
            _ => ErrorAction::Retry,
        }
    }

    /// What the Error page says about the disk.
    pub fn error_hint(&self) -> &'static str {
        let code = self.install.error_code.as_str();
        if BEFORE_COMMIT.contains(&code) {
            "Nothing on the disk was changed."
        } else if AFTER_COMMIT.contains(&code) {
            "The disk may be partly written. Run the install again to start over."
        } else {
            "If the install reached the partition step, the disk may be partly written. Check the log before you trust the disk."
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
                !self.state.encryption
                    || (self.passphrase_error().is_empty()
                        && self.passphrase_confirm_error().is_empty())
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
            Page::Summary => {
                !self.confirmed_disk.is_empty() && self.confirmed_disk == self.state.disk_path
            }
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
                let lead = if BEFORE_COMMIT.contains(&self.install.error_code.as_str()) {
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
                ErrorAction::Retry => {
                    let mut effects = self.replace(Page::Progress);
                    effects.extend(self.start_install());
                    effects
                }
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
                self.replace(Page::Error)
            }
        }
    }

    /// What `nmcli` printed for the Network page.
    pub fn on_scanned(&mut self, scanned: Scanned) {
        self.network.scanned(scanned);
    }

    pub fn on_joined(&mut self, ok: bool) -> Vec<Effect> {
        self.network.joined(ok);
        self.network.begin_scan();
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
                self.network.begin_scan();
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
                self.confirmed_disk = if on {
                    self.state.disk_path.clone()
                } else {
                    String::new()
                };
            }
            Msg::ToggleLog => self.show_log = !self.show_log,
            Msg::SaveLog => {
                let path = format!("/tmp/bingux-installer-{}.log", schema::now_stamp());
                self.saved_path.clone_from(&path);
                return vec![Effect::SaveLog {
                    path,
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

    /// The zone the time zone page shows as chosen, if it is one of the map's.
    pub fn chosen_zone(&self) -> Option<&'static timezones::Zone> {
        timezones::zones()
            .iter()
            .find(|zone| zone.zone == self.state.timezone)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::probe::Probe;
    use serde_json::json;

    fn probed() -> Wizard {
        let mut wizard = Wizard::new();
        wizard.on_event(Event::Probed(Probe::from_data(&json!({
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
        // Try again runs the same plan on the progress page.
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
        assert_eq!(wizard.chrome().primary, "Try again");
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
        wizard.on_event(Event::Probed(Probe::from_data(&json!({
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
    fn saving_the_log_names_a_file_in_tmp() {
        let mut wizard = probed();
        wizard.install.append("one");
        let effects = wizard.update(Msg::SaveLog);
        let Effect::SaveLog { path, text } = &effects[0] else {
            panic!("a save");
        };
        assert!(path.starts_with("/tmp/bingux-installer-") && path.ends_with(".log"));
        assert_eq!(text, "one\n");
        assert_eq!(&wizard.saved_path, path);
    }
}
