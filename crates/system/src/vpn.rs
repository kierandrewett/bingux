//! VPN: the connection settings NetworkManager keeps for a profile (WireGuard
//! peers among them), and the VPN providers that have a program of their own
//! (Mullvad and Tailscale) next to the NetworkManager profiles.
//!
//! Bringing a NetworkManager profile up or down is [`crate::network`]; this
//! module is the rest of what the control centre and Settings do with VPNs.

mod external;
mod settings;

pub use external::*;
pub use settings::*;
