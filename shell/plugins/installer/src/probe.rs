//! What the daemon's `probe` answers (`distro/installer/README.md`, "Protocol"): the firmware, the disks with their partitions, the
//! tools that are missing and the capabilities of this build. A value the probe cannot read is `null`; it is never guessed.

use serde::Deserialize;

/// A partition of a disk.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Partition {
    pub path: String,
    pub fstype: Option<String>,
    pub label: Option<String>,
    pub size_bytes: Option<u64>,
    pub mountpoint: Option<String>,
    pub used_bytes: Option<u64>,
    pub free_bytes: Option<u64>,
    /// The system found on the file system.
    pub os: Option<String>,
    pub shrinkable: Option<bool>,
    pub min_bytes: Option<u64>,
}

/// A disk.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Disk {
    pub path: String,
    pub size_bytes: Option<u64>,
    pub model: Option<String>,
    pub removable: bool,
    pub is_live_medium: bool,
    pub other_os: Vec<String>,
    /// `gpt`, `msdos` or nothing.
    pub partition_table: Option<String>,
    pub free_bytes: Option<u64>,
    pub partitions: Vec<Partition>,
}

/// What this installer build implements end to end: a choice is offered only when it is listed here.
#[derive(Clone, Debug, PartialEq)]
pub struct Capabilities {
    pub storage_modes: Vec<String>,
    pub filesystems: Vec<String>,
    pub swap: Vec<String>,
    pub encryption_uefi: bool,
    pub encryption_bios: bool,
}

impl Default for Capabilities {
    /// What a probe without `capabilities` means to the QML (`InstallerState.baseCapabilities`): only `erase`, though the README
    /// says all four modes. The real daemon always sends them.
    fn default() -> Self {
        Self {
            storage_modes: vec!["erase".to_owned()],
            filesystems: ["ext4", "btrfs", "xfs"].map(str::to_owned).to_vec(),
            swap: ["none", "zram", "file", "partition"]
                .map(str::to_owned)
                .to_vec(),
            encryption_uefi: true,
            encryption_bios: true,
        }
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawEncryption {
    uefi: Option<bool>,
    bios: Option<bool>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawCapabilities {
    storage_modes: Option<Vec<String>>,
    filesystems: Option<Vec<String>>,
    swap: Option<Vec<String>>,
    encryption: Option<RawEncryption>,
}

impl Capabilities {
    /// The capabilities a probe sent, with what it left out taken from the base (`setCapabilities`).
    ///
    /// # Errors
    ///
    /// A field of the wrong type: the serde message.
    pub fn merged(raw: Option<&serde_json::Value>) -> Result<Self, String> {
        let base = Self::default();
        let Some(raw) = raw else {
            return Ok(base);
        };
        let raw = serde_json::from_value::<RawCapabilities>(raw.clone())
            .map_err(|error| format!("the capabilities of the probe cannot be read: {error}"))?;
        let encryption = raw.encryption;
        Ok(Self {
            storage_modes: raw.storage_modes.unwrap_or(base.storage_modes),
            filesystems: raw.filesystems.unwrap_or(base.filesystems),
            swap: raw.swap.unwrap_or(base.swap),
            encryption_uefi: encryption
                .as_ref()
                .map_or(base.encryption_uefi, |e| e.uefi == Some(true)),
            encryption_bios: encryption
                .as_ref()
                .map_or(base.encryption_bios, |e| e.bios == Some(true)),
        })
    }

    pub fn offers(&self, kind: &str, value: &str) -> bool {
        let list = match kind {
            "storage_modes" => &self.storage_modes,
            "filesystems" => &self.filesystems,
            "swap" => &self.swap,
            _ => return false,
        };
        list.iter().any(|item| item == value)
    }
}

/// A whole probe answer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Probe {
    pub firmware: String,
    pub disks: Vec<Disk>,
    pub capabilities: Capabilities,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawProbe {
    firmware: Option<String>,
    disks: Option<Vec<Disk>>,
    capabilities: Option<serde_json::Value>,
}

impl Probe {
    /// Reads the `data` of a probe `result`.
    ///
    /// # Errors
    ///
    /// A field of the wrong type: the serde message, so the Disk page can say what the daemon sent instead of showing an empty machine.
    pub fn from_data(data: &serde_json::Value) -> Result<Self, String> {
        let raw: RawProbe = serde_json::from_value(data.clone())
            .map_err(|error| format!("the probe answer cannot be read: {error}"))?;
        Ok(Self {
            firmware: raw.firmware.unwrap_or_default(),
            disks: raw.disks.unwrap_or_default(),
            capabilities: Capabilities::merged(raw.capabilities.as_ref())?,
        })
    }

    /// A probe in a test: the data must parse.
    #[cfg(test)]
    pub fn parsed(data: &serde_json::Value) -> Self {
        Self::from_data(data).expect("a probe that parses")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_probe_without_capabilities_offers_only_erase() {
        let probe = Probe::parsed(&json!({"firmware": "uefi", "disks": []}));
        assert_eq!(probe.capabilities.storage_modes, ["erase"]);
        assert!(probe.capabilities.offers("filesystems", "xfs"));
    }

    #[test]
    fn capabilities_take_what_the_probe_lists_and_the_base_for_the_rest() {
        let probe = Probe::parsed(&json!({
            "capabilities": {"storage_modes": ["erase", "manual"], "encryption": {"uefi": true, "bios": false}}
        }));
        assert!(probe.capabilities.offers("storage_modes", "manual"));
        assert!(!probe.capabilities.offers("storage_modes", "alongside"));
        assert!(!probe.capabilities.encryption_bios);
        assert!(probe.capabilities.offers("swap", "zram"));
    }

    #[test]
    fn a_probe_that_does_not_parse_says_why() {
        let error =
            Probe::from_data(&json!({"disks": [{"path": "/dev/vda", "size_bytes": "big"}]}))
                .expect_err("a size that is text");
        assert!(
            error.contains("cannot be read") && error.contains("invalid type"),
            "{error}"
        );
        let error =
            Probe::from_data(&json!({"capabilities": {"swap": 3}})).expect_err("swap is a number");
        assert!(error.contains("capabilities"), "{error}");
        assert!(Probe::from_data(&json!({"firmware": 7})).is_err());
    }

    #[test]
    fn a_disk_keeps_nulls_as_none() {
        let probe = Probe::parsed(&json!({"disks": [{
            "path": "/dev/vda", "size_bytes": 1000, "model": null, "partition_table": null, "free_bytes": null,
            "partitions": [{"path": "/dev/vda1", "fstype": "ntfs", "size_bytes": 50, "shrinkable": true, "min_bytes": 10}]
        }]}));
        let disk = &probe.disks[0];
        assert_eq!(disk.model, None);
        assert_eq!(disk.free_bytes, None);
        assert_eq!(disk.partitions[0].min_bytes, Some(10));
        assert_eq!(disk.partitions[0].mountpoint, None);
    }
}
