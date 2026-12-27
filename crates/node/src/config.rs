//! What a device remembers between restarts.

use jambatan_core::{Preset, Settings, proto::SharedPrinter};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Internet {
    /// Relays run by the iroh project, free and without guarantees.
    #[default]
    Public,
    /// The user's own `iroh-relay`.
    Own,
    /// Local network only.
    Off,
}

/// What a desktop computer is for. Chosen by its user before anything else.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Role {
    /// Not chosen yet; shares nothing.
    #[default]
    None,
    /// Shares its printers.
    Server,
    /// Uses the printers of a server.
    Client,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Shown to other devices.
    pub device_name: String,
    /// Read by the program around the node, which leaves out the printers of
    /// a computer that is not a server.
    pub role: Role,
    pub internet: Internet,
    pub relay_url: String,
    pub relay_token: String,
    /// Printers that the user switched on or off. A printer that is not
    /// listed is shared, so that a new printer works without a visit here;
    /// only approved devices can see it anyway.
    pub shared: BTreeMap<String, bool>,
    /// Keep the computer awake while it shares printers.
    pub keep_awake: bool,
    pub max_job_mb: u64,
    /// Every job waits for a person to release it.
    pub hold_all: bool,
    pub cost_mono: f64,
    pub cost_color: f64,
    pub currency: String,
    /// Look for a new version once a day.
    pub check_updates: bool,
    /// `ms` or `en`; empty follows the system.
    pub language: String,
    /// Kept so that a later version can migrate.
    pub version: u32,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            device_name: String::new(),
            role: Role::None,
            internet: Internet::Public,
            relay_url: String::new(),
            relay_token: String::new(),
            shared: BTreeMap::new(),
            keep_awake: true,
            max_job_mb: 200,
            hold_all: false,
            cost_mono: 0.0,
            cost_color: 0.0,
            currency: "RM".into(),
            check_updates: true,
            language: String::new(),
            version: 1,
        }
    }
}

/// A device that may print here.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub platform: String,
    pub added_ms: u64,
    pub last_seen_ms: u64,
    #[serde(flatten)]
    pub rules: Rules,
}

/// Limits for one device. The default is no limit.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rules {
    /// `None`: every shared printer.
    pub printers: Option<Vec<String>>,
    /// Pages per calendar month.
    pub quota_pages: Option<u32>,
    /// Pages per job, copies included.
    pub max_pages: Option<u32>,
    pub force_mono: bool,
    pub force_duplex: bool,
    pub hold: bool,
    /// Accept data made for the printer by a driver on the device.
    pub allow_raw: bool,
}

/// A computer whose printers this device uses.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Host {
    pub id: String,
    pub name: String,
    pub relay: Option<String>,
    /// Addresses that worked before. Only hints.
    pub addrs: Vec<String>,
    pub paired: bool,
    /// The user wants to be let in. Cleared when the host removes us, so that
    /// a removed device does not keep asking.
    pub asking: bool,
    /// One-time secret from the QR code, dropped once used.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secret: Option<String>,
    pub added_ms: u64,
    pub last_seen_ms: u64,
    /// Last known printers, shown while the host is away.
    pub printers: Vec<SharedPrinter>,
    /// This device's own standing choices per printer.
    pub defaults: BTreeMap<String, Settings>,
}

/// Driver settings saved under a name. The data lives in its own file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedPreset {
    pub printer_id: String,
    #[serde(flatten)]
    pub preset: Preset,
}

/// Year and month in UTC, for quotas: 202712 is December 2027.
pub fn month_of(ms: u64) -> u32 {
    // Days since 1970 to a date, after Howard Hinnant's algorithm.
    let z = (ms / 86_400_000) as i64 + 719_468;
    let era = z / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + (m <= 2) as i64;
    (y * 100 + m) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn months() {
        assert_eq!(month_of(0), 197001);
        assert_eq!(month_of(951_782_400_000), 200002); // 29 February 2000
        assert_eq!(month_of(1_830_297_599_000), 202712); // 31 December 2027
        assert_eq!(month_of(1_830_297_600_000), 202801);
    }

    #[test]
    fn device_rules_are_flat_and_optional() {
        let d: Device = serde_json::from_str(r#"{"id":"x","quota_pages":5}"#).unwrap();
        assert_eq!(d.rules.quota_pages, Some(5));
        assert!(!d.rules.allow_raw);
    }
}
