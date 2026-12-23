//! What the Tailscale page lists and what it lets the person apply (`TailscalePage.qml:11-60`, `:116-123`).
//!
//! The page has three tabs: the tailnet's devices, the exit nodes (the tailnet's own and a provider's locations) and the
//! settings. This module is the data side of them: which nodes a tab shows in which order, the labels the rows carry, and
//! whether the chosen exit node can be applied. The page itself is [`crate::ui::tailscale`].

use std::cmp::Ordering;
use std::collections::BTreeMap;

use crate::model::{Node, Vpn};

/// The tabs of the page, in the order of its tab rail.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Devices,
    Exit,
    Settings,
}

impl Tab {
    pub const ALL: [Self; 3] = [Self::Devices, Self::Exit, Self::Settings];

    pub fn key(self) -> &'static str {
        match self {
            Self::Devices => "devices",
            Self::Exit => "exit",
            Self::Settings => "settings",
        }
    }

    pub fn parse(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|tab| tab.key() == key)
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Devices => "Devices",
            Self::Exit => "Exit nodes",
            Self::Settings => "Settings",
        }
    }
}

/// Which exit nodes the Exit nodes tab lists.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Source {
    #[default]
    All,
    Tailnet,
    Provider,
}

impl Source {
    pub const ALL: [Self; 3] = [Self::All, Self::Tailnet, Self::Provider];

    pub fn key(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Tailnet => "tailnet",
            Self::Provider => "provider",
        }
    }

    pub fn parse(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|source| source.key() == key)
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Tailnet => "My devices",
            Self::Provider => "VPN locations",
        }
    }
}

/// The exit node the person chose and has not applied yet: `id` is empty for a direct connection.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pending {
    pub id: String,
    pub label: String,
}

/// The page's own state, kept while it is open (`TailscalePage.qml:21-27`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub tab: Tab,
    pub query: String,
    pub source: Source,
    /// The column the devices are sorted by (`Name`, `Address`, `State`, `OS`); none for the order the nodes came in.
    pub sort: Option<String>,
    pub descending: bool,
    /// The node whose address was just copied; the cell says "Copied" for a moment.
    pub copied: Option<String>,
    pub pending: Option<Pending>,
    /// The row the arrow keys moved to (`peers.currentIndex`).
    pub current: usize,
    /// The arrow keys moved to `current`: the row draws the keyboard's line.
    pub navigating: bool,
}

impl State {
    /// A change of tab clears what belonged to the old one (`onTabChanged`).
    pub fn set_tab(&mut self, tab: Tab) {
        *self = Self {
            tab,
            source: self.source,
            copied: self.copied.take(),
            ..Self::default()
        };
    }
}

/// The columns of the devices table, in order.
pub const COLUMNS: [&str; 4] = ["Name", "Address", "State", "OS"];

/// The four flags of the settings tab: the flag, its title, its description and its icon.
pub const SETTINGS: [(&str, &str, &str, &str); 4] = [
    (
        "accept-dns",
        "Tailscale DNS",
        "Use DNS settings from your tailnet",
        "network-server-symbolic",
    ),
    (
        "accept-routes",
        "Subnet routes",
        "Reach networks shared by other nodes",
        "network-wired-symbolic",
    ),
    (
        "exit-node-allow-lan-access",
        "Local network access",
        "Keep LAN access while using an exit node",
        "network-workgroup-symbolic",
    ),
    (
        "shields-up",
        "Block incoming connections",
        "Reject incoming connections over Tailscale",
        "network-wireless-encrypted-symbolic",
    ),
];

/// `String.prototype.localeCompare` for text a person reads: case-insensitive first, then the letters as written.
pub fn locale_compare(a: &str, b: &str) -> Ordering {
    a.to_lowercase()
        .cmp(&b.to_lowercase())
        .then_with(|| b.cmp(a))
}

/// The Tailscale row of the VPN list, when there is one.
pub fn row(vpns: &[Vpn]) -> Option<&Vpn> {
    vpns.iter().find(|vpn| vpn.id == "tailscale")
}

/// The tailnet's devices: every node a provider does not own, this machine included (`devices`).
pub fn devices(nodes: &[Node]) -> Vec<&Node> {
    nodes
        .iter()
        .filter(|node| node.provider.is_empty())
        .collect()
}

/// What a column shows of a node, to sort by (`value` in `filteredNodes`).
pub fn sort_value(node: &Node, key: &str) -> String {
    match key {
        "Name" => node.name.clone(),
        "Address" => node.ips.first().cloned().unwrap_or_default(),
        "Location" => format!("{} {}", node.country, node.city),
        "Provider" => {
            if node.provider.is_empty() {
                "Tailnet".to_owned()
            } else {
                node.provider.clone()
            }
        }
        "OS" => node.os.clone(),
        _ => if node.online { "Online" } else { "Offline" }.to_owned(),
    }
}

/// The nodes the current tab lists, searched, ordered and sorted (`filteredNodes`).
pub fn filtered<'a>(vpn: &'a Vpn, state: &State) -> Vec<&'a Node> {
    let needle = state.query.trim().to_lowercase();
    let mut list: Vec<&Node> = if state.tab == Tab::Exit {
        vpn.nodes
            .iter()
            .filter(|node| !node.is_self && node.exit_option)
            .filter(|node| match state.source {
                Source::All => true,
                Source::Provider => !node.provider.is_empty(),
                Source::Tailnet => node.provider.is_empty(),
            })
            .collect()
    } else {
        devices(&vpn.nodes)
    };
    list.retain(|node| {
        needle.is_empty() || {
            let mut text = vec![
                node.name.as_str(),
                node.dns.as_str(),
                node.os.as_str(),
                node.country.as_str(),
                node.city.as_str(),
                node.provider.as_str(),
            ];
            text.extend(node.ips.iter().map(String::as_str));
            text.join(" ").to_lowercase().contains(&needle)
        }
    });
    if state.tab == Tab::Exit {
        let chosen = vpn.exit_node.as_str();
        list.sort_by(|a, b| {
            (b.id == chosen)
                .cmp(&(a.id == chosen))
                .then(b.online.cmp(&a.online))
                .then_with(|| locale_compare(&a.country, &b.country))
                .then_with(|| locale_compare(&a.city, &b.city))
                .then_with(|| locale_compare(&a.name, &b.name))
        });
    }
    if let Some(key) = &state.sort {
        list.sort_by(|a, b| {
            let order = locale_compare(&sort_value(a, key), &sort_value(b, key));
            let order = if state.descending {
                order.reverse()
            } else {
                order
            };
            order.then_with(|| locale_compare(&a.name, &b.name))
        });
    }
    list
}

/// The header of a column, with the sort arrow on the sorted one (`headerLabel`).
pub fn header_label(key: &str, state: &State) -> String {
    match &state.sort {
        Some(sort) if sort == key => {
            format!(
                "{key} {}",
                if state.descending {
                    "\u{2193}"
                } else {
                    "\u{2191}"
                }
            )
        }
        _ => key.to_owned(),
    }
}

/// The two letters of a country code as its flag (`countryFlag`), or nothing for a node with no code.
pub fn flag(node: &Node) -> String {
    let code = node.country_code.to_uppercase();
    let letters: Vec<char> = code.chars().collect();
    if letters.len() == 2 && letters.iter().all(char::is_ascii_uppercase) {
        letters
            .iter()
            .filter_map(|letter| char::from_u32(127_397 + u32::from(*letter)))
            .collect()
    } else {
        String::new()
    }
}

/// "City, Country", else the node's name (`exitLabel`).
pub fn exit_label(node: &Node) -> String {
    let place = [node.city.as_str(), node.country.as_str()]
        .iter()
        .filter(|part| !part.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join(", ");
    if !place.is_empty() {
        place
    } else if !node.name.is_empty() {
        node.name.clone()
    } else {
        node.dns.clone()
    }
}

/// The row's own name: the node's name, else its DNS name (`title`).
pub fn title(node: &Node) -> String {
    if node.name.is_empty() {
        node.dns.clone()
    } else {
        node.name.clone()
    }
}

/// Whether the chosen exit node can be applied now (`canApply`): the page may change settings, the choice differs from the one in
/// use, and it is either the direct connection or a node that is online and offers itself as an exit.
pub fn can_apply(vpn: &Vpn, state: &State, editable: bool) -> bool {
    let Some(pending) = &state.pending else {
        return false;
    };
    editable
        && pending.id != vpn.exit_node
        && (pending.id.is_empty()
            || vpn
                .nodes
                .iter()
                .any(|node| node.id == pending.id && node.online && node.exit_option))
}

/// The state of a flag, when the preferences report it.
pub fn preference(preferences: &BTreeMap<String, bool>, flag: &str) -> Option<bool> {
    preferences.get(flag).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(id: &str, name: &str) -> Node {
        Node {
            id: id.to_owned(),
            name: name.to_owned(),
            online: true,
            ..Node::default()
        }
    }

    fn vpn() -> Vpn {
        let mut vpn = Vpn::plain("tailscale", "Tailscale", "", true, true);
        let mut me = node("me", "desktop");
        me.is_self = true;
        me.ips = vec!["192.0.2.1".to_owned()];
        let mut laptop = node("laptop", "laptop");
        laptop.exit_option = true;
        laptop.ips = vec!["192.0.2.2".to_owned()];
        laptop.os = "macOS".to_owned();
        let mut phone = node("phone", "phone");
        phone.online = false;
        let mut sweden = node("se", "se-got-wg-001");
        sweden.exit_option = true;
        sweden.provider = "Mullvad".to_owned();
        sweden.country = "Sweden".to_owned();
        sweden.country_code = "SE".to_owned();
        sweden.city = "Gothenburg".to_owned();
        vpn.nodes = vec![me, laptop, phone, sweden];
        vpn
    }

    #[test]
    fn the_devices_tab_lists_the_tailnet_and_not_a_providers_locations() {
        let vpn = vpn();
        let state = State::default();
        let ids: Vec<&str> = filtered(&vpn, &state)
            .iter()
            .map(|n| n.id.as_str())
            .collect();
        assert_eq!(ids, ["me", "laptop", "phone"]);
    }

    #[test]
    fn the_exit_tab_lists_nodes_that_offer_themselves_and_not_this_machine() {
        let vpn = vpn();
        let mut state = State {
            tab: Tab::Exit,
            ..State::default()
        };
        let ids: Vec<&str> = filtered(&vpn, &state)
            .iter()
            .map(|n| n.id.as_str())
            .collect();
        assert_eq!(
            ids,
            ["laptop", "se"],
            "ordered by country (none first) then name"
        );
        state.source = Source::Provider;
        assert_eq!(filtered(&vpn, &state).len(), 1);
        state.source = Source::Tailnet;
        assert_eq!(filtered(&vpn, &state)[0].id, "laptop");
    }

    #[test]
    fn the_exit_in_use_comes_first_and_an_offline_node_last() {
        let mut vpn = vpn();
        vpn.exit_node = "laptop".to_owned();
        let state = State {
            tab: Tab::Exit,
            ..State::default()
        };
        assert_eq!(filtered(&vpn, &state)[0].id, "laptop");
        vpn.exit_node.clear();
        vpn.nodes[1].online = false;
        assert_eq!(filtered(&vpn, &state)[1].id, "laptop");
    }

    #[test]
    fn a_search_matches_any_word_of_a_node_in_any_case() {
        let vpn = vpn();
        let mut state = State {
            query: "  MACOS ".to_owned(),
            ..State::default()
        };
        assert_eq!(filtered(&vpn, &state).len(), 1);
        state.query = "192.0.2.1".to_owned();
        assert_eq!(filtered(&vpn, &state)[0].id, "me");
        state.query = "nothing".to_owned();
        assert!(filtered(&vpn, &state).is_empty());
    }

    #[test]
    fn a_sort_orders_by_the_column_and_flips() {
        let vpn = vpn();
        let mut state = State {
            sort: Some("Name".to_owned()),
            ..State::default()
        };
        let names = |state: &State| -> Vec<String> {
            filtered(&vpn, state)
                .iter()
                .map(|n| n.name.clone())
                .collect()
        };
        assert_eq!(names(&state), ["desktop", "laptop", "phone"]);
        state.descending = true;
        assert_eq!(names(&state), ["phone", "laptop", "desktop"]);
        assert_eq!(header_label("Name", &state), "Name \u{2193}");
        assert_eq!(header_label("OS", &state), "OS");
    }

    #[test]
    fn labels_say_where_a_node_is() {
        let vpn = vpn();
        let sweden = &vpn.nodes[3];
        assert_eq!(exit_label(sweden), "Gothenburg, Sweden");
        assert_eq!(exit_label(&vpn.nodes[1]), "laptop");
        assert_eq!(flag(sweden), "\u{1f1f8}\u{1f1ea}");
        assert_eq!(flag(&vpn.nodes[1]), "");
    }

    #[test]
    fn a_choice_applies_only_when_it_differs_and_can_be_reached() {
        let mut vpn = vpn();
        let mut state = State::default();
        assert!(!can_apply(&vpn, &state, true), "nothing chosen");
        state.pending = Some(Pending {
            id: "laptop".to_owned(),
            label: "laptop".to_owned(),
        });
        assert!(can_apply(&vpn, &state, true));
        assert!(
            !can_apply(&vpn, &state, false),
            "the page may not change settings"
        );
        vpn.exit_node = "laptop".to_owned();
        assert!(!can_apply(&vpn, &state, true), "already in use");
        state.pending = Some(Pending::default());
        assert!(can_apply(&vpn, &state, true), "the direct connection");
        state.pending = Some(Pending {
            id: "phone".to_owned(),
            label: "phone".to_owned(),
        });
        vpn.exit_node.clear();
        assert!(!can_apply(&vpn, &state, true), "offline and no exit option");
    }

    #[test]
    fn a_tab_change_clears_the_search_the_sort_and_the_choice() {
        let mut state = State {
            query: "a".to_owned(),
            sort: Some("Name".to_owned()),
            pending: Some(Pending::default()),
            source: Source::Provider,
            current: 3,
            ..State::default()
        };
        state.set_tab(Tab::Exit);
        assert_eq!(state.tab, Tab::Exit);
        assert!(state.query.is_empty() && state.sort.is_none() && state.pending.is_none());
        assert_eq!(state.current, 0);
        assert_eq!(state.source, Source::Provider, "the source filter stays");
    }
}
