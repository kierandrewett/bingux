//! Every value the wizard collects, and the plan they make (`InstallerState.qml`). Pages write here, so Back keeps what was chosen;
//! the probe's capabilities decide which choices are offered.

use serde_json::{Value, json};

use crate::probe::{Capabilities, Disk, Probe};
use crate::schema::{self, GIB, ManualEntry};

/// A language: choosing it moves the keyboard and the time zone with it.
pub struct LocaleChoice {
    pub locale: &'static str,
    pub name: &'static str,
    pub keymap: &'static str,
    pub timezone: &'static str,
}

pub const LOCALES: [LocaleChoice; 8] = [
    LocaleChoice {
        locale: "en_GB.UTF-8",
        name: "English (United Kingdom)",
        keymap: "uk",
        timezone: "Europe/London",
    },
    LocaleChoice {
        locale: "en_US.UTF-8",
        name: "English (United States)",
        keymap: "us",
        timezone: "America/New_York",
    },
    LocaleChoice {
        locale: "de_DE.UTF-8",
        name: "Deutsch (Deutschland)",
        keymap: "de",
        timezone: "Europe/Berlin",
    },
    LocaleChoice {
        locale: "fr_FR.UTF-8",
        name: "Francais (France)",
        keymap: "fr",
        timezone: "Europe/Paris",
    },
    LocaleChoice {
        locale: "es_ES.UTF-8",
        name: "Espanol (Espana)",
        keymap: "es",
        timezone: "Europe/Madrid",
    },
    LocaleChoice {
        locale: "it_IT.UTF-8",
        name: "Italiano (Italia)",
        keymap: "it",
        timezone: "Europe/Rome",
    },
    LocaleChoice {
        locale: "nl_NL.UTF-8",
        name: "Nederlands (Nederland)",
        keymap: "nl",
        timezone: "Europe/Amsterdam",
    },
    LocaleChoice {
        locale: "pt_BR.UTF-8",
        name: "Portugues (Brasil)",
        keymap: "br-abnt2",
        timezone: "America/Sao_Paulo",
    },
];

/// A keyboard layout of the Keyboard page: the console keymap and its name.
pub const KEYMAPS: [(&str, &str); 8] = [
    ("uk", "British"),
    ("us", "U.S."),
    ("de", "German"),
    ("fr", "French"),
    ("es", "Spanish"),
    ("it", "Italian"),
    ("nl", "Dutch"),
    ("br-abnt2", "Portuguese (Brazil, ABNT2)"),
];

/// The pictures of the Account page, shown on that screen only.
pub const AVATARS: [&str; 6] = [
    "avatar-1", "avatar-2", "avatar-3", "avatar-4", "avatar-5", "avatar-6",
];

/// Where the probe is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProbeState {
    Idle,
    Loading,
    Ready,
    Failed,
}

/// How the disk is used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Storage {
    Erase,
    FreeSpace,
    Alongside,
    Manual,
}

impl Storage {
    pub fn name(self) -> &'static str {
        match self {
            Storage::Erase => "erase",
            Storage::FreeSpace => "free_space",
            Storage::Alongside => "alongside",
            Storage::Manual => "manual",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct InstallerState {
    pub locale: String,
    pub keymap: String,
    pub timezone: String,
    pub ntp: bool,

    pub hostname: String,
    pub full_name: String,
    pub username: String,
    pub username_edited: bool,
    pub password: String,
    pub avatar: String,
    pub auto_login: bool,
    pub root_password_set: bool,
    pub root_password: String,

    pub disk_path: String,
    pub storage: Storage,
    pub shrink_partition: String,
    pub shrink_bytes: f64,
    pub manual_entries: Vec<ManualEntry>,
    pub filesystem: String,
    pub swap: String,
    pub swap_gib: u64,
    pub encryption: bool,
    pub passphrase: String,
    pub other_os_allow: bool,

    pub probe_state: ProbeState,
    pub probe_error: String,
    pub probe: Probe,
}

impl Default for InstallerState {
    fn default() -> Self {
        Self {
            locale: "en_GB.UTF-8".to_owned(),
            keymap: "uk".to_owned(),
            timezone: "Europe/London".to_owned(),
            ntp: true,
            hostname: "bingux".to_owned(),
            full_name: String::new(),
            username: String::new(),
            username_edited: false,
            password: String::new(),
            avatar: "avatar-1".to_owned(),
            auto_login: false,
            root_password_set: false,
            root_password: String::new(),
            disk_path: String::new(),
            storage: Storage::Erase,
            shrink_partition: String::new(),
            shrink_bytes: 0.0,
            manual_entries: Vec::new(),
            filesystem: "ext4".to_owned(),
            swap: "none".to_owned(),
            swap_gib: 4,
            encryption: false,
            passphrase: String::new(),
            other_os_allow: false,
            probe_state: ProbeState::Idle,
            probe_error: String::new(),
            probe: Probe::default(),
        }
    }
}

impl InstallerState {
    pub fn capabilities(&self) -> &Capabilities {
        &self.probe.capabilities
    }

    /// True when the probe lists the choice; the pages offer only those.
    pub fn offers(&self, kind: &str, value: &str) -> bool {
        self.probe.capabilities.offers(kind, value)
    }

    pub fn selected_disk(&self) -> Option<&Disk> {
        self.probe
            .disks
            .iter()
            .find(|disk| disk.path == self.disk_path)
    }

    pub fn uefi(&self) -> bool {
        self.probe.firmware == "uefi"
    }

    /// Whether the probe's firmware is known and encryption is offered for it.
    pub fn encryption_offered(&self) -> bool {
        match self.probe.firmware.as_str() {
            "uefi" => self.probe.capabilities.encryption_uefi,
            "bios" => self.probe.capabilities.encryption_bios,
            _ => false,
        }
    }

    pub fn manual_has_role(&self, role: &str) -> bool {
        self.manual_entries.iter().any(|entry| entry.role == role)
    }

    /// Swap follows the manual list in manual mode: a swap row means a partition; without one a partition choice falls back to none.
    pub fn effective_swap(&self) -> &str {
        if self.storage != Storage::Manual {
            return &self.swap;
        }
        if self.manual_has_role("swap") {
            return "partition";
        }
        if self.swap == "partition" {
            "none"
        } else {
            &self.swap
        }
    }

    /// The swap choice of the Storage page. Leaving a partition swap in manual mode drops the swap row, so the list and the choice
    /// agree.
    pub fn set_swap(&mut self, value: &str) {
        self.swap = value.to_owned();
        if self.storage == Storage::Manual && value != "partition" {
            self.manual_entries.retain(|entry| entry.role != "swap");
        }
    }

    /// Problems with the manual list; none when it can be installed.
    pub fn manual_problems(&self) -> Vec<String> {
        schema::manual_problems(
            &self.manual_entries,
            self.selected_disk(),
            self.uefi(),
            self.encryption,
        )
    }

    /// Takes a probe's answer, and drops any choice made earlier that this build no longer offers.
    pub fn take_probe(&mut self, probe: Probe) {
        self.probe = probe;
        if !self.offers("storage_modes", self.storage.name()) {
            self.storage = Storage::Erase;
        }
        if !self.offers("filesystems", &self.filesystem) {
            self.filesystem = "ext4".to_owned();
        }
        if !self.offers("swap", &self.swap) {
            self.swap = "none".to_owned();
        }
        if !self.encryption_offered() {
            self.encryption = false;
        }
        self.probe_state = ProbeState::Ready;
        if !self.disk_path.is_empty() && self.selected_disk().is_none() {
            self.disk_path.clear();
        }
    }

    /// Applies a language choice, moving the keymap and the time zone with it.
    pub fn choose_locale(&mut self, choice: &LocaleChoice) {
        self.locale = choice.locale.to_owned();
        self.keymap = choice.keymap.to_owned();
        self.timezone = choice.timezone.to_owned();
    }

    fn storage_object(&self) -> Value {
        match self.storage {
            Storage::Alongside => json!({
                "mode": "alongside",
                "shrink": {"partition": self.shrink_partition, "size_bytes": self.shrink_bytes.round() as u64},
            }),
            Storage::Manual => {
                let partitions: Vec<Value> = self
                    .manual_entries
                    .iter()
                    .map(|entry| {
                        let mut part = json!({"device": entry.device, "action": entry.action, "role": entry.role});
                        if entry.action == "create" {
                            part["size_bytes"] = json!(entry.size_bytes());
                        }
                        if entry.role == "home" && entry.action != "reuse" {
                            part["fs"] = json!(entry.fs);
                        }
                        part
                    })
                    .collect();
                json!({"mode": "manual", "partitions": partitions})
            }
            other => json!({"mode": other.name()}),
        }
    }

    /// The plan schema v2 document. Fields the chosen storage mode does not allow are left out.
    pub fn plan(&self) -> Value {
        let erase = self.storage == Storage::Erase;
        let confirmed = erase || self.storage == Storage::Manual;
        let swap = self.effective_swap().to_owned();
        let mut plan = json!({
            "version": 2,
            "disk": self.disk_path,
            "firmware": "auto",
            "storage": self.storage_object(),
            "filesystem": self.filesystem,
            "encryption": if self.encryption {
                json!({"enabled": true, "passphrase": self.passphrase})
            } else {
                json!({"enabled": false})
            },
            "swap": swap,
            "hostname": self.hostname,
            "timezone": self.timezone,
            "locale": self.locale,
            "keymap": self.keymap,
            "ntp": self.ntp,
            "root_password": if self.root_password_set { json!(self.root_password) } else { Value::Null },
            "autologin": if self.auto_login { json!(self.username) } else { Value::Null },
            "users": [{"name": self.username, "password": self.password, "admin": true, "full_name": self.full_name}],
        });
        if confirmed {
            plan["confirm_erase"] = json!(self.disk_path);
        }
        if erase {
            plan["other_os"] = json!(if self.other_os_allow {
                "allow"
            } else {
                "refuse"
            });
        }
        // A manual swap partition is the swap row; its size is that row's.
        if swap == "file" || (swap == "partition" && self.storage != Storage::Manual) {
            plan["swap_bytes"] = json!(self.swap_gib * GIB);
        }
        plan
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn probed(capabilities: Value) -> InstallerState {
        let mut state = InstallerState::default();
        state.take_probe(Probe::from_data(&json!({
            "firmware": "uefi",
            "disks": [{"path": "/dev/vda", "size_bytes": 20 * GIB, "partitions": []}],
            "capabilities": capabilities,
        })));
        state
    }

    #[test]
    fn the_defaults_are_the_qml_s() {
        let state = InstallerState::default();
        assert_eq!(state.locale, "en_GB.UTF-8");
        assert_eq!(state.keymap, "uk");
        assert_eq!(state.timezone, "Europe/London");
        assert!(state.ntp);
        assert_eq!(state.hostname, "bingux");
        assert_eq!(state.filesystem, "ext4");
        assert_eq!(state.swap, "none");
        assert_eq!(state.swap_gib, 4);
        assert_eq!(state.storage, Storage::Erase);
        assert_eq!(state.avatar, "avatar-1");
    }

    #[test]
    fn a_language_moves_the_keymap_and_the_zone() {
        let mut state = InstallerState::default();
        state.choose_locale(&LOCALES[1]);
        assert_eq!(
            (state.keymap.as_str(), state.timezone.as_str()),
            ("us", "America/New_York")
        );
    }

    #[test]
    fn an_erase_plan_confirms_the_disk_and_names_the_other_system_rule() {
        let mut state = probed(json!({"storage_modes": ["erase"]}));
        state.disk_path = "/dev/vda".to_owned();
        state.full_name = "Ada Lovelace".to_owned();
        state.username = "ada".to_owned();
        state.password = "hunter2hunter2".to_owned();
        let plan = state.plan();
        assert_eq!(plan["version"], 2);
        assert_eq!(plan["confirm_erase"], "/dev/vda");
        assert_eq!(plan["other_os"], "refuse");
        assert_eq!(plan["storage"], json!({"mode": "erase"}));
        assert_eq!(plan["encryption"], json!({"enabled": false}));
        assert_eq!(plan["root_password"], Value::Null);
        assert_eq!(plan["autologin"], Value::Null);
        assert_eq!(plan["users"][0]["full_name"], "Ada Lovelace");
        assert!(plan.get("swap_bytes").is_none());
        state.other_os_allow = true;
        state.auto_login = true;
        state.root_password_set = true;
        state.root_password = "rootrootroot".to_owned();
        state.swap = "file".to_owned();
        state.swap_gib = 8;
        state.encryption = true;
        state.passphrase = "correct horse".to_owned();
        let plan = state.plan();
        assert_eq!(plan["other_os"], "allow");
        assert_eq!(plan["autologin"], "ada");
        assert_eq!(plan["root_password"], "rootrootroot");
        assert_eq!(plan["swap_bytes"], 8 * GIB);
        assert_eq!(plan["encryption"]["passphrase"], "correct horse");
    }

    #[test]
    fn free_space_and_alongside_plans_leave_out_the_erase_fields() {
        let mut state = probed(json!({"storage_modes": ["erase", "free_space", "alongside"]}));
        state.disk_path = "/dev/vda".to_owned();
        state.storage = Storage::FreeSpace;
        let plan = state.plan();
        assert!(plan.get("confirm_erase").is_none() && plan.get("other_os").is_none());
        state.storage = Storage::Alongside;
        state.shrink_partition = "/dev/vda2".to_owned();
        state.shrink_bytes = (30 * GIB) as f64;
        let plan = state.plan();
        assert_eq!(
            plan["storage"],
            json!({"mode": "alongside", "shrink": {"partition": "/dev/vda2", "size_bytes": 30 * GIB}})
        );
    }

    #[test]
    fn a_manual_plan_lists_its_rows_and_a_swap_row_is_the_swap_choice() {
        let mut state = probed(json!({"storage_modes": ["erase", "manual"]}));
        state.disk_path = "/dev/vda".to_owned();
        state.storage = Storage::Manual;
        state.manual_entries = vec![
            ManualEntry {
                role: "esp".to_owned(),
                action: "create".to_owned(),
                device: "/dev/vda1".to_owned(),
                size_text: "0.5".to_owned(),
                typed: false,
                fs: "ext4".to_owned(),
            },
            ManualEntry {
                role: "swap".to_owned(),
                action: "create".to_owned(),
                device: "/dev/vda2".to_owned(),
                size_text: "4".to_owned(),
                typed: false,
                fs: "ext4".to_owned(),
            },
        ];
        let plan = state.plan();
        assert_eq!(plan["swap"], "partition");
        assert!(
            plan.get("swap_bytes").is_none(),
            "the swap row carries the size"
        );
        assert_eq!(plan["confirm_erase"], "/dev/vda");
        assert_eq!(plan["storage"]["partitions"][0]["size_bytes"], GIB / 2);
        state.set_swap("zram");
        assert!(
            !state.manual_has_role("swap"),
            "leaving partition swap drops the row"
        );
    }

    #[test]
    fn a_new_probe_drops_what_it_no_longer_offers() {
        let mut state = InstallerState {
            storage: Storage::Manual,
            filesystem: "btrfs".to_owned(),
            swap: "zram".to_owned(),
            encryption: true,
            disk_path: "/dev/gone".to_owned(),
            ..InstallerState::default()
        };
        state.take_probe(Probe::from_data(&json!({
            "firmware": "bios",
            "capabilities": {"storage_modes": ["erase"], "filesystems": ["ext4"], "swap": ["none"],
                "encryption": {"uefi": true, "bios": false}}
        })));
        assert_eq!(state.storage, Storage::Erase);
        assert_eq!(state.filesystem, "ext4");
        assert_eq!(state.swap, "none");
        assert!(!state.encryption);
        assert!(
            state.disk_path.is_empty(),
            "a disk that is gone is forgotten"
        );
    }
}
