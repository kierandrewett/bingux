//! What every Network screen shares: one snapshot of NetworkManager (radios,
//! devices, VPN profiles, connectivity) that is read together and refreshed
//! every few seconds, the `nmcli` helpers, and the optimistic switch state.
//!
//! Screens read [`use_overview`] for the facts a row shows. A screen that needs
//! more (a Wi-Fi scan, one profile's settings) loads that itself.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use freya::prelude::*;

use crate::backends;
use crate::icons::{self, Icon};
use crate::system::{self, CommandError, background_then};
use crate::ui::{Overlays, Tokens, Window, centered_caption, heading, use_overlays, use_window};
use bingux_ui::prelude::{Router, tr, use_router};
use bingux_ui::style::*;

pub const QUICK: Duration = Duration::from_secs(5);
pub const CONNECT: Duration = Duration::from_secs(60);
/// How often the overview is read again while a Network screen is open.
const POLL: Duration = Duration::from_secs(5);

/// Run `nmcli` with `args`. A snapshot build running a fake network changes nothing: the fake
/// devices and profiles share names with real ones, so a command that connects, disconnects,
/// adds, changes or deletes is not run.
pub fn nmcli(args: &[&str], timeout: Duration) -> Result<String, CommandError> {
    #[cfg(feature = "snapshot")]
    if fake_scenario().is_some()
        && args.iter().any(|arg| {
            matches!(
                *arg,
                "connect"
                    | "disconnect"
                    | "up"
                    | "down"
                    | "delete"
                    | "add"
                    | "modify"
                    | "reapply"
                    | "clone"
                    | "import"
            )
        })
    {
        return Ok(String::new());
    }
    system::run("nmcli", args, timeout)
}

/// Split one `nmcli -t` line on its unescaped colons, undoing `\:` and `\\`.
pub fn split_terse(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut current = String::new();
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                if let Some(next) = chars.next() {
                    current.push(next);
                }
            }
            ':' => fields.push(std::mem::take(&mut current)),
            other => current.push(other),
        }
    }
    fields.push(current);
    fields
}

/// One terse value with `\:` and `\\` undone.
pub fn unescape(value: &str) -> String {
    split_terse(value).join(":")
}

pub fn capitalise(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

pub use bingux_system::network::{Device, DeviceKind, Overview, Vpn, VpnKind};

/// Turn airplane mode on or off. `rfkill`, not `nmcli radio all`: it blocks
/// and unblocks every radio the kernel knows about, which is what airplane
/// mode means.
pub fn set_airplane_mode(on: bool) -> Result<(), CommandError> {
    #[cfg(feature = "snapshot")]
    if std::env::var_os("BINGUX_SETTINGS_FAKE_AIRPLANE").is_some() || fake_scenario().is_some() {
        return Ok(());
    }
    bingux_system::network::set_airplane_mode(
        std::path::Path::new(bingux_system::network::RFKILL_DEVICE),
        on,
    )
    .map_err(|error| {
        CommandError(super::plain(
            &error.message,
            &if on {
                tr!("network-airplane-on-failed")
            } else {
                tr!("network-airplane-off-failed")
            },
        ))
    })
}

/// Turn the Wi-Fi radio on or off.
pub fn set_wifi_radio(on: bool) -> Result<(), CommandError> {
    #[cfg(feature = "snapshot")]
    if fake_scenario().is_some() || std::env::var_os("BINGUX_SETTINGS_FAKE_WIFI").is_some() {
        return Ok(());
    }
    backends::network()
        .and_then(|network| network.set_wifi_enabled(on))
        .map_err(|error| {
            CommandError(super::plain(
                &error.message,
                &if on {
                    tr!("network-wifi-on-failed")
                } else {
                    tr!("network-wifi-off-failed")
                },
            ))
        })
}

/// A snapshot build can stand in a whole network with
/// `BINGUX_SETTINGS_FAKE_NETWORK=<scenario>`: `online` (Wi-Fi connected, one
/// wired device connected, one VPN up), `wifi-off`, `airplane`, `no-wifi`,
/// `wifi-only`, `offline`, `portal` or `modem` (online plus a mobile modem). Nothing is read
/// from `nmcli`.
#[cfg(feature = "snapshot")]
pub fn fake_scenario() -> Option<String> {
    std::env::var("BINGUX_SETTINGS_FAKE_NETWORK").ok()
}

#[cfg(not(feature = "snapshot"))]
pub fn fake_scenario() -> Option<String> {
    None
}

#[cfg(feature = "snapshot")]
fn fake_overview(scenario: &str) -> Overview {
    let device = |name: &str, kind, connection: &str, ip: &str| Device {
        name: name.into(),
        kind,
        state: if connection.is_empty() {
            "disconnected".into()
        } else {
            "connected".into()
        },
        connection: connection.into(),
        uuid: if connection.is_empty() {
            String::new()
        } else {
            format!("00000000-0000-4000-8000-{:012}", name.len())
        },
        hwaddr: "3C:52:82:11:9A:F0".into(),
        speed: (kind == DeviceKind::Ethernet).then_some(1000),
        carrier: true,
        mtu: Some(1500),
        ipv4: if ip.is_empty() {
            Vec::new()
        } else {
            vec![format!("{ip}/24")]
        },
        ipv6: if ip.is_empty() {
            Vec::new()
        } else {
            vec!["fe80::31cc:ca7d:dd41:b7a5/64".into()]
        },
        gateway4: if ip.is_empty() {
            String::new()
        } else {
            "192.168.0.1".into()
        },
        gateway6: String::new(),
        dns: if ip.is_empty() {
            Vec::new()
        } else {
            vec!["1.1.1.1".into(), "9.9.9.9".into()]
        },
    };
    let wifi_on = !matches!(scenario, "wifi-off" | "airplane" | "no-wifi");
    let wired_up = !matches!(scenario, "offline" | "airplane" | "wifi-only");
    let mut devices = Vec::new();
    if scenario != "no-wifi" {
        let joined = wifi_on && scenario != "offline";
        devices.push(device(
            "wlo1",
            DeviceKind::Wifi,
            if joined { "Home" } else { "" },
            if joined { "192.168.0.41" } else { "" },
        ));
    }
    devices.push(device(
        "enp42s0",
        DeviceKind::Ethernet,
        if wired_up { "Wired connection 1" } else { "" },
        if wired_up { "192.168.0.72" } else { "" },
    ));
    // Two adapters with no cable and nothing set up, to see them folded away.
    if std::env::var("BINGUX_SETTINGS_FAKE_WIRED").as_deref() == Ok("many") {
        for name in ["enp3s0", "enp4s0"] {
            let mut spare = device(name, DeviceKind::Ethernet, "", "");
            spare.state = "unavailable".into();
            spare.carrier = false;
            spare.speed = None;
            devices.push(spare);
        }
    }
    if scenario == "modem" {
        devices.push(device("wwan0", DeviceKind::Modem, "Vodafone", "10.64.12.7"));
    }
    if !matches!(scenario, "offline" | "airplane") {
        devices.push(device(
            "wg0",
            DeviceKind::WireGuard,
            "Work WireGuard",
            "10.8.0.2",
        ));
    }
    let vpn = |name: &str, kind: VpnKind, active: bool| Vpn {
        name: name.into(),
        uuid: format!("11111111-1111-4111-8111-{:012}", name.len()),
        kind,
        active,
        activating: false,
        device: if active { "wg0".into() } else { String::new() },
        autoconnect: false,
    };
    let offline = matches!(scenario, "offline" | "airplane");
    Overview {
        state: if offline { "disconnected" } else { "connected" }.into(),
        connectivity: match scenario {
            "offline" | "airplane" => "none",
            "portal" => "portal",
            _ => "full",
        }
        .into(),
        wifi_hw: if scenario == "no-wifi" {
            "missing"
        } else {
            "enabled"
        }
        .into(),
        wifi_on,
        wwan_hw: if scenario == "modem" {
            "enabled"
        } else {
            "missing"
        }
        .into(),
        wwan_on: scenario == "modem",
        airplane: scenario == "airplane",
        devices,
        vpns: vec![
            vpn("Work WireGuard", VpnKind::WireGuard, !offline),
            vpn(
                "Office OpenVPN",
                VpnKind::Plugin("org.freedesktop.NetworkManager.openvpn".into()),
                false,
            ),
        ],
    }
}

/// Read the overview. A failure means NetworkManager could not be asked.
pub fn load_overview() -> Result<Overview, CommandError> {
    #[cfg(feature = "snapshot")]
    if let Some(scenario) = fake_scenario() {
        return Ok(fake_overview(&scenario));
    }
    backends::network()
        .and_then(|network| network.overview())
        .map_err(|error| {
            eprintln!(
                "bingux-settings: reading NetworkManager failed: {}",
                error.message
            );
            CommandError(tr!("network-status-error-read"))
        })
}

/// Milliseconds since the epoch of the last finished overview read, so
/// several open screens do not each read it on every tick.
static LAST_READ: AtomicU64 = AtomicU64::new(0);

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0)
}

/// Read the overview again now, and store it for every screen.
pub fn reload_overview(state: State<Option<Result<Overview, CommandError>>>) {
    background_then(
        || system::load_persistent("network-overview", load_overview),
        move |loaded| {
            LAST_READ.store(now_ms(), Ordering::SeqCst);
            let mut state = state;
            state.set_if_modified(Some(loaded));
        },
    );
}

/// The shared overview, as the last good value at once and refreshed every
/// few seconds while a screen that calls this is open. Call from `render`.
pub fn use_overview() -> State<Option<Result<Overview, CommandError>>> {
    use_hook(|| {
        let state = system::cached_persistent::<Overview, CommandError>("network-overview");
        // A subpage mounting while it slides in shows what the page has and
        // reads again only when that is a few seconds old: every screen of the
        // Network pages calls this, and each would otherwise start its own
        // read of every `nmcli` view at the start of the slide.
        if now_ms().saturating_sub(LAST_READ.load(Ordering::SeqCst)) >= 4000 {
            reload_overview(state);
        }
        let focus = system::window_focus();
        spawn(async move {
            loop {
                timer(POLL).await;
                if *focus.peek()
                    && now_ms().saturating_sub(LAST_READ.load(Ordering::SeqCst)) >= 4000
                {
                    reload_overview(state);
                }
            }
        });
        state
    })
}

/// Start loading the overview before the page is opened.
pub fn prefetch() {
    system::prefetch_persistent("network-overview", load_overview);
}

/// What a row on the Network page needs to act: the router, the toast and
/// popup surfaces, and the shared overview to reload after a change. Copy, so
/// every event handler owns one.
#[derive(Clone, Copy)]
pub struct NetCtx {
    pub router: Router,
    pub overlays: Overlays,
    pub window: Window,
    pub overview: State<Option<Result<Overview, CommandError>>>,
}

impl PartialEq for NetCtx {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl NetCtx {
    /// Read the overview again now.
    pub fn reload(self) {
        reload_overview(self.overview);
    }
}

/// The context for this screen. Call from `render`.
pub fn use_net_ctx() -> NetCtx {
    NetCtx {
        router: use_router(),
        overlays: use_overlays(),
        window: use_window(),
        overview: use_overview(),
    }
}

/// Pending values for switches that are changing, by key (`wired:enp3s0`,
/// `vpn:Home`). Pages and their subpages share it, so a change shows the
/// same everywhere at once.
pub fn pending() -> State<Vec<(String, bool)>> {
    thread_local! {
        static PENDING: State<Vec<(String, bool)>> = State::create_global(Vec::new());
    }
    PENDING.with(|pending| *pending)
}

/// The value a change has set for `key`, while it is in flight.
pub fn pending_for(key: &str) -> Option<bool> {
    pending()
        .read()
        .iter()
        .find(|(other, _)| other == key)
        .map(|(_, on)| *on)
}

/// Show `on` for `key` at once and run `command` in the background. On
/// success the overview is read again, and that read drops the pending value.
/// A failure puts the old value back and shows the error.
pub fn toggle_link(
    ctx: NetCtx,
    key: String,
    on: bool,
    command: impl FnOnce() -> Result<(), CommandError> + Send + 'static,
) {
    let shown = pending();
    let previous = shown.read().clone();
    let mut value = previous.clone();
    value.retain(|(other, _)| *other != key);
    value.push((key.clone(), on));
    bingux_ui::runtime::optimistic_then(
        shown,
        Some(ctx.overlays),
        previous,
        value,
        command,
        move || {
            background_then(
                || system::load_persistent("network-overview", load_overview),
                move |loaded| {
                    LAST_READ.store(now_ms(), Ordering::SeqCst);
                    let mut overview = ctx.overview;
                    overview.set(Some(loaded));
                    let mut shown = shown;
                    let mut list = shown.read().clone();
                    list.retain(|(other, _)| *other != key);
                    shown.set(list);
                },
            );
        },
    );
}

/// The icon, title and state at the top of a screen.
pub fn hero(tokens: Tokens, icon: Icon, title: String, state: String) -> Element {
    rect()
        .tw(&tokens, &[w_full(), items(Align::Center), gap(S2), py(S2)])
        .child(icons::icon(
            icon,
            IconSize::Hero,
            Paint::Text.color(&tokens),
        ))
        .child(heading(title))
        .child(centered_caption(state))
        .into()
}
