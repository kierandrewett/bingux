//! Waiting for an activation to end, and saying why it failed in `nmcli`'s
//! words.

use std::time::{Duration, Instant};

use futures_lite::StreamExt;
use futures_lite::future::or;
use zbus::message::Type as MessageType;
use zbus::{MatchRule, MessageStream};

use super::{NetworkManager, ROOT, SERVICE};
use crate::{Error, ErrorKind, Result};

const ACTIVE: &str = "org.freedesktop.NetworkManager.Connection.Active";
const DEVICE: &str = "org.freedesktop.NetworkManager.Device";

/// `NMActiveConnectionStateReason`, in the sentences `nmcli` prints.
fn active_reason(reason: u32) -> &'static str {
    match reason {
        1 => "No reason given",
        2 => "The user was disconnected",
        3 => "The device was disconnected",
        4 => "The service providing the VPN connection was stopped",
        5 => "The IP config was invalid",
        6 => "The connection attempt timed out",
        7 => "The service did not start in time",
        8 => "The service failed to start",
        9 => "No secrets were provided",
        10 => "Login failed",
        11 => "The connection was removed",
        12 => "A dependency of the connection failed",
        13 => "Could not create a software link",
        14 => "The device disappeared",
        _ => "Unknown reason",
    }
}

/// `NMDeviceStateReason`, for the reasons a Wi-Fi or wired join fails with.
fn device_reason(reason: u32) -> &'static str {
    match reason {
        1 => "Unknown error",
        4 => "Configuration failed",
        5 => "IP configuration was unavailable",
        6 => "IP configuration expired",
        7 => "Secrets were required, but not provided",
        8 => "802.1X supplicant disconnected",
        9 => "802.1X supplicant configuration failed",
        10 => "802.1X supplicant failed",
        11 => "802.1X supplicant took too long to authenticate",
        12 => "PPP service failed to start",
        15 => "DHCP client failed to start",
        16 => "DHCP client error",
        17 => "DHCP client failed",
        36 => "The Wi-Fi network could not be found",
        _ => "Unknown reason",
    }
}

impl NetworkManager {
    /// Start listening for state changes. Call it before the call that
    /// starts an activation, so no change is missed.
    pub(crate) fn activation_stream(&self) -> Result<MessageStream> {
        let rule = MatchRule::builder()
            .msg_type(MessageType::Signal)
            .sender(SERVICE)?
            .path_namespace(ROOT)?
            .build();
        let connection: zbus::Connection = self.bus.connection().clone().into();
        Ok(async_io::block_on(MessageStream::for_match_rule(
            rule,
            &connection,
            Some(4096),
        ))?)
    }

    /// Wait until the active connection at `active` is up. A failure carries
    /// `Connection activation failed: (n) reason.`.
    pub(crate) fn wait_activated(
        &self,
        mut stream: MessageStream,
        active: &str,
        timeout: Duration,
    ) -> Result<()> {
        let start = Instant::now();
        let mut device_failure: Option<u32> = None;
        // The change may have happened before the first signal is read.
        if self
            .bus
            .get_property::<u32>(SERVICE, active, ACTIVE, "State")
            .is_ok_and(|state| state == 2)
        {
            return Ok(());
        }
        loop {
            let remaining = timeout.saturating_sub(start.elapsed());
            let next = async_io::block_on(or(async { Some(stream.next().await) }, async {
                async_io::Timer::after(remaining).await;
                None
            }));
            let Some(Some(Ok(message))) = next else {
                return Err(Error::new(
                    ErrorKind::Timeout,
                    format!("Timeout expired ({} seconds)", timeout.as_secs()),
                ));
            };
            let header = message.header();
            let (Some(interface), Some(member), Some(path)) =
                (header.interface(), header.member(), header.path())
            else {
                continue;
            };
            if member.as_str() != "StateChanged" {
                continue;
            }
            if interface.as_str() == DEVICE {
                if let Ok((new, _old, reason)) = message.body().deserialize::<(u32, u32, u32)>() {
                    if matches!(new, 60 | 120) && reason != 0 && reason != 1 {
                        device_failure = Some(reason);
                    }
                }
            } else if interface.as_str() == ACTIVE && path.as_str() == active {
                let Ok((state, reason)) = message.body().deserialize::<(u32, u32)>() else {
                    continue;
                };
                match state {
                    2 => return Ok(()),
                    4 => {
                        let (number, text) = match (device_failure, reason) {
                            (Some(reason), 3 | 0 | 1) => (reason, device_reason(reason)),
                            _ => (reason, active_reason(reason)),
                        };
                        return Err(Error::failed(format!(
                            "Connection activation failed: ({number}) {text}."
                        )));
                    }
                    _ => {}
                }
            }
        }
    }

    /// Wait until the active connection at `active` is gone.
    pub(crate) fn wait_gone(&self, active: &str, timeout: Duration) -> Result<()> {
        let start = Instant::now();
        loop {
            let gone = match self.actives() {
                Ok(actives) => !actives.iter().any(|a| a.path == active && a.state != 4),
                Err(error) => return Err(error),
            };
            if gone {
                return Ok(());
            }
            if start.elapsed() >= timeout {
                return Err(Error::new(
                    ErrorKind::Timeout,
                    format!("Timeout expired ({} seconds)", timeout.as_secs()),
                ));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}
