//! The dock's folder model (`DockFolders.js`): pure functions over a layout, no I/O.
//!
//! A [`Layout`] is the saved pins (`desktop.dock_apps.pinned_apps`), the saved order (`desktop.dock_apps.order`) and the folders
//! (`desktop.dock_folders`). A folder member is an application identity, the desktop entry id without `.desktop`. `order` holds
//! the ids of the slots the dock shows: an application's id or identity, or a folder's id.
//!
//! Every function returns a new layout and leaves its argument alone. The ones that can refuse return `None`, and the caller then
//! leaves the saved layout alone. The caller passes `identity_of`, which maps any id the dock uses for an application (a group id,
//! a desktop id, an identity) to its identity, so `order` entries written in either form are found.
//!
//! The collapse rule applies to every function that removes a member: a folder with fewer than two apps is dissolved. An empty
//! folder disappears, and a folder that keeps one app is replaced, in its dock slot, by that app. A dock slot costs width, and a
//! one-app folder only adds a click to reach the app.

/// The nine colours a folder takes, as the accent names of GNOME.
pub const COLOURS: [&str; 9] = [
    "blue", "teal", "green", "yellow", "orange", "red", "pink", "purple", "slate",
];
/// The name a new folder has.
pub const DEFAULT_NAME: &str = "Folder";
/// The fewest members a folder keeps.
pub const MINIMUM_MEMBERS: usize = 2;
/// The limits of the configuration schema (`crates/config/src/validate.rs`).
pub const MAXIMUM_FOLDERS: usize = 64;
pub const MAXIMUM_MEMBERS: usize = 256;
pub const MAXIMUM_NAME: usize = 64;
/// How many apps one page of a folder's card holds, and in how many columns.
pub const PAGE_SIZE: usize = 9;
pub const PAGE_COLUMNS: usize = 3;

/// One folder.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Folder {
    pub id: String,
    pub name: String,
    /// One of [`COLOURS`].
    pub color: String,
    /// The identities of its apps, in the order the card shows them.
    pub apps: Vec<String>,
}

/// The saved layout of the dock.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Layout {
    pub pinned: Vec<String>,
    pub order: Vec<String>,
    pub folders: Vec<Folder>,
}

/// Whether `id` is a folder's: `folder:` and the rest.
pub fn is_folder_id(id: &str) -> bool {
    id.starts_with("folder:")
}

/// A new id: `folder:` and lower-case base 36, the shape the schema accepts. `stamp` is a number the caller supplies (the time); a
/// clash is lengthened.
pub fn new_id(folders: &[Folder], stamp: u64) -> String {
    let mut id = format!("folder:{}", base36(stamp));
    while find(folders, &id).is_some() {
        id.push('0');
    }
    id
}

fn base36(mut value: u64) -> String {
    if value == 0 {
        return "0".to_owned();
    }
    let mut digits = Vec::new();
    while value > 0 {
        digits.push(char::from_digit((value % 36) as u32, 36).unwrap_or('0'));
        value /= 36;
    }
    digits.iter().rev().collect()
}

pub fn find<'a>(folders: &'a [Folder], id: &str) -> Option<&'a Folder> {
    folders.iter().find(|folder| folder.id == id)
}

fn find_mut<'a>(folders: &'a mut [Folder], id: &str) -> Option<&'a mut Folder> {
    folders.iter_mut().find(|folder| folder.id == id)
}

/// The folder that holds the application, if one does.
pub fn folder_of<'a>(folders: &'a [Folder], identity: &str) -> Option<&'a Folder> {
    folders
        .iter()
        .find(|folder| folder.apps.iter().any(|app| app == identity))
}

fn union(list: &[String], additions: &[String]) -> Vec<String> {
    let mut result = list.to_vec();
    for item in additions {
        if !result.contains(item) {
            result.push(item.clone());
        }
    }
    result
}

type Identity<'a> = &'a dyn Fn(&str) -> String;

/// Removes every order entry for an application, whichever form it is in.
fn without_app(order: &[String], identity: &str, identity_of: Identity<'_>) -> Vec<String> {
    order
        .iter()
        .filter(|entry| is_folder_id(entry) || identity_of(entry) != identity)
        .cloned()
        .collect()
}

/// The folder's slot: where the folder id sits in the order, or the end.
fn slot_of(order: &[String], folder_id: &str) -> usize {
    order
        .iter()
        .position(|entry| entry == folder_id)
        .unwrap_or(order.len())
}

fn replace_slot(order: &[String], folder_id: &str, replacements: &[String]) -> Vec<String> {
    let index = slot_of(order, folder_id);
    let mut next: Vec<String> = order
        .iter()
        .filter(|entry| entry.as_str() != folder_id)
        .cloned()
        .collect();
    let at = index.min(next.len());
    next.splice(at..at, replacements.iter().cloned());
    next
}

/// Dissolves folders with fewer than two apps and removes the order entries and duplicate memberships a hand-edited or older file
/// can carry. Idempotent.
pub fn normalise(layout: &Layout, identity_of: Identity<'_>) -> Layout {
    let mut next = layout.clone();
    let mut seen: Vec<String> = Vec::new();
    let mut kept: Vec<Folder> = Vec::new();
    for mut folder in std::mem::take(&mut next.folders) {
        folder.apps.retain(|app| {
            if seen.contains(app) {
                return false;
            }
            seen.push(app.clone());
            true
        });
        if folder.apps.len() >= MINIMUM_MEMBERS {
            kept.push(folder);
        } else {
            next.order = replace_slot(&next.order, &folder.id, &folder.apps);
        }
    }
    next.folders = kept;
    let order = std::mem::take(&mut next.order);
    next.order = order
        .iter()
        .enumerate()
        .filter(|(index, entry)| {
            if is_folder_id(entry) {
                return find(&next.folders, entry).is_some()
                    && order.iter().position(|other| other == *entry) == Some(*index);
            }
            // A member is shown by its folder.
            folder_of(&next.folders, &identity_of(entry)).is_none()
        })
        .map(|(_, entry)| entry.clone())
        .collect();
    let members: Vec<String> = seen
        .iter()
        .filter(|app| folder_of(&next.folders, app).is_some())
        .cloned()
        .collect();
    next.pinned = union(&next.pinned, &members);
    next
}

/// What [`create`] needs.
pub struct Spec<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub color: &'a str,
    pub source: &'a str,
    pub target: &'a str,
    /// The ids of the dock's slots in display order.
    pub visible: &'a [String],
}

/// Drops `source` onto `target` and makes a folder of the two at the target's slot.
pub fn create(layout: &Layout, identity_of: Identity<'_>, spec: &Spec<'_>) -> Option<Layout> {
    let source = identity_of(spec.source);
    let target = identity_of(spec.target);
    if source.is_empty()
        || target.is_empty()
        || source == target
        || is_folder_id(spec.source)
        || is_folder_id(spec.target)
    {
        return None;
    }
    if layout.folders.len() >= MAXIMUM_FOLDERS || find(&layout.folders, spec.id).is_some() {
        return None;
    }
    if folder_of(&layout.folders, &source).is_some()
        || folder_of(&layout.folders, &target).is_some()
    {
        return None;
    }
    let identity = |entry: &str| {
        if is_folder_id(entry) {
            entry.to_owned()
        } else {
            identity_of(entry)
        }
    };
    let mut next = layout.clone();
    let mut order: Vec<String> = Vec::new();
    let mut placed = false;
    for entry in spec.visible {
        let who = identity(entry);
        if who == source {
            continue;
        }
        if who == target {
            order.push(spec.id.to_owned());
            placed = true;
        } else {
            order.push(entry.clone());
        }
    }
    if !placed {
        order.push(spec.id.to_owned());
    }
    for entry in &layout.order {
        let who = identity(entry);
        if who != source && who != target && !order.iter().any(|kept| identity(kept) == who) {
            order.push(entry.clone());
        }
    }
    next.order = order;
    next.pinned = union(&next.pinned, &[target.clone(), source.clone()]);
    next.folders.push(Folder {
        id: spec.id.to_owned(),
        name: valid_name(spec.name).unwrap_or_else(|| DEFAULT_NAME.to_owned()),
        color: if COLOURS.contains(&spec.color) {
            spec.color.to_owned()
        } else {
            COLOURS[0].to_owned()
        },
        apps: vec![target, source],
    });
    Some(normalise(&next, identity_of))
}

/// Adds an application to a folder at `index` (the end when `None`). An app that is in another folder moves, and that folder
/// collapses if it falls below two.
pub fn add_to(
    layout: &Layout,
    identity_of: Identity<'_>,
    folder_id: &str,
    app: &str,
    index: Option<usize>,
) -> Option<Layout> {
    let identity = identity_of(app);
    find(&layout.folders, folder_id)?;
    if identity.is_empty() || is_folder_id(app) {
        return None;
    }
    let mut next = layout.clone();
    let previous = folder_of(&next.folders, &identity).map(|folder| folder.id.clone());
    if previous.as_deref() == Some(folder_id) {
        return None;
    }
    if find(&next.folders, folder_id)?.apps.len() >= MAXIMUM_MEMBERS {
        return None;
    }
    if let Some(previous) = previous
        && let Some(folder) = find_mut(&mut next.folders, &previous)
    {
        folder.apps.retain(|member| *member != identity);
    }
    let folder = find_mut(&mut next.folders, folder_id)?;
    let at = index.map_or(folder.apps.len(), |index| index.min(folder.apps.len()));
    folder.apps.insert(at, identity.clone());
    next.order = without_app(&next.order, &identity, identity_of);
    next.pinned = union(&next.pinned, &[identity]);
    Some(normalise(&next, identity_of))
}

/// Takes an application out of a folder. It lands in the dock just after the folder, or at `slot` (an index into `order`) when the
/// caller drops it somewhere. A folder left with one app is replaced by that app, and the removed app follows it.
pub fn remove_from(
    layout: &Layout,
    identity_of: Identity<'_>,
    folder_id: &str,
    app: &str,
    slot: Option<usize>,
) -> Option<Layout> {
    let identity = identity_of(app);
    if !find(&layout.folders, folder_id)?
        .apps
        .iter()
        .any(|member| *member == identity)
    {
        return None;
    }
    let mut next = layout.clone();
    find_mut(&mut next.folders, folder_id)?
        .apps
        .retain(|member| *member != identity);
    let at = slot.map_or_else(
        || slot_of(&next.order, folder_id) + 1,
        |slot| slot.min(next.order.len()),
    );
    next.order.insert(at, identity.clone());
    next.pinned = union(&next.pinned, &[identity]);
    Some(normalise(&next, identity_of))
}

/// Moves a member to another place in its folder.
pub fn reorder(
    layout: &Layout,
    identity_of: Identity<'_>,
    folder_id: &str,
    app: &str,
    index: usize,
) -> Option<Layout> {
    let identity = identity_of(app);
    let folder = find(&layout.folders, folder_id)?;
    let from = folder.apps.iter().position(|member| *member == identity)?;
    let to = index.min(folder.apps.len().saturating_sub(1));
    if from == to {
        return None;
    }
    let mut next = layout.clone();
    let apps = &mut find_mut(&mut next.folders, folder_id)?.apps;
    apps.remove(from);
    apps.insert(to, identity);
    Some(next)
}

/// A name the schema accepts (1 to 64 characters, no control characters), trimmed.
pub fn valid_name(name: &str) -> Option<String> {
    let text = name.trim();
    if text.is_empty()
        || text.chars().count() > MAXIMUM_NAME
        || text.chars().any(|c| c <= '\u{1f}' || c == '\u{7f}')
    {
        return None;
    }
    Some(text.to_owned())
}

pub fn rename(layout: &Layout, folder_id: &str, name: &str) -> Option<Layout> {
    let text = valid_name(name)?;
    let folder = find(&layout.folders, folder_id)?;
    if folder.name == text {
        return None;
    }
    let mut next = layout.clone();
    find_mut(&mut next.folders, folder_id)?.name = text;
    Some(next)
}

pub fn recolour(layout: &Layout, folder_id: &str, color: &str) -> Option<Layout> {
    let folder = find(&layout.folders, folder_id)?;
    if !COLOURS.contains(&color) || folder.color == color {
        return None;
    }
    let mut next = layout.clone();
    find_mut(&mut next.folders, folder_id)?.color = color.to_owned();
    Some(next)
}

/// Dissolves a folder. Its apps take its place in the dock, in folder order.
pub fn ungroup(layout: &Layout, identity_of: Identity<'_>, folder_id: &str) -> Option<Layout> {
    let folder = find(&layout.folders, folder_id)?;
    let mut next = layout.clone();
    next.order = replace_slot(&next.order, folder_id, &folder.apps);
    next.folders.retain(|item| item.id != folder_id);
    Some(normalise(&next, identity_of))
}

/// Where a folder's mini icons go, for the closed folder: up to four apps (or a small dock) use 2 by 2, more use 3 by 3. When the
/// grid cannot hold every app its last cell is "+N", the apps that are not shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Preview {
    pub columns: usize,
    pub shown: usize,
    pub more: usize,
}

pub fn preview(count: usize, icon_size: f32) -> Preview {
    let columns = if count <= 4 || icon_size < 44.0 { 2 } else { 3 };
    let capacity = columns * columns;
    let overflow = count > capacity;
    let shown = if overflow {
        capacity - 1
    } else {
        count.min(capacity)
    };
    Preview {
        columns,
        shown,
        more: if overflow { count - shown } else { 0 },
    }
}

pub fn page_count(count: usize) -> usize {
    count.div_ceil(PAGE_SIZE).max(1)
}

pub fn page_of(index: usize) -> usize {
    index / PAGE_SIZE
}

/// A key of the card's grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
}

/// Arrow-key movement over the card's grid of `count` apps in [`PAGE_COLUMNS`] columns: the new index, or `index` at an edge. Left
/// and Right wrap to the neighbouring row; Up and Down stay in their column and stop at the first and last row; Home and End jump to
/// the first and last. `None` when there is no app.
pub fn step(index: usize, key: Step, count: usize) -> Option<usize> {
    if count == 0 {
        return None;
    }
    let current = index.min(count - 1);
    Some(match key {
        Step::Left => current.saturating_sub(1),
        Step::Right => (current + 1).min(count - 1),
        Step::Up => {
            if current >= PAGE_COLUMNS {
                current - PAGE_COLUMNS
            } else {
                current
            }
        }
        Step::Down => {
            if current + PAGE_COLUMNS < count {
                current + PAGE_COLUMNS
            } else {
                // A short last row: go to its last app when the column has no app.
                let last_row = (count - 1) / PAGE_COLUMNS;
                if current / PAGE_COLUMNS < last_row {
                    count - 1
                } else {
                    current
                }
            }
        }
        Step::Home => 0,
        Step::End => count - 1,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity(id: &str) -> String {
        id.strip_suffix(".desktop").unwrap_or(id).to_owned()
    }

    fn strings(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    fn layout(pinned: &[&str], order: &[&str], folders: Vec<Folder>) -> Layout {
        Layout {
            pinned: strings(pinned),
            order: strings(order),
            folders,
        }
    }

    fn folder(id: &str, apps: &[&str]) -> Folder {
        Folder {
            id: id.to_owned(),
            name: "Folder".to_owned(),
            color: "blue".to_owned(),
            apps: strings(apps),
        }
    }

    #[test]
    fn a_new_id_is_lower_case_base_36_and_a_clash_is_lengthened() {
        let first = new_id(&[], 35);
        assert_eq!(first, "folder:z");
        let clash = new_id(&[folder("folder:z", &[])], 35);
        assert_eq!(clash, "folder:z0");
    }

    #[test]
    fn dropping_one_app_on_another_makes_a_folder_at_the_targets_slot() {
        let start = layout(&["a", "b", "c"], &["a", "b", "c"], Vec::new());
        let visible = strings(&["a", "b", "c"]);
        let made = create(
            &start,
            &identity,
            &Spec {
                id: "folder:1",
                name: "",
                color: "pink",
                source: "a.desktop",
                target: "b",
                visible: &visible,
            },
        )
        .expect("a folder");
        assert_eq!(made.order, strings(&["folder:1", "c"]));
        assert_eq!(made.folders[0].apps, strings(&["b", "a"]));
        assert_eq!(made.folders[0].name, "Folder");
        assert_eq!(made.folders[0].color, "pink");
    }

    #[test]
    fn a_folder_refuses_an_app_that_is_a_folder_or_already_inside_one() {
        let start = layout(&[], &[], vec![folder("folder:1", &["a", "b"])]);
        let visible = strings(&["folder:1", "c"]);
        let spec = |source: &'static str, target: &'static str| Spec {
            id: "folder:2",
            name: "x",
            color: "blue",
            source,
            target,
            visible: &visible,
        };
        assert!(create(&start, &identity, &spec("folder:1", "c")).is_none());
        assert!(create(&start, &identity, &spec("a", "c")).is_none());
        assert!(create(&start, &identity, &spec("c", "c")).is_none());
    }

    #[test]
    fn taking_an_app_out_leaves_the_folder_and_a_folder_of_one_dissolves_in_place() {
        let start = layout(
            &["a", "b"],
            &["x", "folder:1", "y"],
            vec![folder("folder:1", &["a", "b"])],
        );
        let after = remove_from(&start, &identity, "folder:1", "a", None).expect("a layout");
        assert!(after.folders.is_empty());
        assert_eq!(after.order, strings(&["x", "b", "a", "y"]));
    }

    #[test]
    fn an_app_moves_between_folders_and_the_emptied_one_goes() {
        let start = layout(
            &[],
            &["folder:1", "folder:2"],
            vec![
                folder("folder:1", &["a", "b"]),
                folder("folder:2", &["c", "d"]),
            ],
        );
        let after = add_to(&start, &identity, "folder:2", "a", Some(0)).expect("a layout");
        assert_eq!(after.folders.len(), 1);
        assert_eq!(after.folders[0].apps, strings(&["a", "c", "d"]));
        assert_eq!(after.order, strings(&["b", "folder:2"]));
        assert!(after.pinned.contains(&"a".to_owned()));
    }

    #[test]
    fn adding_to_the_folder_it_is_in_changes_nothing() {
        let start = layout(&[], &["folder:1"], vec![folder("folder:1", &["a", "b"])]);
        assert!(add_to(&start, &identity, "folder:1", "a", None).is_none());
    }

    #[test]
    fn reordering_clamps_and_refuses_a_move_to_the_same_place() {
        let start = layout(
            &[],
            &["folder:1"],
            vec![folder("folder:1", &["a", "b", "c"])],
        );
        let after = reorder(&start, &identity, "folder:1", "a", 9).expect("a layout");
        assert_eq!(after.folders[0].apps, strings(&["b", "c", "a"]));
        assert!(reorder(&start, &identity, "folder:1", "a", 0).is_none());
    }

    #[test]
    fn names_are_trimmed_and_refuse_control_characters_and_length() {
        assert_eq!(valid_name("  Work  ").as_deref(), Some("Work"));
        assert_eq!(valid_name("   "), None);
        assert_eq!(valid_name("a\nb"), None);
        assert_eq!(valid_name(&"x".repeat(65)), None);
        assert!(valid_name(&"x".repeat(64)).is_some());
    }

    #[test]
    fn renaming_to_the_same_name_or_recolouring_to_the_same_colour_changes_nothing() {
        let start = layout(&[], &["folder:1"], vec![folder("folder:1", &["a", "b"])]);
        assert!(rename(&start, "folder:1", "Folder").is_none());
        assert_eq!(
            rename(&start, "folder:1", "Games")
                .expect("a layout")
                .folders[0]
                .name,
            "Games"
        );
        assert!(recolour(&start, "folder:1", "blue").is_none());
        assert!(recolour(&start, "folder:1", "mauve").is_none());
        assert_eq!(
            recolour(&start, "folder:1", "red")
                .expect("a layout")
                .folders[0]
                .color,
            "red"
        );
    }

    #[test]
    fn ungrouping_puts_the_apps_in_the_folders_slot_in_folder_order() {
        let start = layout(
            &["a", "b"],
            &["x", "folder:1", "y"],
            vec![folder("folder:1", &["b", "a"])],
        );
        let after = ungroup(&start, &identity, "folder:1").expect("a layout");
        assert!(after.folders.is_empty());
        assert_eq!(after.order, strings(&["x", "b", "a", "y"]));
    }

    #[test]
    fn normalising_dissolves_small_folders_and_drops_duplicates_and_is_idempotent() {
        let start = layout(
            &[],
            &["folder:1", "folder:2", "a", "folder:2"],
            vec![
                folder("folder:1", &["a"]),
                folder("folder:2", &["a", "b", "b", "c"]),
            ],
        );
        let once = normalise(&start, &identity);
        // `a` is in the first folder, which has one app: dissolved in place, so `a` is in the dock again. The second folder lost
        // `a` as a duplicate.
        assert_eq!(once.folders.len(), 1);
        assert_eq!(once.folders[0].apps, strings(&["b", "c"]));
        assert_eq!(normalise(&once, &identity), once);
    }

    #[test]
    fn the_preview_is_two_by_two_up_to_four_apps_or_on_a_small_dock_and_three_by_three_after() {
        assert_eq!(
            preview(2, 56.0),
            Preview {
                columns: 2,
                shown: 2,
                more: 0
            }
        );
        assert_eq!(preview(4, 56.0).columns, 2);
        assert_eq!(preview(5, 32.0).columns, 2);
        let nine = preview(9, 56.0);
        assert_eq!((nine.columns, nine.shown, nine.more), (3, 9, 0));
        let ten = preview(10, 56.0);
        assert_eq!((ten.columns, ten.shown, ten.more), (3, 8, 2));
        let small = preview(6, 32.0);
        assert_eq!((small.columns, small.shown, small.more), (2, 3, 3));
    }

    #[test]
    fn pages_hold_nine() {
        assert_eq!(page_count(0), 1);
        assert_eq!(page_count(9), 1);
        assert_eq!(page_count(10), 2);
        assert_eq!(page_of(8), 0);
        assert_eq!(page_of(9), 1);
    }

    #[test]
    fn the_grid_keys_wrap_left_and_right_and_stop_up_and_down() {
        assert_eq!(step(2, Step::Right, 5), Some(3));
        assert_eq!(step(0, Step::Left, 5), Some(0));
        assert_eq!(step(4, Step::Right, 5), Some(4));
        assert_eq!(step(4, Step::Up, 5), Some(1));
        assert_eq!(step(1, Step::Up, 5), Some(1));
        assert_eq!(step(0, Step::Down, 5), Some(3));
        // The short last row has no app under the third column.
        assert_eq!(step(2, Step::Down, 5), Some(4));
        assert_eq!(step(4, Step::Down, 5), Some(4));
        assert_eq!(step(3, Step::End, 5), Some(4));
        assert_eq!(step(3, Step::Home, 5), Some(0));
        assert_eq!(step(0, Step::Down, 0), None);
    }
}
