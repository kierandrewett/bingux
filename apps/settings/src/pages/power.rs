//! Power: battery state, power mode, screen blanking and locking, automatic
//! suspend and the power button action. Everything is read in the background
//! when the page opens and reloaded after each successful change.

use std::collections::BTreeMap;

use crate::backends;
use bingux_system::power::duration_text;
use bingux_ui::prelude::tr;
use bingux_ui::runtime::{optimistic, optimistic_then};
use bingux_ui::style::*;
use bingux_ui::theme::Tokens;
use freya::prelude::*;

use super::loading::{has_battery_hint, has_power_profiles_hint, veiled};
use crate::icons::Icon;
use crate::system::{self, CommandError, CommandResult, background};
use crate::ui::typography::{CAPTION, EMPHASIS};
use crate::ui::{
    Curve, Group, Overlays, PageHead, Series, Status, Unit, choice_row, focus_stop, icon,
    line_chart, page_column, ring, row, status, switch_row, use_overlays, use_tokens, vstack,
};

const SESSION: &str = "org.gnome.desktop.session";
const SCREENSAVER: &str = "org.gnome.desktop.screensaver";
const INTERFACE: &str = "org.gnome.desktop.interface";
const POWER_PLUGIN: &str = "org.gnome.settings-daemon.plugins.power";

/// Delays offered for automatic suspend, in seconds.
const SUSPEND_DELAYS: &[u32] = &[900, 1200, 1800, 2700, 3600, 5400, 7200];

#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
struct Battery {
    /// Charge as a fraction in `0..=1`, when UPower reports a percentage.
    fraction: Option<f64>,
    percentage: String,
    state: String,
    time: Option<(String, String)>,
    /// Charge over the last day as (Unix seconds, percent). Empty when UPower
    /// keeps no history for the battery.
    history: Vec<(f64, f64)>,
    /// Local offset from UTC in seconds, for the time axis.
    offset: i64,
    /// Full charge capacity against the design capacity, as `93%`. UPower
    /// reports `capacity` for most batteries; `None` hides the row.
    health: Option<String>,
}

#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
struct Profiles {
    choices: Vec<(String, String)>,
    active: String,
}

/// Automatic suspend for one power source: whether it is on and the delay in
/// seconds before it happens.
#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
struct Suspend {
    enabled: bool,
    delay: u32,
}

#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
struct Model {
    battery: Result<Option<Battery>, CommandError>,
    profiles: Result<Profiles, CommandError>,
    /// Whether the power profiles service is there to ask, checked off the UI thread.
    profiles_tool: bool,
    idle_delay: Result<u32, CommandError>,
    lock_enabled: Result<bool, CommandError>,
    lock_delay: Result<u32, CommandError>,
    /// `None` when the power plugin schema is missing: the row is hidden.
    power_button: Option<String>,
    /// `None` when the key is missing: the row is hidden.
    dim: Option<bool>,
    /// `None` when the key is missing: the row is hidden.
    show_percentage: Option<bool>,
    suspend_ac: Option<Suspend>,
    suspend_battery: Option<Suspend>,
}

/// Whether the power profiles service is there to ask (installed and on the
/// bus), as opposed to there and failing.
fn profiles_service_present() -> bool {
    !matches!(
        backends::power().and_then(|power| power.profiles()),
        Err(error) if error.kind == bingux_system::ErrorKind::Unavailable
    )
}

fn load() -> Model {
    Model {
        battery: battery(),
        profiles: profiles(),
        profiles_tool: profiles_service_present(),
        idle_delay: gsettings_u32(SESSION, "idle-delay"),
        lock_enabled: system::gsettings_get(SCREENSAVER, "lock-enabled")
            .map(|raw| raw.trim() == "true"),
        lock_delay: gsettings_u32(SCREENSAVER, "lock-delay"),
        power_button: system::gsettings_get(POWER_PLUGIN, "power-button-action")
            .ok()
            .map(|raw| system::unquote(&raw)),
        dim: system::gsettings_get(POWER_PLUGIN, "idle-dim")
            .ok()
            .map(|raw| raw.trim() == "true"),
        show_percentage: system::gsettings_get(INTERFACE, "show-battery-percentage")
            .ok()
            .map(|raw| raw.trim() == "true"),
        suspend_ac: suspend("ac"),
        suspend_battery: suspend("battery"),
    }
}

/// The shape of a loaded page with blank values, drawn under the veil while
/// the first load runs. Every row that a loaded page shows is already placed,
/// so the values fill in without anything moving.
fn placeholder() -> Model {
    let battery = if has_battery_hint() {
        Ok(Some(Battery {
            fraction: Some(0.0),
            percentage: "—".to_string(),
            state: "—".to_string(),
            time: Some((tr!("power-battery-time-empty"), "—".to_string())),
            history: Vec::new(),
            offset: 0,
            health: Some("—".to_string()),
        }))
    } else {
        Ok(None)
    };
    let mode = |name: &str| (name.to_string(), profile_label(name));
    let suspend = || Suspend {
        enabled: false,
        delay: 900,
    };
    // Cards when the power profiles service answers on this computer, the
    // notice when it does not: the same group the loaded page will show.
    let profiles_on = has_power_profiles_hint();
    Model {
        battery,
        profiles: if profiles_on {
            Ok(Profiles {
                choices: vec![mode("power-saver"), mode("balanced"), mode("performance")],
                active: "balanced".to_string(),
            })
        } else {
            Err(CommandError(String::new()))
        },
        profiles_tool: profiles_on,
        idle_delay: Ok(0),
        lock_enabled: Ok(false),
        lock_delay: Ok(0),
        power_button: Some("interactive".to_string()),
        dim: Some(false),
        show_percentage: Some(false),
        suspend_ac: Some(suspend()),
        suspend_battery: Some(suspend()),
    }
}

fn battery() -> Result<Option<Battery>, CommandError> {
    #[cfg(feature = "snapshot")]
    if let Some(fake) = fake_battery() {
        return Ok(Some(fake));
    }
    let power = backends::power().map_err(backends::command_error)?;
    let Some(info) = power.battery().map_err(backends::command_error)? else {
        return Ok(None);
    };
    // UPower keeps no history for some batteries and refuses the call.
    let history = power.charge_history(&info).unwrap_or_default();
    let time = info
        .time_to_full
        .map(|seconds| (tr!("power-battery-time-full"), duration_text(seconds)))
        .or_else(|| {
            info.time_to_empty
                .map(|seconds| (tr!("power-battery-time-empty"), duration_text(seconds)))
        });
    Ok(Some(Battery {
        fraction: Some(info.fraction()),
        percentage: format!("{:.0}%", info.percentage),
        state: battery_state(info.state.word()),
        time,
        history,
        offset: utc_offset(),
        health: info
            .capacity
            .map(|capacity| format!("{}%", capacity.round() as i64)),
    }))
}

/// The local offset from UTC in seconds, for the time axis.
fn utc_offset() -> i64 {
    bingux_system::power::utc_offset()
}

fn profiles() -> Result<Profiles, CommandError> {
    let found = backends::power()
        .and_then(|power| power.profiles())
        .map_err(backends::command_error)?;
    let choices = found
        .choices
        .into_iter()
        .filter(|name| !name.is_empty())
        .map(|name| {
            let label = profile_label(&name);
            (name, label)
        })
        .collect();
    Ok(Profiles {
        choices,
        active: found.active,
    })
}

fn profile_label(name: &str) -> String {
    match name {
        "performance" => tr!("power-profile-performance"),
        "balanced" => tr!("power-profile-balanced"),
        "power-saver" => tr!("power-profile-power-saver"),
        other => sentence(other),
    }
}

/// The plain sentence under each power mode.
fn profile_meaning(name: &str) -> String {
    match name {
        "power-saver" => tr!("power-profile-power-saver-meaning"),
        "balanced" => tr!("power-profile-balanced-meaning"),
        "performance" => tr!("power-profile-performance-meaning"),
        _ => String::new(),
    }
}

fn profile_icon(name: &str) -> Icon {
    match name {
        "power-saver" => Icon::PowerProfilePowerSaver,
        "performance" => Icon::PowerProfilePerformance,
        _ => Icon::PowerProfileBalanced,
    }
}

fn gsettings_u32(schema: &str, key: &str) -> Result<u32, CommandError> {
    let raw = system::gsettings_get(schema, key)?;
    raw.trim()
        .strip_prefix("uint32 ")
        .and_then(|number| number.parse().ok())
        .ok_or_else(|| CommandError(tr!("power-setting-read-error")))
}

/// Automatic suspend for `source` (`ac` or `battery`). Missing keys hide the
/// whole pair.
fn suspend(source: &str) -> Option<Suspend> {
    let kind =
        system::gsettings_get(POWER_PLUGIN, &format!("sleep-inactive-{source}-type")).ok()?;
    let delay =
        system::gsettings_get(POWER_PLUGIN, &format!("sleep-inactive-{source}-timeout")).ok()?;
    // int32 values print without a type prefix.
    let seconds: i64 = delay
        .trim()
        .strip_prefix("int32 ")
        .unwrap_or(delay.trim())
        .parse()
        .ok()?;
    Some(Suspend {
        enabled: system::unquote(&kind) == "suspend",
        delay: u32::try_from(seconds.max(0)).unwrap_or(0),
    })
}

/// Capitalise the first letter and turn dashes into spaces (`fully-charged`
/// becomes `Fully charged`).
fn sentence(value: &str) -> String {
    let text = value.replace('-', " ");
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => text,
    }
}

/// A battery state as a plain word. UPower reports `pending-charge` and
/// `pending-discharge` when the battery is waiting for a change in the charger.
fn battery_state(value: &str) -> String {
    match value {
        "pending-charge" => tr!("power-battery-waiting-to-charge"),
        "pending-discharge" => tr!("power-battery-waiting-to-discharge"),
        other => sentence(other),
    }
}

fn duration_label(seconds: u32) -> String {
    use bingux_ui::format::{Measure, TimeUnit, Width};
    let (count, unit) = if seconds % 60 == 0 {
        (seconds / 60, TimeUnit::Minute)
    } else {
        (seconds, TimeUnit::Second)
    };
    Measure::new(count, unit).width(Width::Long).format()
}

/// Timeout choices in seconds, with `zero` as the label for 0. A current
/// value outside the list is kept so the row still shows the real setting.
fn timeout_choices(values: &[u32], current: u32, zero: &str) -> Vec<(String, String)> {
    let label = |seconds: u32| {
        if seconds == 0 {
            zero.to_string()
        } else {
            duration_label(seconds)
        }
    };
    let mut options: Vec<(String, String)> = values
        .iter()
        .map(|&seconds| (seconds.to_string(), label(seconds)))
        .collect();
    if !values.contains(&current) {
        options.push((current.to_string(), label(current)));
    }
    options
}

/// The header line: the charge and its state, `Plugged in` without a battery,
/// and nothing while the battery cannot be read.
fn header_subtitle(battery: &Result<Option<Battery>, CommandError>) -> Option<String> {
    match battery {
        Ok(Some(battery)) if battery.percentage.is_empty() => Some(battery.state.to_lowercase()),
        Ok(Some(battery)) => Some(format!(
            "{}, {}",
            battery.percentage,
            battery.state.to_lowercase()
        )),
        Ok(None) => Some(tr!("power-plugged-in")),
        Err(_) => None,
    }
}

/// Choices shown at once, by key. A value here wins over the loaded one until
/// the page is left, as switches do.
type Picks = State<BTreeMap<String, String>>;

fn picked(picks: Picks, key: &str, loaded: &str) -> String {
    picks
        .read()
        .get(key)
        .cloned()
        .unwrap_or_else(|| loaded.to_string())
}

/// Loads the page again and saves the result for the next start.
fn refresh() -> Model {
    system::load_saved("power", load)
}

/// Show a choice at once and run its command in the background. A failure
/// reverts the choice and shows the error as a toast; success reloads the
/// model.
fn choose(
    picks: Picks,
    loaded: State<Option<Model>>,
    overlays: Overlays,
    key: &str,
    value: String,
    work: impl FnOnce() -> CommandResult + Send + 'static,
) {
    let previous = picks.read().clone();
    let mut next = previous.clone();
    next.insert(key.to_string(), value);
    optimistic_then(
        picks,
        Some(overlays),
        previous,
        next,
        move || work().map(|_| ()).map_err(|e| write_failed(&e.0)),
        move || background(loaded, refresh),
    );
}

/// The three power modes as cards with icons, side by side. A mode the
/// computer does not offer stays visible but cannot be chosen.
fn mode_group(
    loaded: State<Option<Model>>,
    picks: Picks,
    overlays: Overlays,
    profiles: &Profiles,
    tokens: &Tokens,
) -> Group {
    // Three cards in a row do not fit a phone: they stack, one per row.
    let mut cards = if is_compact() {
        rect().tw(tokens, &[flex_col(), w_full(), gap(S2)])
    } else {
        rect().tw(tokens, &[flex_row(), w_full(), gap(S2)])
    };
    let chosen = picked(picks, "profile", &profiles.active);
    for name in ["power-saver", "balanced", "performance"] {
        let offered = profiles.choices.iter().any(|(key, _)| key == name);
        let active = chosen == name;
        let key = name.to_string();
        cards = cards.child(ModeCard {
            name,
            offered,
            active,
            on_press: EventHandler::new(move |()| {
                if offered && !active {
                    let key = key.clone();
                    choose(picks, loaded, overlays, "profile", key.clone(), move || {
                        backends::power()
                            .and_then(|power| power.set_profile(&key))
                            .map(|()| String::new())
                            .map_err(backends::command_error)
                    });
                }
            }),
        });
    }
    Group::titled(&tr!("power-mode-group")).row(cards)
}

/// One power mode card. A component of its own: its focus stop is a hook, and
/// the page shows the cards only when the power profiles service answers.
struct ModeCard {
    name: &'static str,
    offered: bool,
    active: bool,
    on_press: EventHandler<()>,
}

impl PartialEq for ModeCard {
    fn eq(&self, _: &Self) -> bool {
        // The handler never compares equal, so the card is drawn again each time.
        false
    }
}

impl Component for ModeCard {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let (name, offered, active) = (self.name, self.offered, self.active);
        let state = if !offered {
            tr!("power-mode-unavailable")
        } else if active {
            tr!("power-mode-in-use")
        } else {
            String::new()
        };
        let mut card = rect()
            .tw(
                &tokens,
                &[
                    flex_col(),
                    if is_compact() { w_full() } else { w_flex() },
                    gap(S2),
                    items(Align::Center),
                    p(S3),
                    rounded(Radius::Card),
                    bg(Paint::Control),
                    border(Line::Ring(if active {
                        Paint::Accent
                    } else {
                        Paint::Control
                    })),
                ],
            )
            .child(icon(
                profile_icon(name),
                IconSize::Hero,
                Paint::Text.color(&tokens),
            ))
            .child(EMPHASIS.label(&tokens, profile_label(name)))
            .child(CAPTION.label(&tokens, profile_meaning(name)));
        if !state.is_empty() {
            card = card.child(CAPTION.label(&tokens, state));
        }
        focus_stop(
            card,
            profile_label(name),
            AccessibilityRole::Button,
            offered,
            Radius::Card,
            self.on_press.clone(),
        )
    }
}

/// A failed write: the raw text goes to the log and the person gets a sentence.
fn write_failed(raw: &str) -> String {
    eprintln!("power: {raw}");
    tr!("power-write-failed")
}

/// Switches shown at once: a value here wins over the loaded one until the
/// page is left, so a switch never waits on its command.
type Pending = State<BTreeMap<String, bool>>;

fn shown(pending: Pending, key: &str, loaded: bool) -> bool {
    pending.read().get(key).copied().unwrap_or(loaded)
}

/// Flip a switch at once and run its command in the background. A failure
/// reverts the switch and shows the error as a toast.
fn set_switch(
    pending: Pending,
    overlays: Overlays,
    key: &str,
    on: bool,
    work: impl FnOnce() -> CommandResult + Send + 'static,
) {
    let previous = pending.read().clone();
    let mut value = previous.clone();
    value.insert(key.to_string(), on);
    optimistic(pending, Some(overlays), previous, value, move || {
        work().map(|_| ()).map_err(|e| write_failed(&e.0))
    });
}

/// A switch for automatic suspend on one power source. The delay is nested
/// under the switch and shown only while the switch is on.
fn suspend_rows(
    loaded: State<Option<Model>>,
    overlays: Overlays,
    pending: Pending,
    picks: Picks,
    source: &'static str,
    title: String,
    state: &Suspend,
) -> Group {
    let key_type = format!("sleep-inactive-{source}-type");
    let key_timeout = format!("sleep-inactive-{source}-timeout");
    let pending_key = format!("suspend-{source}");
    let on = shown(pending, &pending_key, state.enabled);
    let toggle_key = key_type.clone();
    let toggle_pending_key = pending_key.clone();
    let delay_key = format!("suspend-delay-{source}");
    let delay = choice_row(
        tr!("power-suspend-after"),
        timeout_choices(SUSPEND_DELAYS, state.delay, &tr!("power-never")),
        &picked(picks, &delay_key, &state.delay.to_string()),
        move |key: String| {
            let key_timeout = key_timeout.clone();
            choose(
                picks,
                loaded,
                overlays,
                &delay_key,
                key.clone(),
                move || system::gsettings_set(POWER_PLUGIN, &key_timeout, &key),
            );
        },
    );
    let toggle = switch_row(tr!("power-suspend-when-inactive"), on, move |on: bool| {
        let value = if on { "'suspend'" } else { "'nothing'" };
        let key = toggle_key.clone();
        set_switch(pending, overlays, &toggle_pending_key, on, move || {
            system::gsettings_set(POWER_PLUGIN, &key, value)
        });
    })
    .nested(on, vec![delay.into()]);
    Group::titled(&title).row(toggle)
}

/// The charge as a centred ring with the state under the percentage, then the
/// time left. The ring is 120 px tall, so it sits in a block of its own
/// rather than inside a row, where it would overlap the rows around it.
/// A battery that reports no percentage gets plain rows instead.
fn battery_group(battery: &Battery) -> Group {
    let group = Group::titled(&tr!("power-battery-group"));
    let group = match battery.fraction {
        Some(fraction) => group.row(
            vstack(S2)
                .tw_layout(&[w_full(), items(Align::Center), py(S2)])
                .child(ring(fraction).caption(battery.state.clone()).label(tr!(
                    "power-battery-ring-label",
                    percentage = battery.percentage.as_str(),
                    state = battery.state.as_str()
                ))),
        ),
        None => group
            .row(
                row(tr!("power-battery-charge"))
                    .leading(Icon::BatteryLevel0)
                    .value(battery.percentage.clone()),
            )
            .row(row(tr!("power-battery-state")).value(battery.state.clone())),
    };
    let group = match &battery.time {
        Some((label, value)) => group.row(row(label.clone()).value(value.clone())),
        None => group,
    };
    match &battery.health {
        Some(health) => group.row(
            row(tr!("power-battery-health"))
                .leading(Icon::BatteryLevel100)
                .value(health.clone()),
        ),
        None => group,
    }
}

/// The charge over the last day as an area chart, or nothing when UPower
/// keeps no history for the battery.
fn history_group(battery: &Battery) -> Option<Group> {
    if battery.history.is_empty() {
        return None;
    }
    let chart = line_chart([Series::new(
        tr!("power-battery-charge"),
        battery.history.clone(),
    )])
    .y_unit(Unit::Percent)
    .x_unit(Unit::Clock {
        offset: battery.offset,
    })
    .curve(Curve::Monotone)
    .area()
    .label(tr!("power-battery-chart-a11y"));
    Some(Group::titled(&tr!("power-history-group")).content(chart))
}

/// Snapshot builds only: `BINGUX_SETTINGS_FAKE_BATTERY` swaps in a charging
/// battery with a day of history, for rendering on a machine without one.
#[cfg(feature = "snapshot")]
fn fake_battery() -> Option<Battery> {
    std::env::var_os("BINGUX_SETTINGS_FAKE_BATTERY")?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |elapsed| elapsed.as_secs_f64());
    let history = (0..=144)
        .map(|step| {
            let progress = f64::from(step) / 144.0;
            let ago = f64::from(144 - step) * 600.0;
            let percent = 22.0 + 42.0 * progress + 3.0 * (progress * 11.0).sin() * (1.0 - progress);
            (now - ago, percent)
        })
        .collect();
    Some(Battery {
        fraction: Some(0.64),
        percentage: "64%".to_string(),
        state: "Charging".to_string(),
        time: Some(("Time to full".to_string(), "1 hour 20 minutes".to_string())),
        history,
        offset: utc_offset(),
        health: Some("94%".to_string()),
    })
}

#[derive(PartialEq)]
pub struct PowerPage;

impl Component for PowerPage {
    fn render(&self) -> impl IntoElement {
        let loaded = system::use_cached_saved("power", load);
        let overlays = use_overlays();
        let tokens = use_tokens();
        let pending: Pending = use_state(BTreeMap::new);
        let picks: Picks = use_state(BTreeMap::new);
        let (model, loading) = match loaded.read().clone() {
            Some(model) => (model, false),
            None => (placeholder(), true),
        };
        // The head has its subtitle line from the first frame: the placeholder
        // has one as well, so the page below it does not move when data lands.
        let head = PageHead {
            subtitle: header_subtitle(&model.battery),
            ..PageHead::new()
        };

        let mut page = page_column().child(head);

        // Battery: no group on a machine without one.
        page = match model.battery.clone() {
            Ok(Some(battery)) => {
                let mut group = battery_group(&battery);
                if let Some(on) = model.show_percentage {
                    let on_now = shown(pending, "battery-percentage", on);
                    group = group.row(switch_row(
                        tr!("power-show-percentage"),
                        on_now,
                        move |on: bool| {
                            let value = if on { "true" } else { "false" };
                            set_switch(pending, overlays, "battery-percentage", on, move || {
                                system::gsettings_set(INTERFACE, "show-battery-percentage", value)
                            })
                        },
                    ));
                }
                let page = page.child(group);
                match history_group(&battery) {
                    Some(group) => page.child(group),
                    None => page,
                }
            }
            Ok(None) => page,
            Err(e) => page.child(Group::titled(&tr!("power-battery-group")).row(
                status(Status::Error(e.0)).action(&tr!("power-try-again"), move |_| {
                    background(loaded, refresh)
                }),
            )),
        };

        // Power mode
        page = match model.profiles.clone() {
            Ok(profiles) => page.child(mode_group(loaded, picks, overlays, &profiles, &tokens)),
            Err(_) if !model.profiles_tool => page.child(
                Group::titled(&tr!("power-mode-group"))
                    .row(status(Status::Info(tr!("power-modes-unavailable").into()))),
            ),
            Err(e) => page.child(Group::titled(&tr!("power-mode-group")).row(
                status(Status::Error(e.0)).action(&tr!("power-try-again"), move |_| {
                    background(loaded, refresh)
                }),
            )),
        };

        // Screen: blanking, locking and dimming
        let mut screen = Group::titled(&tr!("power-screen-group"));
        screen = match model.idle_delay.clone() {
            Ok(current) => screen.row(choice_row(
                tr!("power-blank-screen-after"),
                timeout_choices(
                    &[0, 60, 120, 300, 600, 900, 1800],
                    current,
                    &tr!("power-never"),
                ),
                &picked(picks, "idle-delay", &current.to_string()),
                move |key: String| {
                    choose(
                        picks,
                        loaded,
                        overlays,
                        "idle-delay",
                        key.clone(),
                        move || {
                            system::gsettings_set(SESSION, "idle-delay", &format!("uint32 {key}"))
                        },
                    );
                },
            )),
            Err(e) => screen.row(
                row(tr!("power-blank-screen-after"))
                    .subtitle(e.0)
                    .enabled(false),
            ),
        };
        if let Some(dim) = model.dim {
            let on = shown(pending, "dim", dim);
            screen = screen.row(switch_row(tr!("power-dim-screen"), on, move |on: bool| {
                let value = if on { "true" } else { "false" };
                set_switch(pending, overlays, "dim", on, move || {
                    system::gsettings_set(POWER_PLUGIN, "idle-dim", value)
                })
            }));
        }
        screen = match model.lock_enabled.clone() {
            Ok(enabled) => {
                let on = shown(pending, "lock", enabled);
                // The delay means nothing while the lock is off, so it is
                // nested under the switch and shown only while it is on.
                let delay = match model.lock_delay.clone() {
                    Ok(current) => choice_row(
                        tr!("power-lock-after"),
                        timeout_choices(
                            &[0, 5, 30, 60, 300, 900],
                            current,
                            &tr!("power-lock-immediately"),
                        ),
                        &picked(picks, "lock-delay", &current.to_string()),
                        move |key: String| {
                            choose(
                                picks,
                                loaded,
                                overlays,
                                "lock-delay",
                                key.clone(),
                                move || {
                                    system::gsettings_set(
                                        SCREENSAVER,
                                        "lock-delay",
                                        &format!("uint32 {key}"),
                                    )
                                },
                            );
                        },
                    )
                    .into(),
                    Err(e) => row(tr!("power-lock-after"))
                        .subtitle(e.0)
                        .enabled(false)
                        .into(),
                };
                screen.row(
                    switch_row(tr!("power-auto-lock"), on, move |on: bool| {
                        let value = if on { "true" } else { "false" };
                        set_switch(pending, overlays, "lock", on, move || {
                            system::gsettings_set(SCREENSAVER, "lock-enabled", value)
                        })
                    })
                    .nested(on, vec![delay]),
                )
            }
            Err(e) => screen.row(row(tr!("power-auto-lock")).subtitle(e.0).enabled(false)),
        };
        page = page.child(screen);

        // Automatic suspend, one group per power source, only when the keys exist.
        if let Some(state) = &model.suspend_ac {
            page = page.child(suspend_rows(
                loaded,
                overlays,
                pending,
                picks,
                "ac",
                tr!("power-when-plugged-in"),
                state,
            ));
        }
        if let Some(state) = &model.suspend_battery {
            page = page.child(suspend_rows(
                loaded,
                overlays,
                pending,
                picks,
                "battery",
                tr!("power-on-battery"),
                state,
            ));
        }

        // Power button, only when the schema exists
        if let Some(current) = model.power_button.clone() {
            let mut options: Vec<(String, String)> = [
                ("nothing", tr!("power-button-nothing")),
                ("suspend", tr!("power-button-suspend")),
                ("hibernate", tr!("power-button-hibernate")),
                ("interactive", tr!("power-button-interactive")),
                ("shutdown", tr!("power-button-shutdown")),
            ]
            .into_iter()
            .map(|(key, label)| (key.to_string(), label.to_string()))
            .collect();
            if !options.iter().any(|(key, _)| *key == current) {
                options.push((current.clone(), sentence(&current)));
            }
            page = page.child(Group::titled(&tr!("power-button-group")).row(choice_row(
                tr!("power-when-pressed"),
                options,
                &picked(picks, "power-button", &current),
                move |key: String| {
                    choose(
                        picks,
                        loaded,
                        overlays,
                        "power-button",
                        key.clone(),
                        move || {
                            system::gsettings_set(
                                POWER_PLUGIN,
                                "power-button-action",
                                &format!("'{key}'"),
                            )
                        },
                    );
                },
            )));
        }

        veiled(page, loading)
    }
}

/// Start loading this page's data before it is opened.
pub fn prefetch() {
    system::prefetch_saved("power", load);
}
