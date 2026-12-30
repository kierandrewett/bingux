//! A connection profile's settings, read and written whole.
//!
//! `nmcli` 1.54 cannot read or write a WireGuard profile's peers: its
//! `wireguard` setting lists no `peers` property. NetworkManager has them, as
//! the `peers` property of the `wireguard` setting, reachable with
//! `Settings.Connection.GetSettings`, `GetSecrets` and `Update`.
//!
//! Settings are exchanged as JSON shaped as `busctl --json=short` prints
//! D-Bus values: arrays and structs as arrays, dictionaries as objects,
//! variants as `{"type": "<signature>", "data": ...}`. A dictionary read with
//! [`get_settings`] is written back with [`update`], with only the peers
//! changed.

use std::collections::HashMap;

use serde_json::{Map, Number, Value as Json};
use zbus::wire::StructureBuilder;
use zbus::{Array, Dict, ObjectPath, OwnedObjectPath, OwnedVariant, Signature, Variant};

use crate::{Bus, Error, Result};

const SERVICE: &str = "org.freedesktop.NetworkManager";
const SETTINGS_PATH: &str = "/org/freedesktop/NetworkManager/Settings";
const CONNECTION: &str = "org.freedesktop.NetworkManager.Settings.Connection";

/// The settings of NetworkManager profiles.
#[derive(Clone, Debug)]
pub struct ConnectionSettings {
    bus: Bus,
}

impl ConnectionSettings {
    pub fn system() -> Result<Self> {
        Ok(Self::new(Bus::system()?))
    }

    pub fn new(bus: Bus) -> Self {
        Self { bus }
    }

    /// The D-Bus object path of the connection with this UUID.
    pub fn connection_path(&self, uuid: &str) -> Result<String> {
        let path: OwnedObjectPath = self.bus.call(
            SERVICE,
            SETTINGS_PATH,
            "org.freedesktop.NetworkManager.Settings",
            "GetConnectionByUuid",
            &(uuid,),
        )?;
        Ok(path.to_string())
    }

    /// All settings of the connection at `path`, without secrets.
    pub fn get_settings(&self, path: &str) -> Result<Json> {
        let settings: HashMap<String, HashMap<String, OwnedVariant>> =
            self.bus
                .call(SERVICE, path, CONNECTION, "GetSettings", &())?;
        settings_to_json(&settings)
    }

    /// The secrets of one setting (`wireguard`) of the connection at `path`.
    pub fn get_secrets(&self, path: &str, setting: &str) -> Result<Json> {
        let secrets: HashMap<String, HashMap<String, OwnedVariant>> =
            self.bus
                .call(SERVICE, path, CONNECTION, "GetSecrets", &(setting,))?;
        settings_to_json(&secrets)
    }

    /// Replace the connection at `path` with `settings` and save it. Secrets
    /// that `settings` leaves out are kept by NetworkManager.
    pub fn update(&self, path: &str, settings: &Json) -> Result<()> {
        let invalid = || Error::invalid("settings do not have the shape a{sa{sv}}");
        let mut body: HashMap<String, HashMap<String, Variant<'static>>> = HashMap::new();
        for (name, keys) in settings.as_object().ok_or_else(invalid)? {
            let mut section = HashMap::new();
            for (key, variant) in keys.as_object().ok_or_else(invalid)? {
                let signature = variant
                    .get("type")
                    .and_then(Json::as_str)
                    .ok_or_else(invalid)?;
                let data = variant.get("data").ok_or_else(invalid)?;
                section.insert(key.clone(), from_json(signature, data)?);
            }
            body.insert(name.clone(), section);
        }
        self.bus
            .call_unit(SERVICE, path, CONNECTION, "Update", &(body,))
    }
}

fn settings_to_json(settings: &HashMap<String, HashMap<String, OwnedVariant>>) -> Result<Json> {
    let mut sections = Map::new();
    for (name, section) in settings {
        let mut keys = Map::new();
        for (key, value) in section {
            keys.insert(key.clone(), variant_json(value));
        }
        sections.insert(name.clone(), Json::Object(keys));
    }
    Ok(Json::Object(sections))
}

/// A variant as `busctl` prints it.
fn variant_json(value: &Variant<'_>) -> Json {
    let mut object = Map::new();
    object.insert(
        "type".into(),
        Json::String(value.value_signature().to_string()),
    );
    object.insert("data".into(), to_json(value));
    Json::Object(object)
}

fn to_json(value: &Variant<'_>) -> Json {
    let number = |n: f64| Number::from_f64(n).map_or(Json::Null, Json::Number);
    match value {
        Variant::U8(v) => Json::from(*v),
        Variant::Bool(v) => Json::Bool(*v),
        Variant::I16(v) => Json::from(*v),
        Variant::U16(v) => Json::from(*v),
        Variant::I32(v) => Json::from(*v),
        Variant::U32(v) => Json::from(*v),
        Variant::I64(v) => Json::from(*v),
        Variant::U64(v) => Json::from(*v),
        Variant::F64(v) => number(*v),
        Variant::Str(v) => Json::String(v.to_string()),
        Variant::Signature(v) => Json::String(v.to_string()),
        Variant::ObjectPath(v) => Json::String(v.to_string()),
        Variant::Variant(inner) => variant_json(inner),
        Variant::Array(array) => Json::Array(array.iter().map(to_json).collect()),
        Variant::Dict(dict) => {
            let mut object = Map::new();
            for (key, value) in dict.iter() {
                let key = match key {
                    Variant::Str(text) => text.to_string(),
                    other => to_json(other).to_string(),
                };
                object.insert(key, to_json(value));
            }
            Json::Object(object)
        }
        Variant::Structure(structure) => {
            Json::Array(structure.fields().iter().map(to_json).collect())
        }
        _ => Json::Null,
    }
}

/// The first complete type in `signature` and what follows it.
fn split_type(signature: &str) -> Result<(&str, &str)> {
    let bad = || Error::invalid(format!("unsupported D-Bus type {signature:?}"));
    let first = signature.chars().next().ok_or_else(bad)?;
    match first {
        'a' => {
            let (_, rest) = split_type(&signature[1..])?;
            Ok(signature.split_at(signature.len() - rest.len()))
        }
        '(' | '{' => {
            let mut depth = 0;
            for (index, c) in signature.char_indices() {
                match c {
                    '(' | '{' => depth += 1,
                    ')' | '}' => {
                        depth -= 1;
                        if depth == 0 {
                            return Ok(signature.split_at(index + 1));
                        }
                    }
                    _ => {}
                }
            }
            Err(bad())
        }
        _ => Ok(signature.split_at(1)),
    }
}

fn parse_signature(text: &str) -> Result<Signature> {
    text.parse::<Signature>()
        .map_err(|error| Error::invalid(format!("bad D-Bus type {text:?}: {error}")))
}

/// The D-Bus value of type `signature` that the busctl-shaped `json` stands for.
fn from_json(signature: &str, json: &Json) -> Result<Variant<'static>> {
    let mismatch = || {
        Error::invalid(format!(
            "a value does not match its D-Bus type {signature:?}"
        ))
    };
    let integer = || json.as_i64().ok_or_else(mismatch);
    let unsigned = || json.as_u64().ok_or_else(mismatch);
    let first = signature.chars().next().ok_or_else(mismatch)?;
    Ok(match first {
        's' => Variant::from(json.as_str().ok_or_else(mismatch)?.to_string()),
        'o' => Variant::from(
            ObjectPath::try_from(json.as_str().ok_or_else(mismatch)?.to_string())
                .map_err(|_| mismatch())?,
        ),
        'g' => Variant::from(parse_signature(json.as_str().ok_or_else(mismatch)?)?),
        'b' => Variant::from(json.as_bool().ok_or_else(mismatch)?),
        'y' => Variant::from(u8::try_from(unsigned()?).map_err(|_| mismatch())?),
        'n' => Variant::from(i16::try_from(integer()?).map_err(|_| mismatch())?),
        'q' => Variant::from(u16::try_from(unsigned()?).map_err(|_| mismatch())?),
        'i' => Variant::from(i32::try_from(integer()?).map_err(|_| mismatch())?),
        'u' => Variant::from(u32::try_from(unsigned()?).map_err(|_| mismatch())?),
        'x' => Variant::from(integer()?),
        't' => Variant::from(unsigned()?),
        'd' => Variant::from(json.as_f64().ok_or_else(mismatch)?),
        'v' => {
            let inner = json
                .get("type")
                .and_then(Json::as_str)
                .ok_or_else(mismatch)?;
            let data = json.get("data").ok_or_else(mismatch)?;
            Variant::Variant(Box::new(from_json(inner, data)?))
        }
        'a' if signature.starts_with("a{") => {
            let body = &signature[2..signature.len() - 1];
            let (key, value_type) = split_type(body)?;
            if key != "s" {
                return Err(Error::invalid(format!(
                    "unsupported dictionary key {key:?}"
                )));
            }
            let map = json.as_object().ok_or_else(mismatch)?;
            let mut dict = Dict::new(&parse_signature(key)?, &parse_signature(value_type)?);
            for (name, item) in map {
                dict.append(Variant::from(name.clone()), from_json(value_type, item)?)
                    .map_err(Error::from)?;
            }
            Variant::Dict(dict)
        }
        'a' => {
            let items = json.as_array().ok_or_else(mismatch)?;
            let element = &signature[1..];
            let mut array = Array::new(&parse_signature(element)?);
            for item in items {
                array
                    .append(from_json(element, item)?)
                    .map_err(Error::from)?;
            }
            Variant::Array(array)
        }
        '(' => {
            let items = json.as_array().ok_or_else(mismatch)?;
            let mut rest = &signature[1..signature.len() - 1];
            let mut builder = StructureBuilder::new();
            for item in items {
                let (member, tail) = split_type(rest)?;
                builder = builder.append_field(from_json(member, item)?);
                rest = tail;
            }
            Variant::Structure(builder.build().map_err(Error::from)?)
        }
        _ => return Err(mismatch()),
    })
}
