//! One error type for every backend.
//!
//! The message keeps the service's own words, D-Bus error name included
//! (`org.bluez.Error.InProgress: Operation already in progress`). A person
//! never reads it as it is: Settings and the shell map the kind, or look for
//! a name in the message, and write their own sentence.

use std::fmt;

/// What went wrong, for a caller that must tell the cases apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ErrorKind {
    /// The service is not on the bus, or the program is not installed.
    Unavailable,
    /// The service refused: polkit, a read-only setting, a missing right.
    Denied,
    /// The service did not answer in time.
    Timeout,
    /// The thing asked for does not exist (a profile, a device, a property).
    NotFound,
    /// The request was malformed or a reply was not what the protocol says.
    Invalid,
    /// The service tried and failed.
    Failed,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Error {
    pub kind: ErrorKind,
    pub message: String,
}

pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }

    pub fn failed(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Failed, message)
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Invalid, message)
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::NotFound, message)
    }

    pub fn unavailable(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Unavailable, message)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}

impl From<zbus::Error> for Error {
    fn from(error: zbus::Error) -> Self {
        match error {
            zbus::Error::MethodError(name, description, _) => {
                let text = description.unwrap_or_default();
                Self::new(kind_of(name.as_str()), format!("{name}: {text}"))
            }
            // A reply named by `zbus::fdo::Error` (AccessDenied, ServiceUnknown, ...).
            zbus::Error::FDO(reply) => {
                use zbus::DBusError;
                let name = reply.name();
                let text = reply.description().unwrap_or_default();
                Self::new(kind_of(name.as_str()), format!("{name}: {text}"))
            }
            zbus::Error::InputOutput(io) => Self::unavailable(format!("D-Bus: {io}")),
            zbus::Error::Address(text) => Self::unavailable(format!("D-Bus: {text}")),
            zbus::Error::IncorrectType
            | zbus::Error::SignatureMismatch(..)
            | zbus::Error::ExcessData
            | zbus::Error::InvalidField
            | zbus::Error::InvalidReply => {
                Self::invalid(format!("unexpected D-Bus value: {error}"))
            }
            other => Self::failed(format!("D-Bus: {other}")),
        }
    }
}

/// What a D-Bus error name means for a caller.
fn kind_of(name: &str) -> ErrorKind {
    match name {
        "org.freedesktop.DBus.Error.ServiceUnknown"
        | "org.freedesktop.DBus.Error.NameHasNoOwner"
        | "org.freedesktop.DBus.Error.Disconnected"
        | "org.freedesktop.DBus.Error.NoServer" => ErrorKind::Unavailable,
        "org.freedesktop.DBus.Error.AccessDenied"
        | "org.freedesktop.DBus.Error.AuthFailed"
        | "org.freedesktop.PolicyKit1.Error.NotAuthorized"
        | "org.freedesktop.NetworkManager.PermissionDenied" => ErrorKind::Denied,
        "org.freedesktop.DBus.Error.NoReply" | "org.freedesktop.DBus.Error.Timeout" => {
            ErrorKind::Timeout
        }
        "org.freedesktop.DBus.Error.UnknownObject"
        | "org.freedesktop.DBus.Error.UnknownMethod"
        | "org.freedesktop.DBus.Error.UnknownProperty"
        | "org.freedesktop.DBus.Error.UnknownInterface"
        | "org.bluez.Error.DoesNotExist"
        | "org.bluez.Error.NotAvailable"
        | "org.freedesktop.NetworkManager.Settings.InvalidConnection" => ErrorKind::NotFound,
        "org.freedesktop.DBus.Error.InvalidArgs" => ErrorKind::Invalid,
        _ => ErrorKind::Failed,
    }
}

impl From<zbus::fdo::Error> for Error {
    fn from(error: zbus::fdo::Error) -> Self {
        zbus::Error::from(error).into()
    }
}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        let kind = match error.kind() {
            std::io::ErrorKind::NotFound => ErrorKind::Unavailable,
            std::io::ErrorKind::PermissionDenied => ErrorKind::Denied,
            std::io::ErrorKind::TimedOut => ErrorKind::Timeout,
            _ => ErrorKind::Failed,
        };
        Self::new(kind, error.to_string())
    }
}
