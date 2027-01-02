//! Editing the manual partition list (`InstallerPartitionsPage.qml`). Each row is one partition of the plan: the role it plays, what
//! happens to it (reuse, format or create) and the device it uses. A change of role, action, device or file system replaces the
//! row; a typed size changes the row in place. Root takes the unallocated space the other new partitions leave until a size is
//! typed for it.

use crate::probe::{Disk, Partition};
use crate::schema::{
    GIB, HOME_FILESYSTEMS, ManualEntry, existing_partition, format_bytes, free_partition_number,
    partition_path, role_actions,
};

/// The roles of a layout, in the order the firmware's page lists them.
pub fn roles(uefi: bool) -> &'static [&'static str] {
    if uefi {
        &["esp", "root", "home", "swap"]
    } else {
        &["bios_boot", "boot", "root", "home", "swap"]
    }
}

/// The roles no row has yet: what "Add a partition" offers.
pub fn addable(uefi: bool, entries: &[ManualEntry]) -> Vec<&'static str> {
    roles(uefi)
        .iter()
        .copied()
        .filter(|role| entries.iter().all(|entry| entry.role != *role))
        .collect()
}

/// The size, in GiB as text, a new partition of each role starts with (root's is worked out).
fn default_text(role: &str) -> &'static str {
    match role {
        "esp" => "0.5",
        "bios_boot" => "0.0625",
        "boot" => "1",
        "home" => "10",
        "swap" => "4",
        _ => "1",
    }
}

/// The disk's partitions that no other row uses.
fn free_existing<'a>(disk: &'a Disk, others: &[ManualEntry]) -> Vec<&'a Partition> {
    disk.partitions
        .iter()
        .filter(|part| others.iter().all(|entry| entry.device != part.path))
        .collect()
}

/// Whether an existing partition can take the role: the EFI partition is FAT, home a Linux file system.
fn fits_role(role: &str, part: &Partition) -> bool {
    let fstype = part.fstype.as_deref().unwrap_or("");
    match role {
        "esp" => fstype == "vfat",
        "home" => HOME_FILESYSTEMS.contains(&fstype),
        _ => true,
    }
}

/// Reuse an EFI partition already on the disk when one fits; otherwise create one.
fn preferred_action(role: &str, disk: &Disk, others: &[ManualEntry]) -> &'static str {
    if role == "esp"
        && free_existing(disk, others)
            .iter()
            .any(|part| fits_role(role, part))
    {
        "reuse"
    } else {
        "create"
    }
}

/// GiB text for a new partition of `role`. Root takes the unallocated space the other new partitions leave.
fn default_size(role: &str, disk: &Disk, others: &[ManualEntry]) -> String {
    if role != "root" {
        return default_text(role).to_owned();
    }
    let mut left = disk.free_bytes.unwrap_or(0) as i128;
    for entry in others {
        if entry.action == "create" {
            left -= i128::from(entry.size_bytes());
        }
    }
    let gib = (left / i128::from(GIB)).max(1);
    gib.to_string()
}

/// One row for `role` and `action`, with the device and the size the action needs. `others` are the other rows; `old` is the row it
/// replaces.
fn build_entry(
    role: &str,
    action: &str,
    disk: &Disk,
    others: &[ManualEntry],
    old: Option<&ManualEntry>,
) -> ManualEntry {
    let mut entry = ManualEntry {
        role: role.to_owned(),
        action: action.to_owned(),
        device: String::new(),
        size_text: String::new(),
        typed: false,
        fs: old.map_or_else(|| "ext4".to_owned(), |old| old.fs.clone()),
    };
    if action == "create" {
        entry.device = partition_path(&disk.path, free_partition_number(disk, others));
        let keep = old.filter(|old| old.action == "create" && old.role == role && old.typed);
        entry.size_text = match keep {
            Some(old) => old.size_text.clone(),
            None => default_size(role, disk, others),
        };
        entry.typed = keep.is_some();
        return entry;
    }
    let free = free_existing(disk, others);
    let fitting: Vec<_> = free
        .iter()
        .filter(|part| action == "format" || fits_role(role, part))
        .collect();
    let kept =
        old.filter(|old| !old.device.is_empty() && free.iter().any(|part| part.path == old.device));
    if let Some(old) = kept {
        entry.device = old.device.clone();
    } else if let Some(part) = fitting.first() {
        entry.device = part.path.clone();
    } else if let Some(part) = free.first() {
        entry.device = part.path.clone();
    }
    entry
}

/// A new list: root's size follows the other new partitions until the person types one.
pub fn commit(mut list: Vec<ManualEntry>, disk: &Disk) -> Vec<ManualEntry> {
    if let Some(index) = list.iter().position(|entry| entry.role == "root")
        && list[index].action == "create"
        && !list[index].typed
    {
        let others: Vec<ManualEntry> = list
            .iter()
            .enumerate()
            .filter(|(at, _)| *at != index)
            .map(|(_, entry)| entry.clone())
            .collect();
        list[index].size_text = default_size("root", disk, &others);
    }
    list
}

/// The list a page starts with for manual storage: the firmware's boot partition, then root.
pub fn default_entries(uefi: bool, disk: &Disk) -> Vec<ManualEntry> {
    let mut list: Vec<ManualEntry> = Vec::new();
    let starts: [&str; 2] = if uefi {
        ["esp", "root"]
    } else {
        ["bios_boot", "root"]
    };
    for role in starts {
        let action = preferred_action(role, disk, &list);
        let next = build_entry(role, action, disk, &list, None);
        list.push(next);
    }
    commit(list, disk)
}

fn others(list: &[ManualEntry], index: usize) -> Vec<ManualEntry> {
    list.iter()
        .enumerate()
        .filter(|(at, _)| *at != index)
        .map(|(_, entry)| entry.clone())
        .collect()
}

fn set_entry(list: &mut [ManualEntry], index: usize, role: &str, action: &str, disk: &Disk) {
    let rest = others(list, index);
    list[index] = build_entry(role, action, disk, &rest, Some(&list[index].clone()));
}

pub fn add_role(list: &[ManualEntry], role: &str, disk: &Disk) -> Vec<ManualEntry> {
    let mut list = list.to_vec();
    let action = preferred_action(role, disk, &list);
    let next = build_entry(role, action, disk, &list, None);
    list.push(next);
    commit(list, disk)
}

pub fn remove_entry(list: &[ManualEntry], index: usize, disk: &Disk) -> Vec<ManualEntry> {
    let mut list = list.to_vec();
    if index < list.len() {
        list.remove(index);
    }
    commit(list, disk)
}

pub fn cycle_role(list: &[ManualEntry], index: usize, uefi: bool, disk: &Disk) -> Vec<ManualEntry> {
    let mut list = list.to_vec();
    let Some(entry) = list.get(index).cloned() else {
        return list;
    };
    let all = roles(uefi);
    let at = all
        .iter()
        .position(|role| *role == entry.role)
        .map_or(0, |at| at + 1);
    let next = all[at % all.len()];
    let actions = role_actions(next);
    let action = if actions.contains(&entry.action.as_str()) {
        entry.action.as_str()
    } else {
        actions[0]
    };
    set_entry(&mut list, index, next, action, disk);
    commit(list, disk)
}

pub fn cycle_action(list: &[ManualEntry], index: usize, disk: &Disk) -> Vec<ManualEntry> {
    let mut list = list.to_vec();
    let Some(entry) = list.get(index).cloned() else {
        return list;
    };
    let actions = role_actions(&entry.role);
    let at = actions
        .iter()
        .position(|action| *action == entry.action)
        .map_or(0, |at| at + 1);
    set_entry(
        &mut list,
        index,
        &entry.role,
        actions[at % actions.len()],
        disk,
    );
    commit(list, disk)
}

/// Moves a reuse or format row to the next partition of the disk that no other row uses.
pub fn cycle_device(list: &[ManualEntry], index: usize, disk: &Disk) -> Vec<ManualEntry> {
    let mut list = list.to_vec();
    let Some(entry) = list.get(index).cloned() else {
        return list;
    };
    let rest = others(&list, index);
    let free: Vec<String> = free_existing(disk, &rest)
        .iter()
        .map(|part| part.path.clone())
        .collect();
    if free.is_empty() {
        return list;
    }
    let at = free
        .iter()
        .position(|path| *path == entry.device)
        .map_or(0, |at| at + 1);
    list[index].device = free[at % free.len()].clone();
    commit(list, disk)
}

pub fn cycle_filesystem(list: &[ManualEntry], index: usize, disk: &Disk) -> Vec<ManualEntry> {
    let mut list = list.to_vec();
    if let Some(entry) = list.get_mut(index) {
        let at = HOME_FILESYSTEMS
            .iter()
            .position(|fs| *fs == entry.fs)
            .map_or(0, |at| at + 1);
        entry.fs = HOME_FILESYSTEMS[at % HOME_FILESYSTEMS.len()].to_owned();
    }
    commit(list, disk)
}

/// A typed size: the row changes in place, and root stops following the room left. Root is recomputed for the others.
pub fn set_size(list: &[ManualEntry], index: usize, text: &str, disk: &Disk) -> Vec<ManualEntry> {
    let mut list = list.to_vec();
    if let Some(entry) = list.get_mut(index) {
        entry.size_text = text.to_owned();
        entry.typed = true;
    }
    commit(list, disk)
}

/// The sum of the new partitions' sizes.
pub fn new_bytes(list: &[ManualEntry]) -> u64 {
    list.iter()
        .filter(|entry| entry.action == "create")
        .map(ManualEntry::size_bytes)
        .fold(0, u64::saturating_add)
}

/// The bytes a row takes on the disk: the size typed for a new partition, or the size of the existing one.
pub fn entry_bytes(entry: &ManualEntry, disk: &Disk) -> u64 {
    if entry.action == "create" {
        return entry.size_bytes();
    }
    existing_partition(disk, &entry.device)
        .and_then(|part| part.size_bytes)
        .unwrap_or(0)
}

/// The share of the disk a segment takes, as a width in the bar; a tiny segment keeps 4 px so it stays visible.
pub fn segment_width(bytes: u64, total: u64, bar_width: f32) -> f32 {
    if total == 0 || bytes == 0 {
        return 0.0;
    }
    (bar_width * bytes as f32 / total as f32).round().max(4.0)
}

/// The caption of the file system cell: a home partition shows its file system, the others say where theirs comes from.
pub fn fs_caption(entry: &ManualEntry) -> String {
    match entry.role.as_str() {
        "home" => entry.fs.clone(),
        "root" => "Set on Storage".to_owned(),
        _ => "Fixed".to_owned(),
    }
}

pub fn action_label(action: &str) -> &'static str {
    match action {
        "reuse" => "Keep (reuse)",
        "format" => "Format",
        _ => "Create new",
    }
}

pub fn device_label(entry: &ManualEntry, disk: &Disk) -> String {
    if entry.device.is_empty() {
        return "Choose a partition".to_owned();
    }
    match existing_partition(disk, &entry.device).and_then(|part| part.fstype.as_deref()) {
        Some(fstype) if !fstype.is_empty() => format!("{} ({fstype})", entry.device),
        _ => entry.device.clone(),
    }
}

/// What a row does to the disk, in one sentence.
pub fn change_text(entry: &ManualEntry) -> String {
    match entry.action.as_str() {
        "create" => format!(
            "Creates {}, {}.",
            entry.device,
            format_bytes(Some(entry.size_bytes()))
        ),
        "format" => format!("Formats {}; everything on it is erased.", entry.device),
        _ => format!("Keeps {} and the files on it.", entry.device),
    }
}

/// Whether a row shows a file system choice (a home partition that is not reused).
pub fn has_fs_choice(entry: &ManualEntry) -> bool {
    entry.role == "home" && entry.action != "reuse"
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::probe::Partition;

    fn disk(partitions: Vec<Partition>, free: u64) -> Disk {
        Disk {
            path: "/dev/vda".to_owned(),
            size_bytes: Some(40 * GIB),
            partition_table: Some("gpt".to_owned()),
            free_bytes: Some(free),
            partitions,
            ..Disk::default()
        }
    }

    fn part(path: &str, fstype: &str, size: u64) -> Partition {
        Partition {
            path: path.to_owned(),
            fstype: Some(fstype.to_owned()),
            size_bytes: Some(size),
            ..Partition::default()
        }
    }

    #[test]
    fn the_default_list_is_the_boot_partition_and_root_taking_the_rest() {
        let blank = disk(Vec::new(), 30 * GIB);
        let list = default_entries(true, &blank);
        assert_eq!(list.len(), 2);
        assert_eq!(
            (list[0].role.as_str(), list[0].action.as_str()),
            ("esp", "create")
        );
        assert_eq!(list[0].device, "/dev/vda1");
        assert_eq!(list[0].size_text, "0.5");
        assert_eq!(list[1].device, "/dev/vda2");
        // 30 GiB less the 0.5 GiB of the ESP, floored: 29.
        assert_eq!(list[1].size_text, "29");
        let bios = default_entries(false, &blank);
        assert_eq!(bios[0].role, "bios_boot");
        assert_eq!(bios[0].size_text, "0.0625");
    }

    #[test]
    fn an_efi_partition_on_the_disk_is_reused() {
        let with_esp = disk(vec![part("/dev/vda1", "vfat", GIB / 2)], 20 * GIB);
        let list = default_entries(true, &with_esp);
        assert_eq!(list[0].action, "reuse");
        assert_eq!(list[0].device, "/dev/vda1");
        assert_eq!(
            list[1].device, "/dev/vda2",
            "the new root takes the next number"
        );
    }

    #[test]
    fn root_follows_the_room_until_a_size_is_typed() {
        let blank = disk(Vec::new(), 30 * GIB);
        let list = default_entries(true, &blank);
        let list = add_role(&list, "swap", &blank);
        assert_eq!(list[1].size_text, "25", "swap's 4 GiB came off root");
        let list = set_size(&list, 1, "10", &blank);
        let list = add_role(&list, "home", &blank);
        assert_eq!(list[1].size_text, "10", "a typed size stays");
    }

    #[test]
    fn cycling_walks_the_roles_the_actions_and_the_devices() {
        let two = disk(
            vec![
                part("/dev/vda1", "vfat", GIB / 2),
                part("/dev/vda2", "ext4", 10 * GIB),
            ],
            10 * GIB,
        );
        let list = default_entries(true, &two);
        let next = cycle_role(&list, 1, true, &two);
        assert_eq!(next[1].role, "home");
        let next = cycle_action(&list, 0, &two);
        assert_eq!(next[0].action, "format");
        let next = cycle_device(&list, 0, &two);
        assert_eq!(next[0].device, "/dev/vda2");
        let home = cycle_role(&list, 1, true, &two);
        let home = cycle_filesystem(&home, 1, &two);
        assert_eq!(home[1].fs, "btrfs");
    }

    #[test]
    fn rows_are_removed_and_added_back() {
        let blank = disk(Vec::new(), 30 * GIB);
        let list = default_entries(true, &blank);
        let without = remove_entry(&list, 1, &blank);
        assert_eq!(addable(true, &without), ["root", "home", "swap"]);
        assert_eq!(add_role(&without, "root", &blank).len(), 2);
    }

    #[test]
    fn a_bar_segment_keeps_four_pixels() {
        assert_eq!(segment_width(0, 100, 400.0), 0.0);
        assert_eq!(segment_width(1, 1000, 400.0), 4.0);
        assert_eq!(segment_width(50, 100, 400.0), 200.0);
    }

    #[test]
    fn what_a_row_does_is_one_sentence() {
        let entry = ManualEntry {
            role: "root".to_owned(),
            action: "create".to_owned(),
            device: "/dev/vda2".to_owned(),
            size_text: "29".to_owned(),
            typed: false,
            fs: "ext4".to_owned(),
        };
        assert_eq!(change_text(&entry), "Creates /dev/vda2, 29.0 GiB.");
    }
}
