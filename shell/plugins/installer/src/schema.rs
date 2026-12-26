//! The client-side mirror of the plan schema v2 rules (`InstallerSchema.js`, `distro/installer/README.md`). The daemon has no
//! validate request, so the wizard checks every field before it offers Continue; the daemon stays the authority and checks again
//! when the install starts.

use crate::probe::{Disk, Partition};

pub const MIN_PASSWORD: usize = 8;
pub const MIN_PASSPHRASE: usize = 8;
pub const GIB: u64 = 1024 * 1024 * 1024;
const MIB: u64 = 1024 * 1024;
/// The smallest disk Bingux installs on, and the room an install alongside leaves free.
pub const MIN_DISK_BYTES: u64 = 8 * GIB;

fn is_control(c: char) -> bool {
    c <= '\u{1f}' || c == '\u{7f}'
}

pub fn valid_hostname(value: &str) -> &'static str {
    let length = value.chars().count();
    if !(1..=63).contains(&length) {
        return "Use 1 to 63 characters.";
    }
    let alnum = |c: char| c.is_ascii_alphanumeric();
    let first = value.chars().next().is_some_and(alnum);
    let last = value.chars().last().is_some_and(alnum);
    if !(first && last && value.chars().all(|c| alnum(c) || c == '-')) {
        return "Use letters, digits and hyphens; start and end with a letter or digit.";
    }
    ""
}

pub fn valid_username(value: &str) -> &'static str {
    let mut chars = value.chars();
    let start = chars
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c == '_');
    let rest = chars.clone().count() <= 31
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-');
    if !(start && rest) {
        return "Start with a lowercase letter; use lowercase letters, digits, _ and -; up to 32 characters.";
    }
    if value == "root" {
        return "root is reserved.";
    }
    ""
}

pub fn valid_full_name(value: &str) -> &'static str {
    if value.encode_utf16().count() > 128 {
        return "At most 128 characters.";
    }
    if value.chars().any(|c| is_control(c) || c == ':' || c == ',') {
        return "Control characters, ':' and ',' are not allowed.";
    }
    ""
}

pub fn valid_password(value: &str) -> String {
    if value.chars().count() < MIN_PASSWORD {
        return format!("At least {MIN_PASSWORD} characters.");
    }
    if value.chars().any(is_control) {
        return "Control characters are not allowed.".to_owned();
    }
    String::new()
}

pub fn valid_passphrase(value: &str) -> String {
    if value.chars().count() < MIN_PASSPHRASE {
        return format!("At least {MIN_PASSPHRASE} characters.");
    }
    String::new()
}

/// A password's strength: 0 to 4 from its length and the classes of character in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Strength {
    pub score: usize,
    pub label: &'static str,
}

pub fn password_strength(value: &str) -> Strength {
    let length = value.chars().count();
    if length == 0 {
        return Strength {
            score: 0,
            label: "Enter a password",
        };
    }
    let classes = [
        value.chars().any(|c| c.is_ascii_lowercase()),
        value.chars().any(|c| c.is_ascii_uppercase()),
        value.chars().any(|c| c.is_ascii_digit()),
        value.chars().any(|c| !c.is_ascii_alphanumeric()),
    ]
    .into_iter()
    .filter(|class| *class)
    .count();
    let mut score = 0;
    if length >= MIN_PASSWORD {
        score = 1;
    }
    if length >= MIN_PASSWORD && classes >= 2 {
        score = 2;
    }
    if length >= 12 && classes >= 3 {
        score = 3;
    }
    if length >= 16 && classes >= 3 {
        score = 4;
    }
    let labels = ["Too short", "Weak", "Fair", "Good", "Strong"];
    Strength {
        score,
        label: labels[score],
    }
}

/// A starting username from the full name: the first word, lowercase ASCII letters, digits, `_` and `-`, prefixed `u` when it starts
/// with a digit or a hyphen, at most 32 characters.
pub fn derive_username(full_name: &str) -> String {
    let first = full_name.split_whitespace().next().unwrap_or("");
    let mut name: String = first
        .to_lowercase()
        .chars()
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '_' || *c == '-')
        .collect();
    if name.is_empty() {
        return String::new();
    }
    if name.starts_with(|c: char| c.is_ascii_digit() || c == '-') {
        name.insert(0, 'u');
    }
    name.chars().take(32).collect()
}

/// A size as the wizard writes it: GiB with one decimal (none from 100), MiB under a GiB, `unknown size` for none.
pub fn format_bytes(bytes: Option<u64>) -> String {
    let Some(bytes) = bytes else {
        return "unknown size".to_owned();
    };
    let gib = bytes as f64 / GIB as f64;
    if gib >= 1.0 {
        return format!("{gib:.prec$} GiB", prec = if gib >= 100.0 { 0 } else { 1 });
    }
    format!(
        "{} MiB",
        ((bytes as f64 / MIB as f64).round() as u64).max(1)
    )
}

/// The install's phases in the order the daemon runs them.
pub const PHASES: [&str; 10] = [
    "validate",
    "preflight",
    "shrink",
    "partition",
    "mount",
    "copy",
    "strip",
    "configure",
    "bootloader",
    "finish",
];

/// What a phase is called on the progress page; `None` for one the list does not know.
pub fn phase_label(phase: &str) -> Option<&'static str> {
    Some(match phase {
        "validate" => "Checking the plan",
        "preflight" => "Checking the system",
        "partition" => "Partitioning the disk",
        "mount" => "Mounting the target",
        "copy" => "Copying the system",
        "strip" => "Cleaning the copy",
        "configure" => "Configuring the system",
        "bootloader" => "Installing the boot loader",
        "finish" => "Finishing up",
        _ => return None,
    })
}

/// The title of an error page; a code with no title says "Installation failed".
pub fn error_title(code: &str) -> &'static str {
    match code {
        "cancelled" => "Installation cancelled",
        "busy" => "Another installation is running",
        "invalid_plan" => "The settings were refused",
        "disk_not_found" => "The disk was not found",
        "disk_is_live_medium" => "That disk holds the installer",
        "disk_too_small" => "The disk is too small",
        "other_os_present" => "The disk holds another system",
        "missing_tool" => "A required tool is missing",
        "unsupported" => "This option is not supported",
        "payload_failed" => "Copying the system failed",
        "storage_failed" => "Preparing the disk failed",
        "config_failed" => "Configuring the system failed",
        "bootloader_failed" => "Installing the boot loader failed",
        "unavailable" => "The installer is not reachable",
        "internal" => "Something went wrong",
        _ => "Installation failed",
    }
}

// ---- Manual storage ------------------------------------------------------------------------------------------------------

pub const PARTITION_ROLES: [&str; 6] = ["esp", "bios_boot", "boot", "root", "home", "swap"];
pub const HOME_FILESYSTEMS: [&str; 3] = ["ext4", "btrfs", "xfs"];
pub const CREATE_MIN: u64 = 64 * MIB;
pub const ROOT_CREATE_MIN: u64 = GIB;
/// The largest size a row may be typed with: 1 EiB, far above any disk, so a sum of rows cannot wrap.
pub const MAX_ENTRY_BYTES: u64 = 1 << 60;

/// What a role may do to its partition.
pub fn role_actions(role: &str) -> &'static [&'static str] {
    match role {
        "esp" => &["reuse", "format", "create"],
        "bios_boot" => &["reuse", "create"],
        "boot" | "root" | "swap" => &["format", "create"],
        "home" => &["reuse", "format", "create"],
        _ => &[],
    }
}

pub fn role_name(role: &str) -> &str {
    match role {
        "esp" => "EFI system partition",
        "bios_boot" => "BIOS boot partition",
        "boot" => "/boot partition",
        "root" => "root partition",
        "home" => "home partition",
        "swap" => "swap partition",
        other => other,
    }
}

/// `/dev/sda3`, `/dev/nvme0n1p3`: the partition `number` of `disk`.
pub fn partition_path(disk: &str, number: u32) -> String {
    if disk.ends_with(|c: char| c.is_ascii_digit()) {
        format!("{disk}p{number}")
    } else {
        format!("{disk}{number}")
    }
}

/// The number at the end of a partition path; 0 when there is none.
pub fn partition_number(path: &str) -> u32 {
    let digits: String = path
        .chars()
        .rev()
        .take_while(char::is_ascii_digit)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    digits.parse().unwrap_or(0)
}

/// One row of the manual layout: what a partition is for and what happens to it.
#[derive(Clone, Debug, PartialEq)]
pub struct ManualEntry {
    pub role: String,
    pub action: String,
    pub device: String,
    /// The size as typed, in GiB (so a half-typed `0.` is kept).
    pub size_text: String,
    /// The person typed the size: root stops following the room left.
    pub typed: bool,
    /// The file system of a home partition.
    pub fs: String,
}

impl ManualEntry {
    /// The size in bytes: what was typed, and 0 when it is not a finite number above 0 and at most [`MAX_ENTRY_BYTES`]. `inf`,
    /// `nan` and `1e30` parse as numbers; none of them is a size, and none may reach a sum.
    pub fn size_bytes(&self) -> u64 {
        match self.size_text.trim().parse::<f64>() {
            Ok(value)
                if value.is_finite()
                    && value > 0.0
                    && value * (GIB as f64) <= MAX_ENTRY_BYTES as f64 =>
            {
                (value * GIB as f64).round() as u64
            }
            _ => 0,
        }
    }
}

/// The lowest partition number that is neither on the disk nor used by a row.
pub fn free_partition_number(disk: &Disk, entries: &[ManualEntry]) -> u32 {
    let mut taken = std::collections::HashSet::new();
    for partition in &disk.partitions {
        taken.insert(partition_number(&partition.path));
    }
    for entry in entries {
        if !entry.device.is_empty() {
            taken.insert(partition_number(&entry.device));
        }
    }
    (1..).find(|n| !taken.contains(n)).unwrap_or(1)
}

pub fn existing_partition<'a>(disk: &'a Disk, path: &str) -> Option<&'a Partition> {
    disk.partitions
        .iter()
        .find(|partition| partition.path == path)
}

/// Every problem with a manual partition list, as sentences; none when the list can be installed.
pub fn manual_problems(
    entries: &[ManualEntry],
    disk: Option<&Disk>,
    uefi: bool,
    encrypted: bool,
) -> Vec<String> {
    let Some(disk) = disk else {
        return vec!["Choose a disk first.".to_owned()];
    };
    let mut out = Vec::new();
    let mut devices = std::collections::HashSet::new();
    let mut counts: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    let mut create: u64 = 0;
    for entry in entries {
        let name = role_name(&entry.role);
        *counts.entry(entry.role.as_str()).or_default() += 1;
        if entry.device.is_empty() {
            out.push(format!("Choose a partition for the {name}."));
            continue;
        }
        if !devices.insert(entry.device.clone()) {
            out.push(format!(
                "Each device may appear only once ({}).",
                entry.device
            ));
        }
        if !role_actions(&entry.role).contains(&entry.action.as_str()) {
            out.push(format!("{} is not allowed for the {name}.", entry.action));
        }
        if entry.action == "create" {
            let size = entry.size_bytes();
            create = create.saturating_add(size);
            if size < CREATE_MIN {
                out.push(format!("The {name} is smaller than 64 MiB."));
            }
            if disk.size_bytes.is_some_and(|total| size > total) {
                out.push(format!("The {name} is larger than the disk."));
            }
            if entry.role == "root" && size < ROOT_CREATE_MIN {
                out.push("The root partition needs at least 1 GiB.".to_owned());
            }
            if existing_partition(disk, &entry.device).is_some() {
                out.push(format!(
                    "{} already exists; choose reuse or format for it.",
                    entry.device
                ));
            }
            continue;
        }
        let Some(part) = existing_partition(disk, &entry.device) else {
            out.push(format!(
                "{} is not a partition of {}.",
                entry.device, disk.path
            ));
            continue;
        };
        if entry.action == "format"
            && let Some(mount) = part.mountpoint.as_deref().filter(|m| !m.is_empty())
        {
            out.push(format!(
                "{} is mounted at {mount}; unmount it or pick another partition.",
                entry.device
            ));
        }
        let fstype = part.fstype.as_deref().unwrap_or("");
        if entry.action == "reuse" && entry.role == "esp" && fstype != "vfat" {
            out.push(format!(
                "{} must be FAT (vfat) to reuse it as the EFI partition.",
                entry.device
            ));
        }
        if entry.action == "reuse" && entry.role == "home" && !HOME_FILESYSTEMS.contains(&fstype) {
            out.push(format!(
                "{} must be ext4, btrfs or xfs to reuse it as home.",
                entry.device
            ));
        }
    }
    for role in PARTITION_ROLES {
        if counts.get(role).copied().unwrap_or(0) > 1 {
            out.push(format!("At most one {} is allowed.", role_name(role)));
        }
    }
    let count = |role: &str| counts.get(role).copied().unwrap_or(0);
    if count("root") != 1 {
        out.push("Exactly one root partition is required.".to_owned());
    }
    if uefi {
        if count("esp") != 1 {
            out.push("UEFI needs exactly one EFI system partition.".to_owned());
        }
        if count("bios_boot") > 0 || count("boot") > 0 {
            out.push("A BIOS boot or /boot partition is only used with BIOS.".to_owned());
        }
    } else {
        if count("bios_boot") != 1 {
            out.push("BIOS needs exactly one BIOS boot partition.".to_owned());
        }
        if count("esp") > 0 {
            out.push("An EFI system partition is only used with UEFI.".to_owned());
        }
        if encrypted && count("boot") == 0 {
            out.push("BIOS with encryption needs a /boot partition.".to_owned());
        }
    }
    if encrypted && count("home") > 0 {
        out.push("A separate home partition cannot be encrypted yet.".to_owned());
    }
    match disk.free_bytes {
        None if create > 0 => out.push(
            "The unallocated space is unknown, so new partitions cannot be checked.".to_owned(),
        ),
        Some(free) if create > 0 && create > free => out.push(format!(
            "The new partitions need {}; the disk has {} unallocated.",
            format_bytes(Some(create)),
            format_bytes(Some(free))
        )),
        _ => {}
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hostnames_follow_the_label_rule() {
        assert_eq!(valid_hostname("bingux"), "");
        assert_eq!(valid_hostname("a-b"), "");
        assert_eq!(valid_hostname("-bad_name"), valid_hostname("-x"));
        assert_eq!(valid_hostname(""), "Use 1 to 63 characters.");
        assert_eq!(valid_hostname(&"a".repeat(64)), "Use 1 to 63 characters.");
        assert_ne!(valid_hostname("trailing-"), "");
        assert_ne!(valid_hostname("has space"), "");
    }

    #[test]
    fn usernames_are_lowercase_and_not_root() {
        assert_eq!(valid_username("ada"), "");
        assert_eq!(valid_username("_svc-1"), "");
        assert_ne!(valid_username("Ada"), "");
        assert_ne!(valid_username("1ada"), "");
        assert_eq!(valid_username("root"), "root is reserved.");
        assert_ne!(valid_username(&"a".repeat(33)), "");
        assert_eq!(valid_username(&"a".repeat(32)), "");
    }

    #[test]
    fn names_refuse_control_characters_colons_and_commas() {
        assert_eq!(valid_full_name("Ada Lovelace"), "");
        assert_eq!(valid_full_name(""), "");
        assert_ne!(valid_full_name("a:b"), "");
        assert_ne!(valid_full_name("a,b"), "");
        assert_eq!(valid_full_name(&"x".repeat(129)), "At most 128 characters.");
    }

    #[test]
    fn passwords_need_eight_characters_and_no_control_characters() {
        assert_eq!(valid_password("short"), "At least 8 characters.");
        assert_eq!(valid_password("longenough"), "");
        assert_eq!(
            valid_password("tab\there-ok"),
            "Control characters are not allowed."
        );
        assert_eq!(valid_passphrase("1234567"), "At least 8 characters.");
    }

    #[test]
    fn strength_counts_length_and_classes() {
        assert_eq!(password_strength("").score, 0);
        assert_eq!(password_strength("abc").label, "Too short");
        assert_eq!(password_strength("abcdefgh").label, "Weak");
        assert_eq!(password_strength("abcdefG1").label, "Fair");
        assert_eq!(password_strength("abcdefG1hijk").label, "Good");
        assert_eq!(password_strength("abcdefG1hijklmn!").label, "Strong");
    }

    #[test]
    fn a_username_comes_from_the_first_word_of_the_name() {
        assert_eq!(derive_username("Ada Lovelace"), "ada");
        assert_eq!(derive_username("  Zoë  Smith"), "zo");
        assert_eq!(derive_username("1st Place"), "u1st");
        assert_eq!(derive_username("-dash"), "u-dash");
        assert_eq!(derive_username("你好"), "");
        assert_eq!(derive_username(&"a".repeat(40)).len(), 32);
    }

    #[test]
    fn sizes_read_as_the_qml_wrote_them() {
        assert_eq!(format_bytes(None), "unknown size");
        assert_eq!(format_bytes(Some(8 * GIB)), "8.0 GiB");
        assert_eq!(format_bytes(Some(500 * GIB)), "500 GiB");
        assert_eq!(format_bytes(Some(512 * MIB)), "512 MiB");
        assert_eq!(format_bytes(Some(10)), "1 MiB");
    }

    #[test]
    fn every_phase_but_shrink_has_a_label_and_an_unknown_one_has_none() {
        // The shrink step names the partition from the plan (`ui/run.rs`), the daemon's own sentence: "shrinking /dev/sda2".
        for phase in PHASES.iter().filter(|phase| **phase != "shrink") {
            assert!(phase_label(phase).is_some(), "{phase}");
        }
        assert_eq!(phase_label("shrink"), None);
        assert_eq!(phase_label("later"), None);
    }

    #[test]
    fn error_titles_and_the_codes_that_have_none() {
        assert_eq!(error_title("storage_failed"), "Preparing the disk failed");
        // These codes have no title in the QML either (`InstallerSchema.js:118-137`).
        for code in [
            "no_free_space",
            "not_gpt",
            "cannot_shrink",
            "bad_request",
            "not_permitted",
            "no_install",
            "cancel_refused_after_commit",
        ] {
            assert_eq!(error_title(code), "Installation failed", "{code}");
        }
    }

    fn row(text: &str) -> ManualEntry {
        ManualEntry {
            role: "root".to_owned(),
            action: "create".to_owned(),
            device: "/dev/vda1".to_owned(),
            size_text: text.to_owned(),
            typed: true,
            fs: String::new(),
        }
    }

    #[test]
    fn a_typed_size_that_is_not_a_finite_size_is_nothing() {
        for text in [
            "inf",
            "-inf",
            "nan",
            "1e30",
            "1e300",
            "99999999999999999999999999999",
        ] {
            assert_eq!(row(text).size_bytes(), 0, "{text}");
        }
        assert_eq!(row("1.5").size_bytes(), GIB + GIB / 2);
    }

    #[test]
    fn huge_sizes_do_not_wrap_the_sum_and_keep_continue_off() {
        let disk = Disk {
            path: "/dev/vda".to_owned(),
            size_bytes: Some(64 * GIB),
            free_bytes: Some(64 * GIB),
            ..Disk::default()
        };
        let mut esp = row("0.5");
        esp.role = "esp".to_owned();
        esp.device = "/dev/vda2".to_owned();
        for text in ["inf", "1e30", "1e9", "70"] {
            let problems = manual_problems(&[row(text), esp.clone()], Some(&disk), true, false);
            assert!(!problems.is_empty(), "{text}");
        }
        assert!(manual_problems(&[row("20"), esp], Some(&disk), true, false).is_empty());
    }

    #[test]
    fn partition_paths_follow_the_disk_name() {
        assert_eq!(partition_path("/dev/sda", 3), "/dev/sda3");
        assert_eq!(partition_path("/dev/nvme0n1", 3), "/dev/nvme0n1p3");
        assert_eq!(partition_number("/dev/nvme0n1p12"), 12);
        assert_eq!(partition_number("/dev/vda"), 0);
    }
}
